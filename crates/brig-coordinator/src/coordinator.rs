use std::collections::BTreeMap;
use std::error::Error;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use brig_domain::{
    HistoryFilter, NewTasks, ProjectName, ProjectRename, TaskAndReason, TaskEdit, TaskFilter,
    TaskId,
};
use jiff::Timestamp;
use tokio::sync::Notify;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::watch;

use crate::board_sessions::BoardLinks;
use crate::feed::Feed;
use crate::git::Fetches;
use crate::panes::Panes;
use crate::refusals::Refusals;
use crate::reviews::Reviewing;
use crate::silence::Listening;
use crate::store::Store;
use crate::waiting::Waits;
use crate::worker_port::{OpenPort, WorkerPort};
use crate::{
    AddedTasks, COMMIT, ChangeError, Clock, Config, Door, HostSideChange, Paths, Project,
    ReadError, Status, StoreError, Task, TaskSummary, Update, Updates, VERSION,
};

const BETWEEN_SIGNS_OF_LIFE: Duration = Duration::from_secs(60);

/// The one layer that every door to the Coordinator calls.
pub struct Coordinator {
    pub(crate) store: Store,
    pub(crate) clock: Clock,
    pub(crate) config: Config,
    pub(crate) refusals: Arc<Refusals>,
    pub(crate) board_address: SocketAddr,
    pub(crate) board_links: BoardLinks,
    pub(crate) feed: Feed,
    pub(crate) fetches: Fetches,
    pub(crate) reviewing: Reviewing,
    pub(crate) review_worktrees: PathBuf,
    pub(crate) listening: Listening,
    pub(crate) heard: Notify,
    pub(crate) worktrees_to_tidy: Notify,
    pub(crate) waits: Waits,
    pub(crate) panes: Panes,
    opened: UnboundedSender<OpenPort>,
    open_ports: Mutex<BTreeMap<i64, watch::Sender<()>>>,
    started_at: Timestamp,
}

impl Coordinator {
    pub(crate) async fn start(
        store: Store,
        paths: &Paths,
        clock: Clock,
        config: Config,
        board_address: SocketAddr,
    ) -> Result<(Self, UnboundedReceiver<OpenPort>), StoreError> {
        let (opened, to_serve) = unbounded_channel();
        let coordinator = Self {
            started_at: clock.now(),
            listening: Listening::start(&clock),
            heard: Notify::new(),
            worktrees_to_tidy: Notify::new(),
            waits: Waits::new(),
            panes: Panes::new(),
            store,
            clock,
            config,
            refusals: Arc::default(),
            board_address,
            board_links: BoardLinks::default(),
            feed: Feed::new(),
            fetches: Fetches::default(),
            reviewing: Reviewing::default(),
            review_worktrees: paths.review_worktrees(),
            opened,
            open_ports: Mutex::default(),
        };
        let workers = coordinator.store.workers().await?;
        for worker in workers.into_iter().filter(|worker| !worker.is_removed) {
            let (name, port) = (worker.name.clone(), worker.port);
            match WorkerPort::open(worker).await {
                Ok(port) => coordinator.open(port),
                Err(error) => {
                    tracing::warn!(worker = name, port, %error, "could not open a Worker's port");
                }
            }
        }
        Ok((coordinator, to_serve))
    }

    pub(crate) fn open(&self, port: WorkerPort) {
        let (close, closing) = watch::channel(());
        self.open_ports().insert(port.worker, close);
        let _ = self.opened.send(OpenPort { port, closing });
    }

    pub(crate) async fn close(&self, worker: i64) {
        let close = self.open_ports().remove(&worker);
        if let Some(close) = close {
            let _ = close.send(());
            close.closed().await;
        }
    }

    pub(crate) fn has_open_port(&self, worker: i64) -> bool {
        self.open_ports().contains_key(&worker)
    }

    fn open_ports(&self) -> MutexGuard<'_, BTreeMap<i64, watch::Sender<()>>> {
        self.open_ports
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Creates a Project and records it.
    pub async fn create_project(&self, name: &ProjectName, door: Door) -> Result<(), ChangeError> {
        self.store
            .create_project(name, self.clock.now(), door)
            .await
    }

    /// Gives a Project another name and records it.
    pub async fn rename_project(
        &self,
        rename: &ProjectRename,
        door: Door,
    ) -> Result<(), ChangeError> {
        self.store
            .rename_project(rename, self.clock.now(), door)
            .await
    }

    /// Every Project, by name.
    pub async fn projects(&self) -> Result<Vec<Project>, StoreError> {
        self.store.projects().await
    }

    /// Adds Tasks, all or none, and records each.
    pub async fn add_tasks(&self, tasks: &NewTasks, door: Door) -> Result<AddedTasks, ChangeError> {
        let added = self.store.add_tasks(tasks, self.clock.now(), door).await?;
        self.waits.look_again();
        Ok(added)
    }

    /// Edits a Task that no Worker holds, and records what changed. An edit that changes nothing is
    /// not recorded.
    pub async fn edit_task(&self, edit: &TaskEdit, door: Door) -> Result<(), ChangeError> {
        self.store.edit_task(edit, &self.silence(), door).await?;
        self.waits.look_again();
        Ok(())
    }

    /// Ends a Task for good, and the Claim on it when there is one, and records it.
    pub async fn cancel_task(&self, cancel: &TaskAndReason, door: Door) -> Result<(), ChangeError> {
        let silence = self.silence();
        let waited = self.store.cancel_task(cancel, &silence, door).await?;
        self.stop_waiting(waited);
        self.waits.look_again();
        self.tidy_up(Some(cancel.task)).await;
        Ok(())
    }

    /// Ends the Claim on a Task, so that it can be claimed again, and records it.
    pub async fn release_task(
        &self,
        release: &TaskAndReason,
        door: Door,
    ) -> Result<(), ChangeError> {
        let silence = self.silence();
        let waited = self.store.release_task(release, &silence, door).await?;
        self.stop_waiting(waited);
        self.waits.look_again();
        self.tidy_up(Some(release.task)).await;
        Ok(())
    }

    /// The Tasks a filter leaves, oldest first.
    pub async fn tasks(&self, filter: &TaskFilter) -> Result<Vec<TaskSummary>, ReadError> {
        self.store.tasks(filter, &self.silence()).await
    }

    /// One Task in full.
    pub async fn task(&self, id: TaskId) -> Result<Task, ReadError> {
        self.store.task(id, &self.silence()).await
    }

    /// The record of host-side changes, oldest first.
    pub async fn history(&self, filter: &HistoryFilter) -> Result<Vec<HostSideChange>, ReadError> {
        self.store.history(filter).await
    }

    /// Follows what is updated from now on. Read after asking for this, so that nothing is missed.
    #[must_use]
    pub fn updates(&self) -> Updates {
        self.feed.follow()
    }

    /// What the Coordinator says about itself.
    #[must_use]
    pub fn status(&self) -> Status {
        let uptime = self.clock.now().duration_since(self.started_at);
        Status {
            version: VERSION,
            commit: COMMIT,
            protocol_version: brig_proto::PROTOCOL_VERSION,
            uptime: uptime.try_into().unwrap_or_default(),
        }
    }

    pub(crate) async fn record_start(&self) -> Result<i64, StoreError> {
        self.store.record_start(self.started_at).await
    }

    pub(crate) async fn record_signs_of_life(&self, run: i64) -> ! {
        let mut last_alive_at = self.started_at;
        loop {
            let next = self.clock.sleep_since(last_alive_at, BETWEEN_SIGNS_OF_LIFE);
            tokio::select! {
                () = next => {
                    last_alive_at = self.clock.now();
                    if let Err(error) = self.store.record_alive(run, last_alive_at).await {
                        let error: &dyn Error = &error;
                        tracing::warn!(error, "could not record that the Coordinator is alive");
                    }
                    self.feed.tell(Update::Status);
                }
                () = self.listening.woke() => {}
            }
            self.record_wakes(run).await;
        }
    }

    pub(crate) async fn record_wakes(&self, run: i64) {
        self.listening.look(&self.clock);
        while let Some(woke_at) = self.listening.first_unrecorded_wake() {
            if let Err(error) = self.store.record_wake(run, woke_at).await {
                let error: &dyn Error = &error;
                tracing::warn!(error, "could not record that the machine woke");
                return;
            }
            self.listening.forget_recorded_wake(woke_at);
        }
    }
}
