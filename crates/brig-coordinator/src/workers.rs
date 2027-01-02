use std::collections::BTreeSet;
use std::future::pending;
use std::io;
use std::ops::RangeInclusive;
use std::panic::resume_unwind;
use std::sync::Arc;
use std::time::Duration;

use brig_domain::{NewWorker, TaskId, WorkerName, WorkerRemoval, WorkerToken};
use jiff::Timestamp;

use crate::coordinator::Coordinator;
use crate::silence::Silence;
use crate::store::StoredWorker;
use crate::worker_port::{WorkerPort, listen_on_free_port};
use crate::{ChangeError, Door, PaneStanding, StoreError, Update};

/// What a Worker needs to reach the Coordinator. The token is shown here and never again.
#[derive(Debug, Clone)]
pub struct Registration {
    /// The id the Coordinator knows the Worker by.
    pub worker: i64,
    /// The name the Worker got.
    pub name: WorkerName,
    /// The token the Coordinator accepts on the Worker's port only.
    pub token: WorkerToken,
    /// The Worker's own port on `127.0.0.1`.
    pub port: u16,
}

/// A Worker as the Coordinator knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worker {
    /// The Worker's name.
    pub name: String,
    /// The name of the Worker's Repository, or none.
    pub repository_name: Option<String>,
    /// The version of `brig-worker` the Worker was registered with.
    pub brig_worker_version: String,
    /// The hash of the `brig-worker` kit the Worker was registered with.
    pub kit_hash: String,
    /// The kits of its own that the Worker was registered with. None when it was registered before
    /// they were kept.
    pub kits: Option<Vec<String>>,
    /// Whether the Worker can work, and if not, why.
    pub standing: WorkerStanding,
    /// When the Coordinator last accepted a call from it. None when it never has.
    pub last_check_in_at: Option<Timestamp>,
    /// How long ago that was.
    pub quiet_for: Option<Duration>,
    /// Whether one of its Sessions is listening, because a `Wait` is held for the Worker.
    pub is_listening: bool,
    /// Whether a pane is open on it, because a `HoldPane` is held for the Worker.
    pub pane: PaneStanding,
    /// The Worker's own port on `127.0.0.1`.
    pub port: u16,
    /// The Task it holds, when it holds one.
    pub task: Option<TaskId>,
    /// Whether it holds a Task and the Coordinator has not heard from it for the time the
    /// configuration sets.
    pub is_silent: bool,
    /// How long it has held no Task. None when it holds one or is pending.
    pub idle_for: Option<Duration>,
}

impl Worker {
    /// Whether it could take a Task now: it can work and holds none. It says nothing of its pane,
    /// so the Operator may have to open the Worker first.
    #[must_use]
    pub fn is_free(&self) -> bool {
        self.standing == WorkerStanding::Live && self.task.is_none()
    }
}

/// Whether a Worker can work, and if not, why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerStanding {
    /// The Worker is registered and not confirmed.
    Pending,
    /// Something else held the Worker's port when the Coordinator started.
    PortTaken(u16),
    /// The Worker is confirmed and its port is open.
    Live,
    /// The Worker is removed, and its name is not free yet.
    Removed,
}

/// What the host side needs to clean up after a removed Worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovedWorker {
    /// The id the Coordinator knows the Worker by.
    pub id: i64,
    /// The path its Repository's checkout had when the Worker was made, when it had a Repository.
    pub checkout: Option<String>,
}

/// Why a Worker was not registered.
#[derive(Debug, thiserror::Error)]
pub enum RegisterWorkerError {
    /// Every port in the configured range belongs to a Worker or is in use.
    #[error("no port from {} to {} is free", .0.start(), .0.end())]
    NoFreePort(RangeInclusive<u16>),
    /// A port could not be opened, for another reason than being in use.
    #[error("could not open a port for the Worker")]
    Listen(#[source] io::Error),
    /// The operating system gave no random bits to make a token of.
    #[error("could not make a token for the Worker")]
    Token(#[from] getrandom::Error),
    /// Another Worker has the name, its Repository is not registered, or the database failed.
    #[error(transparent)]
    Change(#[from] ChangeError),
}

impl Coordinator {
    /// Registers a Worker as pending and records it. Its token is new, and its port opens at once.
    /// The port is not the one the last Worker of its name had, unless no other is free.
    ///
    /// Once begun this runs to its end, also when the caller stops waiting for it.
    pub async fn register_worker(
        self: &Arc<Self>,
        worker: NewWorker,
        door: Door,
    ) -> Result<Registration, RegisterWorkerError> {
        let coordinator = Arc::clone(self);
        to_its_end(async move { coordinator.register(worker, door).await }).await
    }

    async fn register(
        &self,
        worker: NewWorker,
        door: Door,
    ) -> Result<Registration, RegisterWorkerError> {
        let mut bits = [0; 32];
        getrandom::fill(&mut bits)?;
        let token = WorkerToken::from_random_bits(bits);
        let known = self.store.workers().await.map_err(ChangeError::from)?;
        let of_others: BTreeSet<u16> = known
            .iter()
            .filter(|worker| !worker.is_removed)
            .map(|worker| worker.port)
            .collect();
        let ports = &self.config.worker_ports;
        let last = match &worker.name {
            None => None,
            Some(name) => self
                .store
                .last_port_of(name)
                .await
                .map_err(ChangeError::from)?,
        };
        let not_wanted = of_others.iter().copied().chain(last).collect();
        let (port, listener) = match listen_on_free_port(ports, &not_wanted).await {
            Err(RegisterWorkerError::NoFreePort(_)) => {
                listen_on_free_port(ports, &of_others).await?
            }
            found => found?,
        };
        let token_hash = token.hash();
        let at = self.clock.now();
        let (id, name) = self
            .store
            .add_pending_worker(&worker, &token_hash, port, at, door)
            .await?;
        tracing::info!(worker = name.as_str(), port, "registered a Worker");
        self.open(WorkerPort {
            worker: id,
            worker_name: name.to_string(),
            repository_name: worker.repository.map(|name| name.to_string()),
            token_hash,
            listener,
        });
        self.feed.tell(Update::Workers);
        Ok(Registration {
            worker: id,
            name,
            token,
            port,
        })
    }

    /// Makes a pending Worker live and records it. Confirming it again changes nothing.
    ///
    /// Once begun this runs to its end, also when the caller stops waiting for it.
    pub async fn confirm_worker(
        self: &Arc<Self>,
        name: &WorkerName,
        door: Door,
    ) -> Result<(), ChangeError> {
        let (coordinator, name) = (Arc::clone(self), name.clone());
        to_its_end(async move {
            let at = coordinator.clock.now();
            coordinator.store.confirm_worker(&name, at, door).await?;
            coordinator.feed.tell(Update::Workers);
            Ok(())
        })
        .await
    }

    /// Removes a Worker, releases the Task it holds and records it. A Worker that holds one is
    /// removed only by force. Its port is closed when this answers, and its name stays taken until
    /// [`Self::free_worker_name`]. Removing it again before that changes nothing.
    ///
    /// Once begun this runs to its end, also when the caller stops waiting for it.
    pub async fn remove_worker(
        self: &Arc<Self>,
        removal: WorkerRemoval,
        door: Door,
    ) -> Result<RemovedWorker, ChangeError> {
        let coordinator = Arc::clone(self);
        to_its_end(async move { coordinator.remove(&removal, door).await }).await
    }

    async fn remove(
        &self,
        removal: &WorkerRemoval,
        door: Door,
    ) -> Result<RemovedWorker, ChangeError> {
        let at = self.clock.now();
        let (removed, released) = self.store.remove_worker(removal, at, door).await?;
        if let Some(task) = released {
            self.feed.tell(Update::Task(task));
        }
        self.feed.tell(Update::Workers);
        self.close(removed.id).await;
        self.waits.look_again();
        self.tidy_up(None).await;
        tracing::info!(worker = removal.name.as_str(), "removed a Worker");
        Ok(removed)
    }

    /// Frees the name of a removed Worker, once nothing is left of its Sandbox.
    ///
    /// Once begun this runs to its end, also when the caller stops waiting for it.
    pub async fn free_worker_name(self: &Arc<Self>, id: i64) -> Result<(), ChangeError> {
        let coordinator = Arc::clone(self);
        to_its_end(async move {
            let at = coordinator.clock.now();
            coordinator.store.free_worker_name(id, at).await?;
            coordinator.packs_to_tidy.notify_one();
            coordinator.feed.tell(Update::Workers);
            Ok(())
        })
        .await
    }

    /// Every Worker whose name is taken, by name.
    pub async fn workers(&self) -> Result<Vec<Worker>, StoreError> {
        let workers = self.store.workers().await?;
        let silence = self.silence();
        let workers = workers.into_iter();
        let workers = workers.map(|worker| self.as_it_is(worker, &silence));
        Ok(workers.collect())
    }

    pub(crate) fn as_it_is(&self, worker: StoredWorker, silence: &Silence<'_>) -> Worker {
        let since = |at| {
            let time = silence.now.duration_since(at);
            time.try_into().unwrap_or_default()
        };
        Worker {
            standing: self.standing(&worker),
            is_listening: self.waits.is_held(worker.id),
            pane: self.panes.standing(worker.id),
            is_silent: worker.is_silent(silence),
            idle_for: worker.idle_since.map(since),
            quiet_for: worker.last_check_in_at.map(since),
            task: worker.held_task.map(|task| task.id),
            port: worker.port,
            name: worker.name,
            repository_name: worker.repository_name,
            brig_worker_version: worker.brig_worker_version,
            kit_hash: worker.kit_hash,
            kits: worker.kits,
            last_check_in_at: worker.last_check_in_at,
        }
    }

    fn standing(&self, worker: &StoredWorker) -> WorkerStanding {
        if worker.is_removed {
            WorkerStanding::Removed
        } else if !worker.is_confirmed {
            WorkerStanding::Pending
        } else if !self.has_open_port(worker.id) {
            WorkerStanding::PortTaken(worker.port)
        } else {
            WorkerStanding::Live
        }
    }
}

pub async fn to_its_end<T: Send + 'static>(work: impl Future<Output = T> + Send + 'static) -> T {
    match tokio::spawn(work).await {
        Ok(done) => done,
        Err(error) => match error.try_into_panic() {
            Ok(panic) => resume_unwind(panic),
            Err(_) => pending().await,
        },
    }
}

#[cfg(test)]
pub mod tests {
    use std::future::poll_fn;
    use std::net::{Ipv4Addr, TcpListener};
    use std::pin::Pin;
    use std::task::Poll;

    use tokio::io::AsyncReadExt;
    use tokio::net::TcpStream;
    use tokio::task::yield_now;

    use brig_domain::{AttachmentLabel, HistoryFilter, RepositoryName, TaskState};
    use brig_proto::host::Priority;

    use super::*;
    use crate::attachments::tests::attach;
    use crate::claims::tests::{add, execute, live, next, release, served, start};
    use crate::server::tests::{Served, new_worker, register_repository};
    use crate::waiting::tests::say_stuck;
    use crate::{Change, Clock};

    fn name(text: &str) -> WorkerName {
        text.parse().unwrap()
    }

    fn removal(text: &str, is_forced: bool) -> WorkerRemoval {
        let name = name(text);
        let id = None;
        WorkerRemoval {
            name,
            is_forced,
            id,
        }
    }

    async fn remove(coordinator: &Arc<Coordinator>, name: &str) -> Result<(), ChangeError> {
        let removed = coordinator.remove_worker(removal(name, false), Door::Socket);
        coordinator.free_worker_name(removed.await?.id).await
    }

    fn unnamed() -> NewWorker {
        NewWorker {
            name: None,
            ..new_worker("ada")
        }
    }

    async fn standings(coordinator: &Coordinator) -> Vec<(String, WorkerStanding)> {
        let workers = coordinator.workers().await.unwrap();
        workers
            .into_iter()
            .map(|worker| (worker.name, worker.standing))
            .collect()
    }

    #[tokio::test]
    async fn a_worker_is_pending_until_it_is_confirmed() {
        let (time, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
        let served = Served::new(clock).await;
        let coordinator = &served.coordinator;
        let ada = NewWorker {
            repository: Some(register_repository(coordinator, "brig").await),
            kits: vec!["org/one:1".into()],
            ..new_worker("ada")
        };
        let first = coordinator
            .register_worker(ada, Door::Socket)
            .await
            .unwrap();
        let second = coordinator
            .register_worker(new_worker("grace"), Door::Socket)
            .await
            .unwrap();
        assert_ne!(first.port, second.port);
        assert_ne!(first.token.as_str(), second.token.as_str());
        for _ in 0..2 {
            coordinator
                .confirm_worker(&name("ada"), Door::Socket)
                .await
                .unwrap();
        }
        time.pass(Duration::from_secs(90));
        let expected = Worker {
            name: "ada".into(),
            repository_name: Some("brig".into()),
            brig_worker_version: "0.1.0".into(),
            kit_hash: "c0ffee".into(),
            kits: Some(vec!["org/one:1".into()]),
            standing: WorkerStanding::Live,
            last_check_in_at: None,
            quiet_for: None,
            is_listening: false,
            pane: PaneStanding::NotKnownYet,
            port: first.port,
            task: None,
            is_silent: false,
            idle_for: Some(Duration::from_secs(90)),
        };
        let workers = coordinator.workers().await.unwrap();
        assert_eq!(workers[0], expected);
        assert_eq!(workers[1].idle_for, None);
        let pending = ("grace".to_owned(), WorkerStanding::Pending);
        assert_eq!(standings(coordinator).await[1], pending);
    }

    #[tokio::test]
    async fn only_the_hash_of_the_token_is_stored() {
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        let ada = coordinator
            .register_worker(new_worker("ada"), Door::Socket)
            .await
            .unwrap();
        let stored = coordinator.store.workers().await.unwrap();
        assert_eq!(stored[0].token_hash.as_bytes(), ada.token.hash().as_bytes());
        assert_eq!(stored[0].port, ada.port);
    }

    #[tokio::test]
    async fn a_name_belongs_to_one_worker() {
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        coordinator
            .register_worker(new_worker("ada"), Door::Socket)
            .await
            .unwrap();
        let refused = coordinator
            .register_worker(new_worker("ada"), Door::Socket)
            .await;
        assert!(
            matches!(refused, Err(RegisterWorkerError::Change(ChangeError::WorkerNameTaken(taken))) if taken == name("ada"))
        );
        assert_eq!(coordinator.workers().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_worker_is_made_only_for_a_registered_repository() {
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        let ada = NewWorker {
            repository: Some("brig".parse().unwrap()),
            ..new_worker("ada")
        };
        let refused = coordinator.register_worker(ada, Door::Socket).await;
        assert_eq!(
            refused.unwrap_err().to_string(),
            "there is no Repository named `brig`"
        );
        assert_eq!(coordinator.workers().await.unwrap(), []);
    }

    #[tokio::test]
    async fn a_worker_with_no_name_is_numbered_after_its_repository() {
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        let long = "a".repeat(47);
        let mut repositories = Vec::new();
        for name in ["web", &long] {
            repositories.push(register_repository(coordinator, name).await);
        }
        let register = async |repository: Option<&RepositoryName>| {
            let worker = NewWorker {
                repository: repository.cloned(),
                ..unnamed()
            };
            let registered = coordinator.register_worker(worker, Door::Socket).await;
            registered.map(|registration| registration.name.to_string())
        };
        let web = Some(&repositories[0]);
        assert_eq!(register(web).await.unwrap(), "web-1");
        assert_eq!(register(None).await.unwrap(), "research-1");
        assert_eq!(register(web).await.unwrap(), "web-2");
        remove(coordinator, "web-1").await.unwrap();
        assert_eq!(register(web).await.unwrap(), "web-1");
        let refused = register(Some(&repositories[1])).await.unwrap_err();
        assert_eq!(
            refused.to_string(),
            format!(
                "the name `{long}` is too long to make a Worker's name of: choose the Worker's \
                 name yourself"
            )
        );
    }

    #[tokio::test]
    async fn a_worker_nobody_registered_is_neither_confirmed_nor_removed() {
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        let ada = name("ada");
        let refused = [
            coordinator.confirm_worker(&ada, Door::Socket).await,
            remove(coordinator, "ada").await,
        ];
        for refused in refused {
            let error = refused.unwrap_err();
            assert_eq!(error.to_string(), "there is no Worker named `ada`");
        }
    }

    #[tokio::test]
    async fn a_stored_port_that_is_taken_shows_in_the_standing_of_its_worker_only() {
        let served = Served::new(Clock::system()).await;
        let mut ports = Vec::new();
        for name in ["ada", "grace", "mary"] {
            let registered = served
                .coordinator
                .register_worker(new_worker(name), Door::Socket)
                .await;
            ports.push(registered.unwrap().port);
        }
        for confirmed in ["ada", "grace"] {
            let confirmed = served
                .coordinator
                .confirm_worker(&name(confirmed), Door::Socket)
                .await;
            confirmed.unwrap();
        }
        let mut held = Vec::new();
        let served = served
            .restart(async || {
                for port in [ports[0], ports[2]] {
                    held.push(TcpListener::bind((Ipv4Addr::LOCALHOST, port)).unwrap());
                }
            })
            .await;
        let expected = [
            ("ada".to_owned(), WorkerStanding::PortTaken(ports[0])),
            ("grace".to_owned(), WorkerStanding::Live),
            ("mary".to_owned(), WorkerStanding::Pending),
        ];
        assert_eq!(standings(&served.coordinator).await, expected);

        held.clear();
        let served = served.restart(async || {}).await;
        let live = ("ada".to_owned(), WorkerStanding::Live);
        assert_eq!(standings(&served.coordinator).await[0], live);
    }

    async fn free(coordinator: &Coordinator) -> Vec<String> {
        let workers = coordinator.workers().await.unwrap().into_iter();
        let free = workers.filter(Worker::is_free);
        free.map(|worker| worker.name).collect()
    }

    #[tokio::test]
    async fn a_worker_is_free_while_it_can_work_and_holds_no_task() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let grace = coordinator
            .register_worker(new_worker("grace"), Door::Socket)
            .await
            .unwrap();
        assert_eq!(free(coordinator).await, [""; 0], "it is not confirmed");
        let ada = live(coordinator, "ada").await;
        assert_eq!(free(coordinator).await, ["ada"], "it has no pane");
        let task = add(coordinator, "web", Priority::Normal, &[]).await;
        start(coordinator, ada).await;
        say_stuck(coordinator, ada, task, "Why?").await.unwrap();
        assert_eq!(free(coordinator).await, [""; 0]);
        release(coordinator, task).await.unwrap();
        assert_eq!(free(coordinator).await, ["ada"]);

        coordinator
            .confirm_worker(&name("grace"), Door::Socket)
            .await
            .unwrap();
        let mut held = None;
        let served = served
            .restart(async || {
                let port = (Ipv4Addr::LOCALHOST, grace.port);
                held = Some(TcpListener::bind(port).unwrap());
            })
            .await;
        assert_eq!(free(&served.coordinator).await, ["ada"], "no port");
        let removed = served
            .coordinator
            .remove_worker(removal("ada", false), Door::Socket);
        removed.await.unwrap();
        assert_eq!(free(&served.coordinator).await, [""; 0]);
    }

    pub async fn begin_and_leave(call: &mut (dyn Future<Output = ()> + Unpin)) {
        let answered = poll_fn(|context| Poll::Ready(Pin::new(&mut *call).poll(context)));
        assert!(answered.await.is_pending());
    }

    #[tokio::test]
    async fn the_feed_hears_of_a_confirmed_worker_whose_caller_stopped_waiting() {
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        let registered = coordinator.register_worker(new_worker("ada"), Door::Socket);
        let id = registered.await.unwrap().worker;
        let mut updates = coordinator.updates();
        begin_and_leave(&mut Box::pin(async {
            let _ = coordinator.confirm_worker(&name("ada"), Door::Socket).await;
        }))
        .await;
        while updates.next().await != Some(Update::Workers) {}
        assert_eq!(free(coordinator).await, ["ada"]);
        remove(coordinator, "ada").await.unwrap();
        updates.skip_to_now();
        begin_and_leave(&mut Box::pin(async {
            let _ = coordinator.free_worker_name(id).await;
        }))
        .await;
        while updates.next().await != Some(Update::Workers) {}
        assert_eq!(standings(coordinator).await, []);
    }

    #[tokio::test]
    async fn a_caller_that_stops_waiting_does_not_part_a_worker_from_its_port() {
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        begin_and_leave(&mut Box::pin(async {
            let _ = coordinator
                .register_worker(new_worker("ada"), Door::Socket)
                .await;
        }))
        .await;
        let (id, port) = loop {
            if let [worker] = &coordinator.store.workers().await.unwrap()[..]
                && coordinator.has_open_port(worker.id)
            {
                break (worker.id, worker.port);
            }
            yield_now().await;
        };
        begin_and_leave(&mut Box::pin(async {
            let _ = remove(coordinator, "ada").await;
        }))
        .await;
        while coordinator.has_open_port(id)
            || TcpStream::connect((Ipv4Addr::LOCALHOST, port))
                .await
                .is_ok()
        {
            yield_now().await;
        }
        let removed = [("ada".to_owned(), WorkerStanding::Removed)];
        assert_eq!(standings(coordinator).await, removed);
    }

    #[tokio::test]
    async fn a_worker_nobody_named_gets_the_lowest_free_number() {
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        let register = async |worker| {
            let registered = coordinator.register_worker(worker, Door::Socket).await;
            registered.unwrap().name.to_string()
        };
        assert_eq!(register(new_worker("research-2")).await, "research-2");
        assert_eq!(register(unnamed()).await, "research-1");
        assert_eq!(register(unnamed()).await, "research-3");
        remove(coordinator, "research-1").await.unwrap();
        assert_eq!(register(unnamed()).await, "research-1");
    }

    #[tokio::test]
    async fn a_removed_worker_leaves_its_name_and_its_port_free_and_its_record_kept() {
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        let ada = name("ada");
        let register = async || {
            coordinator
                .register_worker(new_worker("ada"), Door::Socket)
                .await
                .unwrap()
        };
        let first = register().await;
        let connected = TcpStream::connect((Ipv4Addr::LOCALHOST, first.port));
        let mut connected = connected.await.unwrap();

        remove(coordinator, "ada").await.unwrap();
        TcpListener::bind((Ipv4Addr::LOCALHOST, first.port)).unwrap();
        let mut left = Vec::new();
        let _ = connected.read_to_end(&mut left).await;
        assert_eq!(standings(coordinator).await, []);
        assert!(remove(coordinator, "ada").await.is_err());

        let second = register().await;
        assert_ne!(first.token.as_str(), second.token.as_str());
        coordinator
            .confirm_worker(&ada, Door::Socket)
            .await
            .unwrap();
        let live = [("ada".to_owned(), WorkerStanding::Live)];
        assert_eq!(standings(coordinator).await, live);
        let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM workers")
            .fetch_one(coordinator.store.pool())
            .await
            .unwrap();
        assert_eq!(kept, 2);
        let served = served.restart(async || {}).await;
        assert_eq!(standings(&served.coordinator).await, live);
    }

    #[tokio::test]
    async fn a_worker_that_holds_a_task_is_removed_only_by_force_and_its_task_is_released() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let task = add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        start(coordinator, ada).await;
        let plan = AttachmentLabel::Plan;
        let plan = attach(coordinator, ada, task, plan, "- Look").await;
        plan.unwrap();

        let refused = remove(coordinator, "ada").await.unwrap_err();
        assert_eq!(
            refused.to_string(),
            "the Worker `ada` holds Task 1, and work in its clone that is not pushed is lost with \
             it: `--force` removes it all the same"
        );
        assert_eq!(next(coordinator, ada).await, Some((task, false)));

        let forced = coordinator.remove_worker(removal("ada", true), Door::Socket);
        let forced = forced.await.unwrap();
        assert_eq!(forced.checkout, None);
        coordinator.free_worker_name(forced.id).await.unwrap();
        let released = coordinator.task(TaskId(task)).await.unwrap();
        assert_eq!(released.summary.state, TaskState::Ready);
        assert_eq!(released.attachments[0].worker.as_deref(), Some("ada"));
        let filter = HistoryFilter {
            task: Some(TaskId(task)),
            since: None,
        };
        let history = coordinator.history(&filter).await.unwrap();
        let removed = Change::WorkerRemoved {
            name: "ada".into(),
            task_id: Some(task),
        };
        assert_eq!(history.last().unwrap().change, removed);

        let again = live(coordinator, "ada").await;
        assert_eq!(next(coordinator, again).await, Some((task, true)));
    }

    #[tokio::test]
    async fn a_call_still_under_way_when_its_worker_is_removed_changes_nothing() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let task = add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        remove(coordinator, "ada").await.unwrap();
        assert!(coordinator.hello(ada).await.is_err());
        assert!(coordinator.next_task(ada).await.is_err());
        let left = coordinator.task(TaskId(task)).await.unwrap();
        assert_eq!(left.summary.state, TaskState::Ready);
    }

    #[tokio::test]
    async fn the_checkout_of_a_removed_worker_is_told() {
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        let ada = NewWorker {
            repository: Some(register_repository(coordinator, "brig").await),
            ..new_worker("ada")
        };
        coordinator
            .register_worker(ada, Door::Socket)
            .await
            .unwrap();
        let removed = coordinator.remove_worker(removal("ada", false), Door::Socket);
        let checkout = removed.await.unwrap().checkout;
        assert_eq!(checkout.as_deref(), Some("/srv/checkout"));
    }

    #[tokio::test]
    async fn the_name_of_a_removed_worker_is_taken_until_it_is_freed() {
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        let register = async |name| {
            let registered = coordinator.register_worker(new_worker(name), Door::Socket);
            registered.await
        };
        let first = register("ada").await.unwrap();
        assert!(coordinator.free_worker_name(first.worker).await.is_err());
        let mut answers = Vec::new();
        for _ in 0..2 {
            let removed = coordinator.remove_worker(removal("ada", false), Door::Socket);
            answers.push(removed.await.unwrap());
        }
        assert_eq!(answers[0], answers[1]);
        let removed = [("ada".to_owned(), WorkerStanding::Removed)];
        assert_eq!(standings(coordinator).await, removed);
        TcpListener::bind((Ipv4Addr::LOCALHOST, first.port)).unwrap();
        assert!(register("ada").await.is_err());
        let confirmed = coordinator.confirm_worker(&name("ada"), Door::Socket).await;
        assert!(confirmed.is_err());
        let removals = coordinator
            .history(&HistoryFilter::default())
            .await
            .unwrap();
        assert_eq!(removals.len(), 2);

        let served = served.restart(async || {}).await;
        let coordinator = &served.coordinator;
        assert_eq!(standings(coordinator).await, removed);
        assert!(!coordinator.has_open_port(first.worker));
        for _ in 0..2 {
            coordinator.free_worker_name(first.worker).await.unwrap();
        }
        assert_eq!(standings(coordinator).await, []);
        coordinator
            .register_worker(new_worker("ada"), Door::Socket)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_worker_whose_kits_were_never_kept_is_told_from_one_with_none() {
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        live(coordinator, "ada").await;
        let kits = async || coordinator.workers().await.unwrap().remove(0).kits;
        assert_eq!(kits().await, Some(Vec::new()));
        execute(coordinator, "UPDATE workers SET kits = NULL").await;
        assert_eq!(kits().await, None);
    }

    #[tokio::test]
    async fn a_worker_gets_another_port_than_the_last_of_its_name() {
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        let register = async |name| {
            let registered = coordinator.register_worker(new_worker(name), Door::Socket);
            registered.await.unwrap()
        };
        let first = register("ada").await;
        remove(coordinator, "ada").await.unwrap();
        let second = register("ada").await;
        assert_ne!(second.port, first.port);
        assert_ne!(second.token.as_str(), first.token.as_str());
        remove(coordinator, "ada").await.unwrap();
        assert_ne!(register("ada").await.port, second.port);
    }

    #[tokio::test]
    async fn a_removal_by_id_leaves_a_later_worker_of_that_name_alone() {
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        let register = async || {
            let registered = coordinator.register_worker(new_worker("ada"), Door::Socket);
            registered.await.unwrap()
        };
        let first = register().await;
        remove(coordinator, "ada").await.unwrap();
        let second = register().await;
        let by_id = |id| WorkerRemoval {
            id: Some(id),
            ..removal("ada", true)
        };
        let refused = coordinator.remove_worker(by_id(first.worker), Door::Socket);
        let error = refused.await.unwrap_err();
        assert_eq!(error.to_string(), "there is no Worker named `ada`");
        assert!(coordinator.has_open_port(second.worker));
        let removed = coordinator.remove_worker(by_id(second.worker), Door::Socket);
        assert_eq!(removed.await.unwrap().id, second.worker);
    }

    #[tokio::test]
    async fn a_worker_is_idle_from_the_end_of_its_claim_and_silent_only_while_it_holds_a_task() {
        let (time, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
        let served = served(clock).await;
        let coordinator = &served.coordinator;
        let task = add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        let shown = async || {
            let ada = coordinator.workers().await.unwrap().remove(0);
            (ada.task.map(|task| task.0), ada.is_silent, ada.idle_for)
        };
        let hour = Duration::from_secs(3_600);
        time.pass(hour);
        assert_eq!(shown().await, (None, false, Some(hour)));
        start(coordinator, ada).await;
        assert_eq!(shown().await, (Some(task), false, None));
        time.pass(hour);
        assert_eq!(shown().await, (Some(task), true, None));
        release(coordinator, task).await.unwrap();
        time.pass(hour);
        assert_eq!(shown().await, (None, false, Some(hour)));
    }
}
