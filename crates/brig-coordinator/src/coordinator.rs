use std::collections::BTreeMap;
use std::error::Error;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use brig_domain::{
    HistoryFilter, LinearWorkspace, NewTasks, ProjectName, ProjectRename, ShownClaim,
    TaskAndReason, TaskEdit, TaskFilter, TaskId,
};
use jiff::Timestamp;
use tokio::sync::Notify;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::watch;

use crate::alerts::Alerts;
use crate::board_sessions::BoardLinks;
use crate::feed::{Feed, Unstored};
use crate::git::Fetches;
use crate::panes::Panes;
use crate::refusals::Refusals;
use crate::reviews::Reviewing;
use crate::silence::Listening;
use crate::store::Store;
use crate::to_its_end::ToItsEnd;
use crate::waiting::Waits;
use crate::worker_port::{OpenPort, WorkerPort};
use crate::{
    AddedTasks, COMMIT, ChangeError, Clock, Config, Door, HostSideChange, PastClaim, Paths,
    Project, ReadError, Status, StoreError, Task, TaskSummary, Update, Updates, VERSION,
};

const BETWEEN_SIGNS_OF_LIFE: Duration = Duration::from_secs(60);
const SECONDS_OF_A_DAY: u64 = 24 * 60 * 60;

/// The one layer that every door to the Coordinator calls.
pub struct Coordinator {
    pub(crate) store: Store,
    pub(crate) clock: Clock,
    pub(crate) config: Config,
    pub(crate) refusals: Arc<Refusals>,
    pub(crate) alerts: Arc<Alerts>,
    pub(crate) board_address: SocketAddr,
    pub(crate) board_links: BoardLinks,
    pub(crate) feed: Feed,
    pub(crate) fetches: Fetches,
    pub(crate) reviewing: Reviewing,
    pub(crate) review_worktrees: PathBuf,
    pub(crate) listening: Listening,
    pub(crate) heard: Notify,
    pub(crate) worktrees_to_tidy: Notify,
    pub(crate) packs_to_tidy: Notify,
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
        #[cfg(test)]
        assert_ne!(
            config.alert_command,
            Config::default().alert_command,
            "a Coordinator of a test would raise notifications on this desktop"
        );
        let (opened, to_serve) = unbounded_channel();
        let feed = Feed::new();
        let coordinator = Self {
            started_at: clock.now(),
            listening: Listening::start(&clock),
            heard: Notify::new(),
            worktrees_to_tidy: Notify::new(),
            packs_to_tidy: Notify::new(),
            waits: Waits::new(),
            panes: Panes::new(feed.clone()),
            store,
            clock,
            config,
            refusals: Arc::default(),
            alerts: Arc::default(),
            board_address,
            board_links: BoardLinks::default(),
            feed,
            fetches: Fetches::default(),
            reviewing: Reviewing::default(),
            review_worktrees: paths.review_worktrees(),
            opened,
            open_ports: Mutex::default(),
        };
        let quiet_periods = coordinator.store.quiet_periods().await?;
        coordinator.listening.know(quiet_periods);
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

    /// Creates a Project and records it. Once begun this runs to its end, also when the caller stops
    /// waiting for it.
    pub async fn create_project(
        self: &Arc<Self>,
        name: &ProjectName,
        door: Door,
    ) -> Result<(), ChangeError> {
        let name = name.clone();
        self.to_its_end(move |coordinator| async move {
            let at = coordinator.clock.now();
            coordinator.store.create_project(&name, at, door).await?;
            coordinator.tell(Update::Project);
            Ok(())
        })
        .await
    }

    /// Gives a Project another name and records it. Once begun this runs to its end, also when the
    /// caller stops waiting for it.
    pub async fn rename_project(
        self: &Arc<Self>,
        rename: &ProjectRename,
        door: Door,
    ) -> Result<(), ChangeError> {
        let rename = rename.clone();
        self.to_its_end(move |coordinator| async move {
            let at = coordinator.clock.now();
            coordinator.store.rename_project(&rename, at, door).await?;
            coordinator.tell(Update::Project);
            Ok(())
        })
        .await
    }

    /// Every Project, by name.
    pub async fn projects(&self) -> Result<Vec<Project>, StoreError> {
        self.store.projects().await
    }

    /// Adds Tasks, all or none, and records each. Once begun this runs to its end, also when the
    /// caller stops waiting for it.
    pub async fn add_tasks(
        self: &Arc<Self>,
        tasks: &NewTasks,
        door: Door,
    ) -> Result<AddedTasks, ChangeError> {
        let tasks = tasks.clone();
        self.to_its_end(move |coordinator| async move {
            let at = coordinator.clock.now();
            let added = coordinator.store.add_tasks(&tasks, at, door);
            let (added, came_from) = added.await?;
            coordinator.let_waits_look_again();
            for &id in added.ids.iter().chain(&came_from) {
                coordinator.tell(Update::Task(id));
            }
            Ok(added)
        })
        .await
    }

    /// Edits a Task that no Worker holds, and records what changed. An edit that changes nothing is
    /// not recorded. Once begun this runs to its end, also when the caller stops waiting for it.
    pub async fn edit_task(
        self: &Arc<Self>,
        edit: &TaskEdit,
        door: Door,
    ) -> Result<(), ChangeError> {
        let edit = edit.clone();
        self.to_its_end(move |coordinator| async move {
            let silence = coordinator.silence();
            coordinator.store.edit_task(&edit, &silence, door).await?;
            coordinator.let_waits_look_again();
            coordinator.tell(Update::Task(edit.task));
            Ok(())
        })
        .await
    }

    /// Ends a Task for good, and the Claim on it when there is one, and records it. Once begun this
    /// runs to its end, also when the caller stops waiting for it.
    pub async fn cancel_task(
        self: &Arc<Self>,
        cancel: &TaskAndReason,
        door: Door,
    ) -> Result<(), ChangeError> {
        let cancel = cancel.clone();
        self.to_its_end(move |coordinator| async move {
            let silence = coordinator.silence();
            let cancelled = coordinator.store.cancel_task(&cancel, &silence, door);
            coordinator
                .tell_claim_ended(cancelled.await?, cancel.task)
                .await;
            Ok(())
        })
        .await
    }

    /// Ends the Claim on a Task, so that it can be claimed again, and records it. Once begun this runs
    /// to its end, also when the caller stops waiting for it.
    pub async fn release_task(
        self: &Arc<Self>,
        release: &TaskAndReason,
        door: Door,
    ) -> Result<(), ChangeError> {
        let release = release.clone();
        self.to_its_end(move |coordinator| async move {
            let silence = coordinator.silence();
            let released = coordinator.store.release_task(&release, &silence, door);
            coordinator
                .tell_claim_ended(released.await?, release.task)
                .await;
            Ok(())
        })
        .await
    }

    /// Releases a Task for the Operator at the board: ends the Claim that the page showed, and
    /// records it. Refused when another Claim is the current one, and when nothing of what the page
    /// showed holds its Worker up any more, whatever holds it up now. Once begun this runs to its
    /// end, also when the caller stops waiting for it.
    pub async fn release_claim(
        self: &Arc<Self>,
        release: &TaskAndReason,
        claim: ShownClaim,
    ) -> Result<(), ChangeError> {
        let release = release.clone();
        self.to_its_end(move |coordinator| async move {
            let silence = coordinator.silence();
            let released = coordinator.store.release_claim(&release, claim, &silence);
            coordinator
                .tell_claim_ended(released.await?, release.task)
                .await;
            Ok(())
        })
        .await
    }

    /// A Claim there is or was on a Task. None when the Task never had it.
    pub async fn claim(
        &self,
        task: TaskId,
        claim: ShownClaim,
    ) -> Result<Option<PastClaim>, ReadError> {
        Ok(self.store.claim(task, claim).await?)
    }

    /// The Tasks a filter leaves, oldest first.
    pub async fn tasks(&self, filter: &TaskFilter) -> Result<Vec<TaskSummary>, ReadError> {
        let mut tasks = self.store.tasks(filter, &self.silence()).await?;
        if filter.leaves_out_folded {
            tasks.retain(|task| !self.is_folded(task));
        }
        Ok(tasks)
    }

    /// Whether a Task ended longer ago than the configuration's `fold_ended_after_days`, which is
    /// when a list folds it away.
    #[must_use]
    pub fn is_folded(&self, task: &TaskSummary) -> bool {
        let days = u64::from(self.config.fold_ended_after_days);
        let unfolded = Duration::from_secs(days * SECONDS_OF_A_DAY);
        let folded_before = self.clock.now().checked_sub(unfolded);
        task.ended_at
            .zip(folded_before.ok())
            .is_some_and(|(ended_at, folded_before)| ended_at < folded_before)
    }

    /// The most bytes the text of an Attachment may hold, feedback included.
    #[must_use]
    pub fn attachment_bytes(&self) -> u32 {
        self.config.attachment_bytes
    }

    /// How many days after its end a Task is folded away.
    #[must_use]
    pub fn fold_ended_after_days(&self) -> u32 {
        self.config.fold_ended_after_days
    }

    /// The Operator's Linear workspace, when the configuration names it.
    #[must_use]
    pub fn linear_workspace(&self) -> Option<&LinearWorkspace> {
        self.config.linear_workspace.as_ref()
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
            alert_command: self.alert_command_standing(),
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
                    self.record_alive(run, last_alive_at).await;
                    self.feed.tell_unstored(Unstored::Status);
                }
                () = self.listening.woke() => {}
            }
            self.record_wakes(run).await;
        }
    }

    pub(crate) async fn record_stop(&self, run: i64) {
        self.record_wakes(run).await;
        self.record_alive(run, self.clock.now()).await;
    }

    async fn record_alive(&self, run: i64, at: Timestamp) {
        if let Err(error) = self.store.record_alive(run, at).await {
            let error: &dyn Error = &error;
            tracing::warn!(error, "could not record that the Coordinator is alive");
        }
    }

    async fn record_wakes(&self, run: i64) {
        self.listening.look();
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

impl ToItsEnd {
    async fn tell_claim_ended(&self, waited: Option<i64>, task: TaskId) {
        self.stop_waiting(waited).await;
        self.let_waits_look_again();
        self.tell(Update::Task(task));
        self.tidy_up(Some(task)).await;
    }
}

#[cfg(test)]
mod tests {
    use brig_domain::TaskState;
    use brig_proto::host::Priority;

    use super::*;
    use crate::claims::tests::{add, cancel, hand_in_a_report, live, served_as, start};

    const DAY: Duration = Duration::from_secs(SECONDS_OF_A_DAY);
    const MOMENT: Duration = Duration::from_millis(1);

    async fn unfolded(coordinator: &Coordinator, state: Option<TaskState>) -> Vec<i64> {
        let filter = TaskFilter {
            state,
            leaves_out_folded: true,
            ..TaskFilter::default()
        };
        let tasks = coordinator.tasks(&filter).await.unwrap();
        tasks.into_iter().map(|task| task.id.0).collect()
    }

    #[tokio::test]
    async fn a_task_is_folded_once_it_ended_more_than_the_days_ago() {
        let (time, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
        let config = Config {
            fold_ended_after_days: 3,
            ..Config::default()
        };
        let served = served_as(clock, config).await;
        let coordinator = &served.coordinator;
        let complete = add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        start(coordinator, ada).await;
        hand_in_a_report(coordinator, ada, complete).await;
        time.pass(DAY);
        let cancelled = add(coordinator, "web", Priority::Normal, &[]).await;
        cancel(coordinator, cancelled).await.unwrap();
        let ready = add(coordinator, "web", Priority::Normal, &[complete]).await;

        time.pass(2 * DAY);
        let everything = [complete, cancelled, ready];
        assert_eq!(unfolded(coordinator, None).await, everything);
        time.pass(MOMENT);
        assert_eq!(unfolded(coordinator, None).await, [cancelled, ready]);
        let state = Some(TaskState::Complete);
        assert_eq!(unfolded(coordinator, state).await, [0; 0]);
        time.pass(DAY);
        assert_eq!(unfolded(coordinator, None).await, [ready]);
        time.pass(1_000 * DAY);
        assert_eq!(unfolded(coordinator, None).await, [ready]);
        let all = coordinator.tasks(&TaskFilter::default()).await.unwrap();
        assert_eq!(all.len(), 3);
    }

    #[tokio::test]
    async fn a_fold_older_than_time_folds_nothing() {
        let config = Config {
            fold_ended_after_days: u32::MAX,
            ..Config::default()
        };
        let served = served_as(Clock::system(), config).await;
        let coordinator = &served.coordinator;
        let task = add(coordinator, "web", Priority::Normal, &[]).await;
        cancel(coordinator, task).await.unwrap();
        assert_eq!(unfolded(coordinator, None).await, [task]);
    }
}
