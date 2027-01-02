use std::future::pending;
use std::ops::Deref;
use std::panic::resume_unwind;
use std::sync::Arc;
use std::thread;

use brig_domain::TaskId;
use tokio::sync::watch;

use crate::{Coordinator, Update};

pub struct ToItsEnd {
    coordinator: Arc<Coordinator>,
    caller: watch::Sender<()>,
}

impl Coordinator {
    pub(crate) async fn to_its_end<T, F>(
        self: &Arc<Self>,
        work: impl FnOnce(ToItsEnd) -> F + Send,
    ) -> T
    where
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
    {
        let (caller, _still_waits) = watch::channel(());
        let coordinator = Arc::clone(self);
        let work = work(ToItsEnd {
            coordinator,
            caller,
        });
        let running = tokio::spawn(async move {
            let _logged = LogsAPanic;
            work.await
        });
        match running.await {
            Ok(done) => done,
            Err(error) => match error.try_into_panic() {
                Ok(panic) => resume_unwind(panic),
                Err(_) => pending().await,
            },
        }
    }
}

impl ToItsEnd {
    pub async fn while_awaited<T>(&self, work: impl Future<Output = T>) -> Option<T> {
        tokio::select! {
            biased;
            () = self.caller.closed() => None,
            done = work => Some(done),
        }
    }

    pub fn tell(&self, update: Update) {
        self.feed.tell(update, self);
    }

    pub fn let_waits_look_again(&self) {
        self.waits.look_again(self);
    }

    pub async fn tidy_up(&self, task: Option<TaskId>) {
        self.tidy_up_refs(task).await;
        self.worktrees_to_tidy.notify_one();
    }
}

impl Deref for ToItsEnd {
    type Target = Arc<Coordinator>;

    fn deref(&self) -> &Arc<Coordinator> {
        &self.coordinator
    }
}

struct LogsAPanic;

impl Drop for LogsAPanic {
    fn drop(&mut self) {
        if thread::panicking() {
            tracing::error!("work that the Coordinator had begun ended in a panic");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::iter::from_fn;
    use std::pin::Pin;
    use std::sync::mpsc::{self, Sender};
    use std::task::{Context, Wake, Waker};
    use std::time::Duration;

    use brig_domain::{
        AttachmentId, AttachmentLabel, BoardSecretHash, Move, NewDeclaration, NewMove,
        ProjectRename, TaskEdit,
    };
    use brig_proto::host::edit_repository_request::WatchedPathEdit;
    use brig_proto::host::{
        AddRepositoryRequest, EditRepositoryRequest, EditTaskRequest, Priority, WatchedPath,
    };
    use brig_proto::worker::DeclareRequest;
    use jiff::Timestamp;
    use tokio::sync::Notify;
    use tokio::task::yield_now;
    use tokio::time::timeout;

    use super::*;
    use crate::attachments::tests::{attach, guide};
    use crate::claims::tests::{add, cancel, live, next, release, served};
    use crate::implementing::tests::{Building, is_alive, until};
    use crate::random_calls::stored::Tables;
    use crate::server::tests::{Served, register_repository};
    use crate::{Clock, Door, Updates};

    const NOT_LEFT: usize = 1_000;
    const HANGS: &str = "sleep 1000 & echo $! $$ > \"$HERE/processes\"; wait";

    type Call<'a> = Pin<Box<dyn Future<Output = ()> + Send + 'a>>;

    struct Woken(Notify);

    impl Wake for Woken {
        fn wake(self: Arc<Self>) {
            self.0.notify_one();
        }
    }

    struct Left {
        was_answered: bool,
        was_told: bool,
        woke_the_waits: bool,
    }

    fn told(updates: &mut Updates) -> Vec<Update> {
        from_fn(|| updates.at_once()).collect()
    }

    async fn is_answered_within(call: &mut Call<'_>, moments: usize) -> bool {
        let woken = Arc::new(Woken(Notify::new()));
        let waker = Waker::from(Arc::clone(&woken));
        for _ in 0..moments {
            if call
                .as_mut()
                .poll(&mut Context::from_waker(&waker))
                .is_ready()
            {
                return true;
            }
            woken.0.notified().await;
        }
        call.as_mut()
            .poll(&mut Context::from_waker(&waker))
            .is_ready()
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "this ends a test that nothing else would end"
    )]
    async fn soon<T>(work: impl Future<Output = T>) -> T {
        let done = timeout(Duration::from_secs(20), work).await;
        done.expect("it took more than 20 seconds")
    }

    async fn is_over(coordinator: &Arc<Coordinator>, holders: usize) {
        soon(async {
            while Arc::strong_count(coordinator) > holders {
                yield_now().await;
            }
        })
        .await;
    }

    async fn hold_the_next_commit(coordinator: &Arc<Coordinator>) -> (Arc<Notify>, Sender<()>) {
        let is_committing = Arc::new(Notify::new());
        let (commits, held) = mpsc::channel();
        let mut held = Some(held);
        let reached = Arc::clone(&is_committing);
        let mut writing = coordinator.store.pool().acquire().await.unwrap();
        let mut handle = writing.lock_handle().await.unwrap();
        handle.set_commit_hook(move || {
            if let Some(held) = held.take() {
                reached.notify_one();
                let _ = held.recv();
            }
            true
        });
        (is_committing, commits)
    }

    async fn is_fetched(coordinator: &Arc<Coordinator>) {
        let fetched = "SELECT max(fetched_bytes) > 0 FROM claims";
        let pool = coordinator.store.reading_pool();
        while !sqlx::query_scalar::<_, bool>(fetched)
            .fetch_one(pool)
            .await
            .unwrap()
        {
            yield_now().await;
        }
    }

    async fn leave(
        coordinator: &Arc<Coordinator>,
        mut call: Call<'_>,
        moment: usize,
        update: Update,
    ) -> Left {
        let pool = coordinator.store.pool();
        let tables = Tables::of(pool).await;
        let before = tables.rows(pool).await;
        let (mut updates, waits) = (coordinator.updates(), coordinator.waits.changes());
        let holders = Arc::strong_count(coordinator);
        let was_answered = is_answered_within(&mut call, moment).await;
        drop(call);
        is_over(coordinator, holders).await;
        let was_told = told(&mut updates).contains(&update);
        let is_stored = before != tables.rows(pool).await;
        assert_eq!(
            was_told, is_stored,
            "{update:?} after a caller left at moment {moment}"
        );
        Left {
            was_answered,
            was_told,
            woke_the_waits: waits.has_changed().unwrap(),
        }
    }

    fn case<'a>(
        update: Update,
        wakes_the_waits: bool,
        call: impl Future<Output = ()> + Send + 'a,
    ) -> (Update, bool, Call<'a>) {
        (update, wakes_the_waits, Box::pin(call))
    }

    struct Ready {
        building: Building,
        other: i64,
        bob: i64,
        follow_up: i64,
        implements: NewMove,
    }

    impl Ready {
        async fn new() -> Self {
            let building = Building::of(&["schema"]).await;
            let coordinator = building.coordinator();
            register_repository(coordinator, "unused").await;
            let other = add(coordinator, "web", Priority::Normal, &[]).await;
            let bob = live(coordinator, "bob").await;
            let secret = BoardSecretHash::of("secret");
            let at = coordinator.clock.now();
            let started = coordinator.store.start_board_session(&secret, at);
            started.await.unwrap();
            let head = building.commits(&[("a", "a\n")]);
            let evidence = building.attach(AttachmentLabel::Evidence).await;
            Self {
                other,
                bob,
                follow_up: building.attach(AttachmentLabel::FollowUp).await,
                implements: building.made("schema", Some(&building.start), &head, evidence),
                building,
            }
        }

        fn declares(&self) -> NewDeclaration {
            let request = DeclareRequest {
                task_id: self.building.task,
                change: "schema".into(),
                touches_interface: true,
                ..Default::default()
            };
            request.try_into().unwrap()
        }

        fn edits(&self) -> TaskEdit {
            let request = EditTaskRequest {
                id: self.other,
                title: Some("Look again".into()),
                ..Default::default()
            };
            request.try_into().unwrap()
        }

        fn calls(&self) -> Vec<(Update, bool, Call<'_>)> {
            let coordinator = self.building.coordinator();
            let (worker, task) = (self.building.worker, self.building.task);
            let changed = Update::Task(TaskId(task));
            let other = Update::Task(TaskId(self.other));
            vec![
                case(Update::Project, false, async move {
                    let name = "shop".parse().unwrap();
                    let created = coordinator.create_project(&name, Door::Socket);
                    created.await.unwrap();
                }),
                case(Update::Project, false, async move {
                    let rename = ProjectRename {
                        old_name: "web".parse().unwrap(),
                        new_name: "site".parse().unwrap(),
                    };
                    let renamed = coordinator.rename_project(&rename, Door::Socket);
                    renamed.await.unwrap();
                }),
                case(Update::Repositories, false, async move {
                    let request = AddRepositoryRequest {
                        name: "another".into(),
                        path: self.building.checkout().to_str().unwrap().into(),
                        ..Default::default()
                    };
                    let new = request.try_into().unwrap();
                    let added = coordinator.add_repository(&new, Door::Socket);
                    added.await.unwrap();
                }),
                case(Update::Repositories, false, async move {
                    let request = EditRepositoryRequest {
                        name: "unused".into(),
                        path: Some(self.building.checkout().to_str().unwrap().into()),
                        watched_path_edit: Some(WatchedPathEdit::Add(WatchedPath {
                            pattern: "*.key".into(),
                            label: "Keys".into(),
                        })),
                        ..Default::default()
                    };
                    let edit = request.try_into().unwrap();
                    let edited = coordinator.edit_repository(&edit, Door::Socket);
                    edited.await.unwrap();
                }),
                case(Update::Repositories, false, async move {
                    let name = "unused".parse().unwrap();
                    let removed = coordinator.remove_repository(&name, Door::Socket);
                    removed.await.unwrap();
                }),
                case(Update::Task(TaskId(self.other + 1)), true, async move {
                    add(coordinator, "web", Priority::Low, &[]).await;
                }),
                case(other, true, async move {
                    let edited = coordinator.edit_task(&self.edits(), Door::Socket).await;
                    edited.unwrap();
                }),
                case(changed, true, async move {
                    cancel(coordinator, task).await.unwrap();
                }),
                case(changed, true, async move {
                    release(coordinator, task).await.unwrap();
                }),
                case(changed, true, async move {
                    guide(coordinator, task, "- Mind this").await.unwrap();
                }),
                case(changed, false, async move {
                    let id = AttachmentId(self.follow_up);
                    let marked = coordinator.mark_follow_up(id, true, Door::Socket);
                    marked.await.unwrap();
                }),
                case(Update::BoardSessions, false, async move {
                    coordinator.end_board_sessions().await.unwrap();
                }),
                case(other, true, async move {
                    drop(coordinator.next_task(self.bob).await.unwrap());
                }),
                case(changed, false, async move {
                    let label = AttachmentLabel::Plan;
                    let added = attach(coordinator, worker, task, label, "- Anew").await;
                    added.unwrap();
                }),
                case(changed, false, async move {
                    let declared = coordinator.declare(worker, self.declares()).await;
                    declared.unwrap();
                }),
                case(changed, true, async move {
                    coordinator.resume(worker, TaskId(task)).await.unwrap();
                }),
                case(changed, true, async move {
                    let made = self.implements.clone();
                    coordinator.implement(worker, made).await.unwrap();
                }),
            ]
        }
    }

    #[tokio::test]
    async fn a_caller_that_leaves_at_any_moment_leaves_no_change_or_one_that_is_told() {
        let count = Ready::new().await.calls().len();
        for which in 0..count {
            let mut ready = Ready::new().await;
            for moment in 0..NOT_LEFT {
                let (update, wakes, call) = ready.calls().swap_remove(which);
                let left = leave(ready.building.coordinator(), call, moment, update).await;
                assert_eq!(left.woke_the_waits, left.was_told && wakes, "{update:?}");
                if left.was_answered {
                    assert!(left.was_told, "{update:?}");
                    break;
                }
                if left.was_told {
                    ready = Ready::new().await;
                }
            }
        }
    }

    #[tokio::test]
    async fn a_report_whose_worker_leaves_at_any_moment_is_not_taken_or_told() {
        for moment in 0..NOT_LEFT {
            let building = Building::a_report().await;
            let commit = building.commits(&[("a", "1\n")]);
            let made = building.report(Some(&commit), None).await;
            let coordinator = building.coordinator();
            let call = Box::pin(async {
                let taken = coordinator.make_move(building.worker, made).await;
                taken.unwrap();
            });
            let update = Update::Task(TaskId(building.task));
            let left = leave(coordinator, call, moment, update).await;
            assert_eq!(left.woke_the_waits, left.was_told);
            if left.was_answered {
                assert!(left.was_told);
                break;
            }
        }
    }

    async fn fetching(clock: Clock, is_a_report: bool) -> (Building, NewMove) {
        let building = if is_a_report {
            Building::a_report_at(clock).await
        } else {
            Building::planning(clock, &["schema"]).await
        };
        let head = building.commits(&[("a", "a\n")]);
        let made = if is_a_report {
            building.report(Some(&head), None).await
        } else {
            let evidence = building.attach(AttachmentLabel::Evidence).await;
            building.made("schema", Some(&building.start), &head, evidence)
        };
        (building, made)
    }

    async fn make(coordinator: Arc<Coordinator>, worker: i64, made: NewMove) {
        if made.kind() == Move::Implement {
            coordinator.implement(worker, made).await.unwrap();
        } else {
            coordinator.make_move(worker, made).await.unwrap();
        }
    }

    #[tokio::test]
    async fn a_fetch_that_nobody_waits_for_is_killed_and_changes_nothing() {
        for is_a_report in [false, true] {
            let (_stands_still, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
            let (building, made) = fetching(clock, is_a_report).await;
            let (coordinator, worker) = (building.coordinator(), building.worker);
            building.sandbox_runs(HANGS);
            let pool = coordinator.store.pool();
            let tables = Tables::of(pool).await;
            let before = tables.rows(pool).await;
            let mut updates = coordinator.updates();
            let holders = Arc::strong_count(coordinator);
            let call = tokio::spawn(make(Arc::clone(coordinator), worker, made.clone()));
            let file = building.directory.path().join("processes");
            let processes = || fs::read_to_string(&file).unwrap_or_default();
            until(|| processes().ends_with('\n')).await;
            call.abort();
            assert!(call.await.unwrap_err().is_cancelled());
            is_over(coordinator, holders).await;
            for process in processes().split_whitespace() {
                until(|| !is_alive(process)).await;
            }
            assert!(before == tables.rows(pool).await);
            assert_eq!(told(&mut updates), []);
            assert_eq!(building.objects_of_failed_fetches(), 0);
            building.sandbox_runs("shift; exec git upload-pack \"$SANDBOX\"");
            make(Arc::clone(coordinator), worker, made).await;
        }
    }

    #[tokio::test]
    async fn a_move_whose_worker_leaves_once_it_is_fetched_is_stored_and_told() {
        for is_a_report in [false, true] {
            let (building, made) = fetching(Clock::system(), is_a_report).await;
            let (coordinator, worker) = (building.coordinator(), building.worker);
            let task = TaskId(building.task);
            let mut updates = coordinator.updates();
            let holders = Arc::strong_count(coordinator);
            tokio::select! {
                biased;
                () = is_fetched(coordinator) => {}
                () = make(Arc::clone(coordinator), worker, made.clone()) => {}
            }
            is_over(coordinator, holders).await;
            assert_eq!(told(&mut updates), [Update::Task(task)]);
            let moves = "SELECT count(*) FROM moves WHERE kind IN ('implement', 'report')";
            let moves = sqlx::query_scalar::<_, i64>(moves);
            let moves = moves.fetch_one(coordinator.store.pool()).await.unwrap();
            assert_eq!(moves, 1);
            assert_eq!(building.refs().len(), 1);
        }
    }

    #[tokio::test]
    async fn nothing_is_claimed_for_a_worker_that_left_while_it_waited_for_its_turn() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let task = add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        let pool = coordinator.store.pool();
        let tables = Tables::of(pool).await;
        let before = tables.rows(pool).await;
        let mut updates = coordinator.updates();
        let holders = Arc::strong_count(coordinator);
        let holds_up_every_write = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
        let mut call: Call<'_> = Box::pin(async { drop(coordinator.next_task(ada).await) });
        assert!(!is_answered_within(&mut call, 0).await);
        for _ in 0..100 {
            yield_now().await;
        }
        drop(call);
        holds_up_every_write.rollback().await.unwrap();
        is_over(coordinator, holders).await;
        assert!(before == tables.rows(pool).await);
        assert_eq!(told(&mut updates), []);
        let bob = live(coordinator, "bob").await;
        assert_eq!(next(coordinator, bob).await, Some((task, true)));
    }

    #[tokio::test]
    async fn a_claim_stored_as_its_worker_left_is_told_and_given_when_it_asks_again() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let task = add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        let pool = coordinator.store.pool();
        let tables = Tables::of(pool).await;
        let before = tables.rows(pool).await;
        let mut updates = coordinator.updates();
        let holders = Arc::strong_count(coordinator);
        let (is_committing, commits) = hold_the_next_commit(coordinator).await;
        let mut call: Call<'_> = Box::pin(async {
            next(coordinator, ada).await;
        });
        assert!(!is_answered_within(&mut call, 0).await);
        soon(is_committing.notified()).await;
        drop(call);
        drop(commits);
        is_over(coordinator, holders).await;
        assert!(before != tables.rows(pool).await);
        assert_eq!(told(&mut updates), [Update::Task(TaskId(task))]);
        assert_eq!(next(coordinator, ada).await, Some((task, true)));
        let claims = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM claims");
        assert_eq!(claims.fetch_one(pool).await.unwrap(), 1);
    }

    #[tokio::test]
    async fn a_move_made_again_while_it_is_stored_waits_and_is_answered() {
        for is_a_report in [false, true] {
            let (building, made) = fetching(Clock::system(), is_a_report).await;
            let (coordinator, worker) = (building.coordinator(), building.worker);
            let mut call: Call<'_> = Box::pin(make(Arc::clone(coordinator), worker, made.clone()));
            assert!(!is_answered_within(&mut call, 0).await);
            soon(is_fetched(coordinator)).await;
            drop(call);
            make(Arc::clone(coordinator), worker, made).await;
        }
    }

    #[tokio::test]
    async fn who_reads_at_every_update_ends_with_the_newest_of_changes_that_ran_on() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let mut updates = coordinator.updates();
        let holders = Arc::strong_count(coordinator);
        for number in 0..30 {
            let name = format!("project-{number}").parse().unwrap();
            let mut call: Call<'_> = Box::pin(async {
                drop(coordinator.create_project(&name, Door::Socket).await);
            });
            assert!(!is_answered_within(&mut call, 0).await);
        }
        let before = 2;
        let mut read = before;
        for _ in 0..30 {
            assert_eq!(soon(updates.next()).await, Some(Update::Project));
            read = coordinator.projects().await.unwrap().len();
        }
        is_over(coordinator, holders).await;
        assert_eq!(read, before + 30);
    }

    #[tokio::test]
    async fn a_change_whose_caller_left_is_made_before_the_coordinator_has_stopped() {
        let served = Served::new(Clock::system()).await;
        let coordinator = Arc::clone(&served.coordinator);
        let pool = coordinator.store.pool().clone();
        let holds_up_every_write = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
        let name = "web".parse().unwrap();
        let mut call: Call<'_> = Box::pin(async {
            drop(coordinator.create_project(&name, Door::Socket).await);
        });
        assert!(!is_answered_within(&mut call, 0).await);
        drop(call);
        yield_now().await;
        let (served, ()) = tokio::join!(served.restart(async || {}), async {
            for _ in 0..100 {
                yield_now().await;
            }
            holds_up_every_write.rollback().await.unwrap();
        });
        assert_eq!(served.coordinator.projects().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_panic_that_nobody_waits_for_is_logged() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let directory = tempfile::tempdir().unwrap();
        let log = directory.path().join("log");
        let logged = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(File::create(&log).unwrap());
        let logs = tracing::subscriber::set_default(logged.finish());
        let holders = Arc::strong_count(coordinator);
        let mut call: Call<'_> = Box::pin(coordinator.to_its_end(|coordinator| async move {
            coordinator.silence();
            panic!("as this test wants");
        }));
        assert!(!is_answered_within(&mut call, 0).await);
        drop(call);
        is_over(coordinator, holders).await;
        drop(logs);
        let log = fs::read_to_string(log).unwrap();
        assert!(log.contains("ended in a panic"), "{log}");
    }
}
