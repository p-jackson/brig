use std::collections::BTreeMap;
use std::future::pending;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use brig_domain::{PaneHold, TaskId, UncheckedBaseWait, WorkStanding, WorkerName};

use crate::connection::{Caller, Presence};
use crate::feed::Feed;
use crate::store::UncheckedBase;
use crate::{Coordinator, StoreError, Unknown, Update};

const TIME_TO_HOLD_AGAIN: Duration = Duration::from_secs(5);

/// Whether a pane is open on a Worker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneStanding {
    /// The Coordinator has just started, and has not heard yet from every pane that was open
    /// before.
    NotKnownYet,
    /// None is.
    NoPane,
    /// One is, and it runs one Session.
    PaneOpen,
    /// One is, and it runs a Session for each Task.
    Looping,
}

/// Why a Worker's pane was not held.
#[derive(Debug, thiserror::Error)]
pub enum HoldPaneError {
    /// There is no such Worker.
    #[error(transparent)]
    Unknown(#[from] Unknown),
    /// The Worker is not confirmed, so it can do no work.
    #[error(
        "the Worker `{0}` is unfinished: `brig worker add` is still making it, or was cut short, \
         and then `brig worker remove {0}` clears it"
    )]
    Unfinished(WorkerName),
    /// Another holder has the pane.
    #[error("the Worker `{0}` is already open in another pane")]
    AlreadyOpen(WorkerName),
    /// The database failed.
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl From<sqlx::Error> for HoldPaneError {
    fn from(error: sqlx::Error) -> Self {
        Self::Store(error.into())
    }
}

pub struct Panes {
    held: Mutex<BTreeMap<i64, Pane>>,
    are_known: AtomicBool,
    feed: Feed,
}

struct Pane {
    holder: Weak<Presence>,
    call: Arc<()>,
    is_looping: bool,
}

struct HeldPane<'a> {
    panes: &'a Panes,
    worker: i64,
    call: Arc<()>,
    is_answered: bool,
}

impl Panes {
    pub fn new(feed: Feed) -> Self {
        Self {
            held: Mutex::default(),
            are_known: AtomicBool::new(false),
            feed,
        }
    }

    pub fn standing(&self, worker: i64) -> PaneStanding {
        match PaneStanding::of(self.lock().get(&worker)) {
            PaneStanding::NoPane if !self.are_known.load(Ordering::Relaxed) => {
                PaneStanding::NotKnownYet
            }
            standing => standing,
        }
    }

    fn hold(&self, worker: i64, caller: &Caller, is_looping: bool) -> Option<HeldPane<'_>> {
        let holder = Arc::downgrade(&caller.0);
        let mut panes = self.lock();
        let older = panes.get(&worker);
        if older.is_some_and(|older| older.is_held() && !older.holder.ptr_eq(&holder)) {
            return None;
        }
        let before = PaneStanding::of(older);
        caller.0.tell_when_it_ends(&self.feed);
        let call = Arc::new(());
        let pane = Pane {
            holder,
            call: Arc::clone(&call),
            is_looping,
        };
        let now = PaneStanding::of(Some(&pane));
        panes.insert(worker, pane);
        drop(panes);
        if now != before {
            self.feed.tell(Update::Panes);
        }
        Some(HeldPane {
            panes: self,
            worker,
            call,
            is_answered: false,
        })
    }

    fn lock(&self) -> MutexGuard<'_, BTreeMap<i64, Pane>> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl PaneStanding {
    fn of(pane: Option<&Pane>) -> Self {
        match pane {
            Some(pane) if pane.is_held() && pane.is_looping => Self::Looping,
            Some(pane) if pane.is_held() => Self::PaneOpen,
            _ => Self::NoPane,
        }
    }
}

impl Pane {
    fn is_held(&self) -> bool {
        self.holder.strong_count() > 0
    }
}

impl Drop for HeldPane<'_> {
    fn drop(&mut self) {
        if self.is_answered {
            return;
        }
        let mut panes = self.panes.lock();
        let newest = panes.get(&self.worker);
        if newest.is_some_and(|newest| Arc::ptr_eq(&newest.call, &self.call)) {
            panes.remove(&self.worker);
            self.panes.feed.tell(Update::Panes);
        }
    }
}

impl Coordinator {
    pub(crate) async fn tell_when_panes_are_known(&self) -> ! {
        self.clock.sleep(TIME_TO_HOLD_AGAIN).await;
        self.panes.are_known.store(true, Ordering::Relaxed);
        self.feed.tell(Update::Panes);
        pending().await
    }

    pub(crate) async fn hold_pane(
        &self,
        wanted: &PaneHold,
        caller: &Caller,
    ) -> Result<(WorkStanding, Option<TaskId>), HoldPaneError> {
        let mut changes = self.waits.changes();
        let worker = self.store.worker_to_open(&wanted.name).await?;
        let mut held = self
            .panes
            .hold(worker, caller, wanted.is_looping)
            .ok_or_else(|| HoldPaneError::AlreadyOpen(wanted.name.clone()))?;
        loop {
            let (standing, task) = self.store.work_standing(worker, &self.silence()).await?;
            if !wanted.knows(standing, task) {
                held.is_answered = true;
                return Ok((standing, task));
            }
            let _ = changes.changed().await;
        }
    }
}

impl Coordinator {
    pub(crate) async fn wait_for_unchecked_base(
        &self,
        wait: &UncheckedBaseWait,
    ) -> Result<UncheckedBase, HoldPaneError> {
        let mut changes = self.waits.changes();
        let worker = self.store.worker_to_open(&wait.name).await?;
        loop {
            let unchecked = self.store.unchecked_base(worker).await?;
            let unchecked =
                unchecked.filter(|it| it.was_looked_for && !wait.knows(it.task, &it.base));
            if let Some(unchecked) = unchecked {
                return Ok(unchecked);
            }
            let _ = changes.changed().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use brig_proto::host::host_service_client::HostServiceClient;
    use brig_proto::host::{
        self, HoldPaneRequest, HoldPaneResponse, Priority, WaitForUncheckedBaseRequest,
        WaitForUncheckedBaseResponse,
    };
    use brig_proto::send_protocol_version;
    use brig_proto::worker::{Refusal, RefusalReason};
    use tokio::task::{JoinHandle, yield_now};
    use tonic::service::interceptor::InterceptedService;
    use tonic::transport::Channel;
    use tonic::{Code, Request, Response, Status};

    use jiff::Timestamp;

    use super::*;
    use crate::claims::tests::{add, cancel, live, next, release, served};
    use crate::implementing::tests::Building;
    use crate::opening::{add_on_top_of, opens};
    use crate::server::tests::Served;
    use crate::{Clock, Door, Updates};

    type Interceptor = fn(Request<()>) -> Result<Request<()>, Status>;
    type Client = HostServiceClient<InterceptedService<Channel, Interceptor>>;
    type Waiting = JoinHandle<Result<Response<WaitForUncheckedBaseResponse>, Status>>;
    type Held = JoinHandle<Result<Response<HoldPaneResponse>, Status>>;

    async fn connected(served: &Served) -> Client {
        let channel = served.host_channel().await;
        HostServiceClient::with_interceptor(channel, send_protocol_version as Interceptor)
    }

    fn request(known: Option<WorkStanding>) -> HoldPaneRequest {
        HoldPaneRequest {
            name: "ada".into(),
            known: known.map(|known| host::WorkStanding::from(known).into()),
            ..Default::default()
        }
    }

    async fn ask(client: &mut Client) -> Result<WorkStanding, Status> {
        let answer = client.hold_pane(request(None)).await?.into_inner();
        Ok(WorkStanding::from_wire(answer.standing()).unwrap())
    }

    async fn hold(served: &Served, client: &Client, known: WorkStanding) -> Held {
        hold_with(served, client, request(Some(known))).await
    }

    async fn hold_with(served: &Served, client: &Client, request: HoldPaneRequest) -> Held {
        let panes = &served.coordinator.panes;
        let newest = || panes.lock().get(&1).map(|pane| Arc::clone(&pane.call));
        let before = newest();
        let mut client = client.clone();
        let held = tokio::spawn(async move { client.hold_pane(request).await });
        while newest().as_ref().map(Arc::as_ptr) == before.as_ref().map(Arc::as_ptr) {
            assert!(!held.is_finished());
            yield_now().await;
        }
        held
    }

    async fn answer(held: Held) -> WorkStanding {
        let answer = held.await.unwrap().unwrap().into_inner();
        WorkStanding::from_wire(answer.standing()).unwrap()
    }

    #[tokio::test]
    async fn it_answers_each_time_there_is_something_else_to_do() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let ada = live(coordinator, "ada").await;
        let grace = live(coordinator, "grace").await;
        let mut client = connected(&served).await;
        let nothing = WorkStanding::NothingToDo;
        assert_eq!(ask(&mut client).await.unwrap(), nothing);

        let held = hold(&served, &client, nothing).await;
        let task = add(coordinator, "web", Priority::Normal, &[]).await;
        let claimable = answer(held).await;
        assert_eq!(claimable, WorkStanding::TaskClaimable);

        let held = hold(&served, &client, claimable).await;
        next(coordinator, grace).await.unwrap();
        assert_eq!(answer(held).await, nothing);

        let held = hold(&served, &client, nothing).await;
        release(coordinator, task).await.unwrap();
        assert_eq!(answer(held).await, claimable);

        let held = hold(&served, &client, claimable).await;
        next(coordinator, ada).await.unwrap();
        let holding = answer(held).await;
        assert_eq!(holding, WorkStanding::HoldingTask);

        let held = hold(&served, &client, holding).await;
        add(coordinator, "web", Priority::Normal, &[]).await;
        cancel(coordinator, task).await.unwrap();
        assert_eq!(answer(held).await, claimable);

        let held = hold(&served, &client, claimable).await;
        let removal = brig_domain::WorkerRemoval {
            name: "ada".parse().unwrap(),
            is_forced: false,
            id: None,
        };
        let removed = coordinator.remove_worker(removal, Door::Socket);
        let id = removed.await.unwrap().id;
        assert_eq!(answer(held).await, WorkStanding::Removed);
        assert_eq!(ask(&mut client).await.unwrap(), WorkStanding::Removed);
        coordinator.free_worker_name(id).await.unwrap();
        let refused = ask(&mut client).await.unwrap_err();
        assert_eq!(refused.code(), Code::NotFound);
    }

    #[tokio::test]
    async fn the_pane_is_held_by_one_connection_until_it_closes_or_gives_up_a_call() {
        let served = served(Clock::system()).await;
        let panes = &served.coordinator.panes;
        let ada = live(&served.coordinator, "ada").await;
        let mut first = connected(&served).await;
        let mut second = connected(&served).await;
        let nothing = ask(&mut first).await.unwrap();
        assert_eq!(panes.standing(ada), PaneStanding::PaneOpen);
        let refused = ask(&mut second).await.unwrap_err();
        assert_eq!(refused.code(), Code::FailedPrecondition);
        assert_eq!(
            refused.message(),
            "the Worker `ada` is already open in another pane"
        );

        let replaced = hold(&served, &first, nothing).await;
        let held = hold(&served, &first, nothing).await;
        replaced.abort();
        assert!(replaced.await.unwrap_err().is_cancelled());
        for _ in 0..100 {
            yield_now().await;
        }
        assert!(ask(&mut second).await.is_err());
        assert!(!held.is_finished());
        held.abort();
        while panes.standing(ada) != PaneStanding::NotKnownYet {
            yield_now().await;
        }
        ask(&mut second).await.unwrap();
        assert!(ask(&mut first).await.is_err());

        drop(second);
        while panes.standing(ada) != PaneStanding::NotKnownYet {
            yield_now().await;
        }
        ask(&mut first).await.unwrap();
    }

    #[tokio::test]
    async fn a_looping_holder_is_told_which_task_is_held() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let ada = live(coordinator, "ada").await;
        let mut client = connected(&served).await;
        let first = add(coordinator, "web", Priority::Normal, &[]).await;
        let second = add(coordinator, "web", Priority::Low, &[]).await;
        next(coordinator, ada).await.unwrap();
        let looping = |known: Option<WorkStanding>, known_task_id| HoldPaneRequest {
            known_task_id,
            is_looping: true,
            ..request(known)
        };
        let answer = client.hold_pane(looping(None, None)).await.unwrap();
        assert_eq!(answer.into_inner().task_id, Some(first));
        assert_eq!(coordinator.panes.standing(ada), PaneStanding::Looping);

        cancel(coordinator, first).await.unwrap();
        next(coordinator, ada).await.unwrap();
        let known = looping(Some(WorkStanding::HoldingTask), Some(first));
        let answer = client.hold_pane(known).await.unwrap().into_inner();
        assert_eq!(answer.standing(), host::WorkStanding::HoldingTask);
        assert_eq!(answer.task_id, Some(second));

        ask(&mut client).await.unwrap();
        assert_eq!(coordinator.panes.standing(ada), PaneStanding::PaneOpen);
    }

    #[tokio::test]
    async fn a_looping_holder_goes_on_once_the_pull_requests_of_its_task_are_open() {
        for has_another in [false, true] {
            let (building, heads) = Building::is_to_open(&["schema"]).await;
            let served = &building.served;
            let expected = if has_another {
                add_on_top_of(&served.coordinator, building.task).await;
                WorkStanding::TaskClaimable
            } else {
                WorkStanding::NothingToDo
            };
            let client = connected(served).await;
            let looping = HoldPaneRequest {
                known_task_id: Some(building.task),
                is_looping: true,
                ..request(Some(WorkStanding::HoldingTask))
            };
            let held = hold_with(served, &client, looping).await;
            for _ in 0..100 {
                yield_now().await;
            }
            assert!(!held.is_finished());
            let opened = building.opens(&[opens("schema", 7, &heads[0])]).await;
            opened.unwrap();
            assert_eq!(answer(held).await, expected);
        }
    }

    #[tokio::test]
    async fn a_held_pane_is_told_to_try_again_when_the_coordinator_stops() {
        let served = served(Clock::system()).await;
        let ada = live(&served.coordinator, "ada").await;
        let mut client = connected(&served).await;
        let nothing = ask(&mut client).await.unwrap();
        let held = hold(&served, &client, nothing).await;
        let served = served.restart(async || {}).await;
        let refused = held.await.unwrap().unwrap_err();
        assert_eq!(refused.code(), Code::Unavailable);
        let detail = Refusal::from_status(&refused).unwrap();
        assert_eq!(detail.reason(), RefusalReason::Stopping);
        let pane = served.coordinator.panes.standing(ada);
        assert_eq!(pane, PaneStanding::NotKnownYet);
        let mut another = connected(&served).await;
        ask(&mut another).await.unwrap();
    }

    fn wait_for_a_base(client: &Client, name: &str) -> Waiting {
        let mut client = client.clone();
        let request = WaitForUncheckedBaseRequest {
            name: name.into(),
            ..Default::default()
        };
        tokio::spawn(async move { client.wait_for_unchecked_base(request).await })
    }

    #[tokio::test]
    async fn a_wait_for_an_unchecked_base_of_an_unknown_worker_is_refused() {
        let served = served(Clock::system()).await;
        let client = connected(&served).await;
        let refused = wait_for_a_base(&client, "grace").await.unwrap();
        assert_eq!(refused.unwrap_err().code(), Code::NotFound);
    }

    #[tokio::test]
    async fn a_wait_for_an_unchecked_base_is_told_to_try_again_when_the_coordinator_stops() {
        let served = served(Clock::system()).await;
        live(&served.coordinator, "ada").await;
        let client = connected(&served).await;
        let waits = served.coordinator.waits.count();
        let waiting = wait_for_a_base(&client, "ada");
        while served.coordinator.waits.count() == waits {
            assert!(!waiting.is_finished());
            yield_now().await;
        }
        let served = served.restart(async || {}).await;
        let refused = waiting.await.unwrap().unwrap_err();
        assert_eq!(refused.code(), Code::Unavailable);
        let detail = Refusal::from_status(&refused).unwrap();
        assert_eq!(detail.reason(), RefusalReason::Stopping);
        drop(served);
    }

    async fn told(updates: &mut Updates) {
        while !matches!(updates.next().await, None | Some(Update::Panes)) {}
    }

    #[tokio::test]
    async fn a_pane_that_opens_loops_or_closes_is_told_and_one_held_again_is_not() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let ada = live(coordinator, "ada").await;
        let standing = || coordinator.panes.standing(ada);
        let mut updates = coordinator.updates();
        let mut client = connected(&served).await;
        let nothing = ask(&mut client).await.unwrap();
        told(&mut updates).await;
        assert_eq!(standing(), PaneStanding::PaneOpen);

        for _ in 0..3 {
            ask(&mut client).await.unwrap();
        }
        let looping = HoldPaneRequest {
            is_looping: true,
            ..request(None)
        };
        client.hold_pane(looping).await.unwrap();
        assert_eq!(updates.next().await, Some(Update::Panes));
        assert_eq!(standing(), PaneStanding::Looping);

        drop(client);
        told(&mut updates).await;
        assert_eq!(standing(), PaneStanding::NotKnownYet);

        let client = connected(&served).await;
        let held = hold(&served, &client, nothing).await;
        told(&mut updates).await;
        held.abort();
        told(&mut updates).await;
        assert_eq!(standing(), PaneStanding::NotKnownYet);
    }

    #[tokio::test]
    async fn the_panes_are_known_once_those_open_before_had_time_to_hold_again() {
        let (time, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
        let served = served(clock).await;
        let coordinator = Arc::clone(&served.coordinator);
        let ada = live(&coordinator, "ada").await;
        let standing = || coordinator.panes.standing(ada);
        let mut updates = coordinator.updates();
        let telling = Arc::clone(&coordinator);
        let telling = tokio::spawn(async move { telling.tell_when_panes_are_known().await });
        for _ in 0..10 {
            yield_now().await;
        }
        assert_eq!(standing(), PaneStanding::NotKnownYet);
        time.pass(TIME_TO_HOLD_AGAIN);
        told(&mut updates).await;
        assert_eq!(standing(), PaneStanding::NoPane);
        telling.abort();
    }
}
