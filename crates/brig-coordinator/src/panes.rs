use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use brig_domain::{PaneHold, TaskId, WorkStanding, WorkerName};

use crate::connection::Caller;
use crate::{Coordinator, StoreError, Unknown};

/// Whether a pane is open on a Worker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneStanding {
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

pub struct Panes(Mutex<BTreeMap<i64, Pane>>);

struct Pane {
    holder: Weak<()>,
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
    pub fn new() -> Self {
        Self(Mutex::default())
    }

    pub fn standing(&self, worker: i64) -> PaneStanding {
        match self.lock().get(&worker) {
            Some(pane) if pane.is_held() && pane.is_looping => PaneStanding::Looping,
            Some(pane) if pane.is_held() => PaneStanding::PaneOpen,
            _ => PaneStanding::NoPane,
        }
    }

    fn hold(&self, worker: i64, caller: &Caller, is_looping: bool) -> Option<HeldPane<'_>> {
        let holder = Arc::downgrade(&caller.0);
        let mut panes = self.lock();
        let older = panes.get(&worker);
        if older.is_some_and(|older| older.is_held() && !older.holder.ptr_eq(&holder)) {
            return None;
        }
        let call = Arc::new(());
        let pane = Pane {
            holder,
            call: Arc::clone(&call),
            is_looping,
        };
        panes.insert(worker, pane);
        Some(HeldPane {
            panes: self,
            worker,
            call,
            is_answered: false,
        })
    }

    fn lock(&self) -> MutexGuard<'_, BTreeMap<i64, Pane>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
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
        }
    }
}

impl Coordinator {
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

#[cfg(test)]
mod tests {
    use brig_proto::host::host_service_client::HostServiceClient;
    use brig_proto::host::{self, HoldPaneRequest, HoldPaneResponse, Priority};
    use brig_proto::send_protocol_version;
    use brig_proto::worker::{Refusal, RefusalReason};
    use tokio::task::{JoinHandle, yield_now};
    use tonic::service::interceptor::InterceptedService;
    use tonic::transport::Channel;
    use tonic::{Code, Request, Response, Status};

    use super::*;
    use crate::claims::tests::{add, cancel, live, next, release, served};
    use crate::implementing::tests::Building;
    use crate::opening::{add_on_top_of, opens};
    use crate::server::tests::Served;
    use crate::{Clock, Door};

    type Interceptor = fn(Request<()>) -> Result<Request<()>, Status>;
    type Client = HostServiceClient<InterceptedService<Channel, Interceptor>>;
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
        while panes.standing(ada) != PaneStanding::NoPane {
            yield_now().await;
        }
        ask(&mut second).await.unwrap();
        assert!(ask(&mut first).await.is_err());

        drop(second);
        while panes.standing(ada) != PaneStanding::NoPane {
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
        assert_eq!(pane, PaneStanding::NoPane);
        let mut another = connected(&served).await;
        ask(&mut another).await.unwrap();
    }
}
