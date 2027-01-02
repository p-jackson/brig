use std::sync::Arc;

use brig_domain::TaskId;
use brig_proto::worker::{Refusal, RefusalReason};

use crate::coordinator::Coordinator;
use crate::to_its_end::ToItsEnd;
use crate::{StoreError, Task, TaskSummary, Update};

/// The Task a Worker is to work on.
#[derive(Debug)]
pub struct NextTask {
    /// The Task.
    pub task: Task,
    /// Whether the Worker has yet to confirm that it started.
    pub is_newly_claimed: bool,
}

/// How the host side ended a Claim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(rename_all = "snake_case")]
pub enum ClaimEnd {
    /// Its Task was cancelled.
    Cancelled,
    /// Its Task was released.
    Released,
    /// Its Task was cancelled because the Operator rejected its Changes.
    Rejected,
}

/// The Task a Worker held last, which the host side took back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LostTask {
    /// Its id.
    pub id: TaskId,
    /// Its title.
    pub title: String,
    /// How the Claim on it ended.
    pub end: ClaimEnd,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    Holds { id: TaskId, title: String },
    Lost(LostTask),
    HoldsNothing,
}

/// Why a Worker's call was not accepted.
#[derive(Debug, thiserror::Error)]
pub enum WorkerCallError {
    /// It names the Task that the Worker held last and that was taken back.
    #[error("Task {} is no longer held", .0.id)]
    NoLongerHeld(LostTask),
    /// The Coordinator refused it.
    #[error("{refusal}")]
    Refused {
        /// What the Worker is told.
        refusal: Box<Refusal>,
        /// The Task the call is about, once the Worker is known to be allowed to name it.
        task: Option<TaskId>,
    },
    /// The database failed.
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl WorkerCallError {
    pub(crate) fn about(self, task: TaskId) -> Self {
        match self {
            Self::Refused { refusal, .. } => Self::Refused {
                refusal,
                task: Some(task),
            },
            other => other,
        }
    }
}

impl From<Refusal> for WorkerCallError {
    fn from(refusal: Refusal) -> Self {
        Self::Refused {
            refusal: refusal.into(),
            task: None,
        }
    }
}

impl From<RefusalReason> for WorkerCallError {
    fn from(reason: RefusalReason) -> Self {
        Refusal::from(reason).into()
    }
}

impl From<sqlx::Error> for WorkerCallError {
    fn from(error: sqlx::Error) -> Self {
        Self::Store(error.into())
    }
}

impl Coordinator {
    pub(crate) async fn answer<T>(
        &self,
        worker: i64,
        call: impl Future<Output = Result<T, WorkerCallError>>,
    ) -> Result<T, WorkerCallError> {
        let answer = call.await;
        if matches!(answer, Ok(_) | Err(WorkerCallError::NoLongerHeld(_))) {
            self.count_silence_afresh(worker).await;
        }
        answer
    }

    pub(crate) async fn hello(&self, worker: i64) -> Result<(), WorkerCallError> {
        let at = self.clock.now();
        self.answer(worker, self.store.hello(worker, at)).await
    }

    /// Answers a Worker that asks what to work on: the Task it holds, or else one that is newly
    /// claimed for it, or none when there is nothing it may claim. Nothing is claimed for a caller
    /// that stops waiting before that is stored. Once it is, this runs to its end.
    pub async fn next_task(
        self: &Arc<Self>,
        worker: i64,
    ) -> Result<Option<NextTask>, WorkerCallError> {
        self.to_its_end(move |coordinator| async move { coordinator.claim_next(worker).await })
            .await
    }

    pub(crate) async fn confirm_start(
        &self,
        worker: i64,
        task: TaskId,
    ) -> Result<(), WorkerCallError> {
        let at = self.clock.now();
        self.answer(worker, self.store.confirm_start(worker, task, at))
            .await
    }

    pub(crate) async fn check_in(&self, worker: i64) -> Result<Standing, WorkerCallError> {
        let at = self.clock.now();
        self.answer(worker, self.store.check_in(worker, at)).await
    }

    pub(crate) async fn tasks_in_held_project(
        &self,
        worker: i64,
    ) -> Result<Vec<TaskSummary>, WorkerCallError> {
        let silence = self.silence();
        self.answer(worker, self.store.tasks_in_held_project(worker, &silence))
            .await
    }

    pub(crate) async fn task_in_held_project(
        &self,
        worker: i64,
        id: TaskId,
    ) -> Result<(Task, bool), WorkerCallError> {
        let silence = self.silence();
        self.answer(
            worker,
            self.store.task_in_held_project(worker, id, &silence),
        )
        .await
    }
}

impl ToItsEnd {
    pub async fn claim_next(&self, worker: i64) -> Result<Option<NextTask>, WorkerCallError> {
        self.listening.hear(worker);
        let silence = self.silence();
        let found = self.store.find_next_task(worker, &silence);
        let Some(found) = self.while_awaited(found).await else {
            return Ok(None);
        };
        let next = self.answer(worker, async {
            let (next, change) = found?;
            change.commit().await?;
            Ok(next)
        });
        let next = next.await?;
        if let Some(next) = next.as_ref().filter(|next| next.is_newly_claimed) {
            self.let_waits_look_again();
            self.tell(Update::Task(next.task.summary.id));
        }
        Ok(next)
    }
}

#[cfg(test)]
pub mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Arc;
    use std::time::Duration;

    use brig_domain::{
        AttachmentId, AttachmentLabel, BuiltChange, CheckedChange, ChecksResult, GivenReview,
        GivenVerdict, HeldUp, HistoryFilter, Move, MoveValues, NewMove, NewWorker, Progress,
        Recommendation, ReportedWork, ReviewResult, ReviewedChange, Reviewer, Stage, TaskFilter,
        TaskState,
    };
    use brig_proto::host::{
        self, AddTasksRequest, CancelTaskRequest, EditTaskRequest, Priority, ReleaseTaskRequest,
    };
    use brig_proto::worker;
    use jiff::Timestamp;

    use super::*;
    use crate::attachments::tests::attach;
    use crate::declarations::tests::declare;
    use crate::server::tests::{Served, new_worker, register_repository};
    use crate::waiting::tests::{say_stuck, wait};
    use crate::{Change, ChangeError, Claim, Clock, Config, Door, Edited, EditedTask};

    const MOMENT: Duration = Duration::from_millis(1);

    pub async fn served(clock: Clock) -> Served {
        served_as(clock, Config::default()).await
    }

    pub async fn served_as(clock: Clock, config: Config) -> Served {
        let served = Served::configured(clock, config).await;
        for name in ["web", "api"] {
            let name = name.parse().unwrap();
            let created = served.coordinator.create_project(&name, Door::Socket);
            created.await.unwrap();
        }
        served
    }

    pub async fn pending(coordinator: &Arc<Coordinator>, name: &str) -> i64 {
        coordinator
            .register_worker(new_worker(name), Door::Socket)
            .await
            .unwrap();
        let workers = coordinator.store.workers().await.unwrap();
        let worker = workers.into_iter().find(|worker| worker.name == name);
        worker.unwrap().id
    }

    pub async fn live(coordinator: &Arc<Coordinator>, name: &str) -> i64 {
        let id = pending(coordinator, name).await;
        coordinator
            .confirm_worker(&name.parse().unwrap(), Door::Socket)
            .await
            .unwrap();
        id
    }

    pub async fn add(
        coordinator: &Arc<Coordinator>,
        project: &str,
        priority: Priority,
        depends_on: &[i64],
    ) -> i64 {
        let task = host::NewTask {
            project: project.into(),
            kind: host::TaskKind::Report.into(),
            title: "Look".into(),
            ticket: Some("ENG-1".into()),
            priority: Some(priority.into()),
            depends_on: depends_on.into(),
            ..Default::default()
        };
        let tasks = AddTasksRequest { tasks: vec![task] }.try_into().unwrap();
        let added = coordinator.add_tasks(&tasks, Door::Socket).await;
        added.unwrap().ids[0].0
    }

    pub async fn add_in(
        coordinator: &Arc<Coordinator>,
        repository: &str,
        kind: host::TaskKind,
        priority: Priority,
    ) -> i64 {
        let task = host::NewTask {
            project: "web".into(),
            kind: kind.into(),
            repository: Some(repository.into()),
            title: "Look".into(),
            ticket: Some("ENG-1".into()),
            priority: Some(priority.into()),
            ..Default::default()
        };
        let tasks = AddTasksRequest { tasks: vec![task] }.try_into().unwrap();
        let added = coordinator.add_tasks(&tasks, Door::Socket).await;
        added.unwrap().ids[0].0
    }

    pub async fn live_in(coordinator: &Arc<Coordinator>, name: &str, repository: &str) -> i64 {
        let worker = NewWorker {
            repository: Some(repository.parse().unwrap()),
            ..new_worker(name)
        };
        let registered = coordinator.register_worker(worker, Door::Socket).await;
        let registered = registered.unwrap();
        let confirmed = coordinator.confirm_worker(&registered.name, Door::Socket);
        confirmed.await.unwrap();
        registered.worker
    }

    pub async fn next(coordinator: &Arc<Coordinator>, worker: i64) -> Option<(i64, bool)> {
        let next = coordinator.next_task(worker).await.unwrap();
        next.map(|next| (next.task.summary.id.0, next.is_newly_claimed))
    }

    pub async fn execute(coordinator: &Coordinator, sql: &'static str) {
        let pool = coordinator.store.pool();
        sqlx::query(sql).execute(pool).await.unwrap();
    }

    async fn check_ins(coordinator: &Coordinator) -> Vec<Option<i64>> {
        let workers = coordinator.workers().await.unwrap();
        workers
            .iter()
            .map(|worker| worker.last_check_in_at.map(Timestamp::as_second))
            .collect()
    }

    pub async fn start(coordinator: &Arc<Coordinator>, worker: i64) -> i64 {
        let (task, is_newly_claimed) = next(coordinator, worker).await.unwrap();
        assert!(is_newly_claimed);
        let confirmed = coordinator.confirm_start(worker, TaskId(task)).await;
        confirmed.unwrap();
        task
    }

    pub fn made(kind: Move, task: i64, attachment: i64) -> NewMove {
        let values = match kind {
            Move::Plan => MoveValues::Plan(vec![]),
            Move::Report => MoveValues::Report(ReportedWork::default()),
            Move::Implement => MoveValues::Implement(BuiltChange {
                change: "api".to_owned().try_into().unwrap(),
                base: None,
                head: "a".repeat(40).parse().unwrap(),
            }),
            Move::Checks => MoveValues::Checks(CheckedChange {
                change: "api".to_owned().try_into().unwrap(),
                commit: "a".repeat(40).parse().unwrap(),
                result: ChecksResult::Pass,
            }),
            Move::SelfReview => {
                let review = GivenReview {
                    result: ReviewResult::Pass,
                    attachment: AttachmentId(attachment),
                };
                return NewMove {
                    task: TaskId(task),
                    values: MoveValues::SelfReview(ReviewedChange {
                        change: "api".to_owned().try_into().unwrap(),
                        reviews: [(Reviewer::Code, review)].into(),
                    }),
                    attachment: None,
                };
            }
            Move::Verdict => MoveValues::Verdict(GivenVerdict {
                recommendation: Recommendation::Open,
                changes: [].into(),
            }),
            Move::Opened => {
                return NewMove {
                    task: TaskId(task),
                    values: MoveValues::Opened([].into()),
                    attachment: None,
                };
            }
        };
        NewMove {
            task: TaskId(task),
            values,
            attachment: Some(AttachmentId(attachment)),
        }
    }

    pub async fn hand_in_a_report(
        coordinator: &Arc<Coordinator>,
        worker: i64,
        task: i64,
    ) -> [i64; 2] {
        let mut attachments = [0; 2];
        let steps = [
            (Move::Plan, AttachmentLabel::Plan),
            (Move::Report, AttachmentLabel::Report),
        ];
        for ((kind, label), attachment) in steps.into_iter().zip(&mut attachments) {
            let added = attach(coordinator, worker, task, label, "- It is so").await;
            *attachment = added.unwrap();
            let accepted = coordinator.make_move(worker, made(kind, task, *attachment));
            accepted.await.unwrap();
        }
        attachments
    }

    pub async fn release(coordinator: &Arc<Coordinator>, id: i64) -> Result<(), ChangeError> {
        let reason = Some("Start over".into());
        let release = ReleaseTaskRequest { id, reason }.try_into().unwrap();
        coordinator.release_task(&release, Door::Socket).await
    }

    pub async fn cancel(coordinator: &Arc<Coordinator>, id: i64) -> Result<(), ChangeError> {
        let reason = Some("Not needed".into());
        let cancel = CancelTaskRequest { id, reason }.try_into().unwrap();
        coordinator.cancel_task(&cancel, Door::Board).await
    }

    pub fn lost_task(id: i64, end: ClaimEnd) -> LostTask {
        let (id, title) = (TaskId(id), "Look".into());
        LostTask { id, title, end }
    }

    pub fn lost<T>(result: Result<T, WorkerCallError>) -> LostTask {
        match result.err().unwrap() {
            WorkerCallError::NoLongerHeld(lost) => lost,
            error => panic!("{error:?}"),
        }
    }

    pub async fn everything_that_names_a_task(
        coordinator: &Arc<Coordinator>,
        worker: i64,
        task: i64,
        attachment: i64,
    ) -> [Result<(), WorkerCallError>; 14] {
        let id = TaskId(task);
        let read = coordinator.task_in_held_project(worker, id).await;
        let plan = AttachmentLabel::Plan;
        let added = attach(coordinator, worker, task, plan, "More").await;
        [
            coordinator.confirm_start(worker, id).await,
            read.map(|_| ()),
            added.map(|_| ()),
            coordinator
                .make_move(worker, made(Move::Plan, task, attachment))
                .await
                .map(drop),
            coordinator
                .make_move(worker, made(Move::Report, task, attachment))
                .await
                .map(drop),
            coordinator
                .make_move(worker, made(Move::Checks, task, attachment))
                .await
                .map(drop),
            coordinator
                .make_move(worker, made(Move::SelfReview, task, attachment))
                .await
                .map(drop),
            coordinator
                .make_move(worker, made(Move::Verdict, task, attachment))
                .await
                .map(drop),
            coordinator
                .make_move(worker, made(Move::Opened, task, attachment))
                .await
                .map(drop),
            coordinator
                .implement(worker, made(Move::Implement, task, attachment))
                .await
                .map(drop),
            say_stuck(coordinator, worker, task, "What for?").await,
            declare(coordinator, worker, task, "api", |_| ())
                .await
                .map(|_| ()),
            coordinator.resume(worker, id).await,
            wait(coordinator, worker, task, MOMENT).await.map(|_| ()),
        ]
    }

    async fn moves(coordinator: &Coordinator) -> Vec<(i64, String, i64, i64)> {
        sqlx::query_as(
            "SELECT claims.task_id, moves.kind, attachment_id, accepted_at_ms
             FROM moves JOIN claims ON claims.id = claim_id JOIN move_attachments ON move_id = moves.id
             ORDER BY moves.id",
        )
        .fetch_all(coordinator.store.pool())
        .await
        .unwrap()
    }

    pub async fn standing(coordinator: &Coordinator, id: i64) -> (TaskState, Option<Stage>) {
        let task = coordinator.task(TaskId(id)).await.unwrap().summary;
        (
            task.state,
            task.claim.and_then(|claim| claim.progress.stage),
        )
    }

    pub fn out_of_order<T>(
        result: Result<T, WorkerCallError>,
    ) -> (RefusalReason, Vec<worker::Move>) {
        match result.err().unwrap() {
            WorkerCallError::Refused { refusal, .. } => {
                assert_eq!(refusal.reason().kind(), brig_proto::RefusalKind::OutOfOrder);
                (refusal.reason(), refusal.accepted_next().collect())
            }
            error => panic!("{error:?}"),
        }
    }

    pub fn reason<T>(result: Result<T, WorkerCallError>) -> RefusalReason {
        match result.err().unwrap() {
            WorkerCallError::Refused { refusal, .. } => refusal.reason(),
            error => panic!("{error:?}"),
        }
    }

    #[tokio::test]
    async fn the_highest_priority_goes_first_and_then_the_oldest() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let blocking = add(coordinator, "web", Priority::Low, &[]).await;
        let normal = add(coordinator, "web", Priority::Normal, &[]).await;
        let high = add(coordinator, "api", Priority::High, &[]).await;
        let later = add(coordinator, "web", Priority::High, &[]).await;
        add(coordinator, "web", Priority::High, &[blocking]).await;
        for (name, expected) in [
            ("a", Some(high)),
            ("b", Some(later)),
            ("c", Some(normal)),
            ("d", Some(blocking)),
            ("e", None),
        ] {
            let worker = live(coordinator, name).await;
            let expected = expected.map(|id| (id, true));
            assert_eq!(next(coordinator, worker).await, expected, "{name}");
        }
    }

    #[tokio::test]
    async fn a_worker_is_handed_only_tasks_for_its_repository_or_for_none() {
        use host::TaskKind::{PullRequest, Report};
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        for name in ["brig", "site"] {
            register_repository(coordinator, name).await;
        }
        let site = add_in(coordinator, "site", PullRequest, Priority::High).await;
        let brig = add_in(coordinator, "brig", PullRequest, Priority::Normal).await;
        let nowhere = add(coordinator, "web", Priority::Normal, &[]).await;
        let later = add_in(coordinator, "brig", Report, Priority::Normal).await;
        let urgent = add_in(coordinator, "brig", Report, Priority::High).await;
        for (name, expected) in [
            ("a", Some(urgent)),
            ("b", Some(brig)),
            ("c", Some(nowhere)),
            ("d", Some(later)),
            ("e", None),
        ] {
            let worker = live_in(coordinator, name, "brig").await;
            let expected = expected.map(|id| (id, true));
            assert_eq!(next(coordinator, worker).await, expected, "{name}");
        }
        let of_none = live(coordinator, "f").await;
        assert_eq!(next(coordinator, of_none).await, None);
        let anywhere = add(coordinator, "web", Priority::Low, &[]).await;
        assert_eq!(next(coordinator, of_none).await, Some((anywhere, true)));
        let of_site = live_in(coordinator, "g", "site").await;
        assert_eq!(next(coordinator, of_site).await, Some((site, true)));
    }

    #[tokio::test]
    async fn a_task_is_newly_claimed_until_its_start_is_confirmed() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let first = add(coordinator, "web", Priority::Normal, &[]).await;
        let second = add(coordinator, "web", Priority::High, &[first]).await;
        let ada = live(coordinator, "ada").await;
        for _ in 0..2 {
            assert_eq!(next(coordinator, ada).await, Some((first, true)));
        }
        for id in [second, 99] {
            let refused = coordinator.confirm_start(ada, TaskId(id)).await;
            assert_eq!(reason(refused), RefusalReason::NotAllowed);
        }
        assert_eq!(next(coordinator, ada).await, Some((first, true)));
        for _ in 0..2 {
            let confirmed = coordinator.confirm_start(ada, TaskId(first)).await;
            confirmed.unwrap();
            assert_eq!(next(coordinator, ada).await, Some((first, false)));
        }
        let served = served.restart(async || {}).await;
        assert_eq!(next(&served.coordinator, ada).await, Some((first, false)));
    }

    #[tokio::test]
    async fn a_claimed_task_shows_who_holds_it() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let id = add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        next(coordinator, ada).await.unwrap();
        let task = coordinator.task(TaskId(id)).await.unwrap().summary;
        assert_eq!(task.state, TaskState::Claimed);
        let claim = Claim {
            id: brig_domain::ClaimId(1),
            worker: "ada".into(),
            progress: Progress {
                stage: Some(Stage::Plan),
                change: None,
                round: None,
                accepted_next: vec![Move::Plan],
                is_sent_back: false,
            },
            marks: BTreeMap::new(),
            causes: BTreeSet::new(),
            is_worker_silent: false,
            is_stuck: false,
            held_up: HeldUp::default(),
            sent_back: None,
            approved: None,
            was_approval_dropped: false,
        };
        assert_eq!(task.claim, Some(claim));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn one_ready_task_goes_to_one_of_the_workers_that_ask_at_once() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let mut asking = Vec::new();
        for name in ["a", "b", "c", "d", "e", "f"] {
            asking.push(live(coordinator, name).await);
        }
        let id = add(coordinator, "web", Priority::Normal, &[]).await;
        let asked: Vec<_> = asking
            .into_iter()
            .map(|worker| {
                let coordinator = Arc::clone(coordinator);
                tokio::spawn(async move { next(&coordinator, worker).await })
            })
            .collect();
        let mut answers = Vec::new();
        for answer in asked {
            answers.extend(answer.await.unwrap());
        }
        assert_eq!(answers, [(id, true)]);
    }

    #[tokio::test]
    async fn a_claim_keeps_what_its_worker_was_made_with() {
        let (_time, clock) = Clock::set_at(Timestamp::constant(7, 0));
        let served = served(clock).await;
        let coordinator = &served.coordinator;
        let id = add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        next(coordinator, ada).await.unwrap();
        execute(
            coordinator,
            "UPDATE workers SET brig_worker_version = 'later', kit_hash = 'later'",
        )
        .await;
        let claims: Vec<(i64, i64, String, String, i64)> = sqlx::query_as(
            "SELECT task_id, worker_id, brig_worker_version, kit_hash, claimed_at_ms FROM claims",
        )
        .fetch_all(coordinator.store.pool())
        .await
        .unwrap();
        assert_eq!(claims, [(id, ada, "0.1.0".into(), "c0ffee".into(), 7_000)]);
    }

    #[tokio::test]
    async fn a_pending_worker_is_only_told_who_it_is() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let id = TaskId(add(coordinator, "web", Priority::Normal, &[]).await);
        let ada = pending(coordinator, "ada").await;
        coordinator.hello(ada).await.unwrap();
        for refused in [
            reason(coordinator.next_task(ada).await),
            reason(coordinator.confirm_start(ada, id).await),
            reason(coordinator.check_in(ada).await),
            reason(coordinator.tasks_in_held_project(ada).await),
            reason(coordinator.task_in_held_project(ada, id).await),
            reason(coordinator.make_move(ada, made(Move::Plan, id.0, 1)).await),
            reason(attach(coordinator, ada, id.0, AttachmentLabel::Plan, "x").await),
            reason(say_stuck(coordinator, ada, id.0, "x").await),
            reason(coordinator.resume(ada, id).await),
            reason(declare(coordinator, ada, id.0, "api", |_| ()).await),
            reason(wait(coordinator, ada, id.0, MOMENT).await),
            reason(
                coordinator
                    .attachment_for_worker(ada, AttachmentId(1))
                    .await,
            ),
        ] {
            assert_eq!(refused, RefusalReason::WorkerPending);
        }
        let ready = TaskFilter {
            state: Some(TaskState::Ready),
            ..TaskFilter::default()
        };
        assert_eq!(coordinator.tasks(&ready).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn every_accepted_call_is_a_check_in_and_a_refused_one_is_not() {
        let (time, clock) = Clock::set_at(Timestamp::constant(1, 0));
        let served = served(clock).await;
        let coordinator = &served.coordinator;
        let id = TaskId(add(coordinator, "web", Priority::Normal, &[]).await);
        let ada = live(coordinator, "ada").await;
        live(coordinator, "grace").await;
        assert_eq!(check_ins(coordinator).await, [None, None]);
        let at = |second| time.set(Timestamp::constant(second, 0));

        at(2);
        coordinator.hello(ada).await.unwrap();
        assert_eq!(check_ins(coordinator).await, [Some(2), None]);
        at(3);
        reason(coordinator.tasks_in_held_project(ada).await);
        assert_eq!(check_ins(coordinator).await, [Some(2), None]);
        at(4);
        let nothing = coordinator.check_in(ada).await.unwrap();
        assert_eq!(nothing, Standing::HoldsNothing);
        assert_eq!(check_ins(coordinator).await, [Some(4), None]);
        at(5);
        next(coordinator, ada).await.unwrap();
        assert_eq!(check_ins(coordinator).await, [Some(5), None]);
        at(6);
        coordinator.confirm_start(ada, id).await.unwrap();
        assert_eq!(check_ins(coordinator).await, [Some(6), None]);
        at(7);
        coordinator.tasks_in_held_project(ada).await.unwrap();
        assert_eq!(check_ins(coordinator).await, [Some(7), None]);
        at(8);
        coordinator.task_in_held_project(ada, id).await.unwrap();
        assert_eq!(check_ins(coordinator).await, [Some(8), None]);
        at(9);
        reason(coordinator.task_in_held_project(ada, TaskId(99)).await);
        assert_eq!(check_ins(coordinator).await, [Some(8), None]);
        at(10);
        let held = coordinator.check_in(ada).await.unwrap();
        let title = "Look".into();
        assert_eq!(held, Standing::Holds { id, title });
        assert_eq!(check_ins(coordinator).await, [Some(10), None]);
        at(11);
        let plan = attach(coordinator, ada, id.0, AttachmentLabel::Plan, "x").await;
        let plan = plan.unwrap();
        assert_eq!(check_ins(coordinator).await, [Some(11), None]);
        at(12);
        reason(
            coordinator
                .make_move(ada, made(Move::Report, id.0, plan))
                .await,
        );
        assert_eq!(check_ins(coordinator).await, [Some(11), None]);
        for second in [13, 14] {
            at(second);
            let accepted = coordinator.make_move(ada, made(Move::Plan, id.0, plan));
            accepted.await.unwrap();
            assert_eq!(check_ins(coordinator).await, [Some(second), None]);
        }
        at(15);
        say_stuck(coordinator, ada, id.0, "x").await.unwrap();
        assert_eq!(check_ins(coordinator).await, [Some(15), None]);
        at(16);
        coordinator.resume(ada, id).await.unwrap();
        assert_eq!(check_ins(coordinator).await, [Some(16), None]);
        at(17);
        wait(coordinator, ada, id.0, MOMENT).await.unwrap();
        assert_eq!(check_ins(coordinator).await, [Some(17), None]);
        at(18);
        reason(declare(coordinator, ada, id.0, "api", |_| ()).await);
        assert_eq!(check_ins(coordinator).await, [Some(17), None]);
    }

    #[tokio::test]
    async fn a_report_task_is_complete_once_its_plan_and_then_its_report_are_handed_in() {
        let (time, clock) = Clock::set_at(Timestamp::constant(1, 0));
        let served = served(clock).await;
        let coordinator = &served.coordinator;
        let first = add(coordinator, "web", Priority::Normal, &[]).await;
        let second = add(coordinator, "web", Priority::Normal, &[first]).await;
        let ada = live(coordinator, "ada").await;
        assert_eq!(start(coordinator, ada).await, first);
        let plan = attach(coordinator, ada, first, AttachmentLabel::Plan, "How").await;
        let plan = plan.unwrap();
        let claimed = |stage| (TaskState::Claimed, Some(stage));
        assert_eq!(standing(coordinator, first).await, claimed(Stage::Plan));

        time.set(Timestamp::constant(2, 0));
        let accepted = coordinator.make_move(ada, made(Move::Plan, first, plan));
        accepted.await.unwrap();
        let investigate = claimed(Stage::Investigate);
        assert_eq!(standing(coordinator, first).await, investigate);
        assert_eq!(standing(coordinator, second).await.0, TaskState::Blocked);
        assert_eq!(next(coordinator, ada).await, Some((first, false)));

        let report = attach(coordinator, ada, first, AttachmentLabel::Report, "What").await;
        let report = report.unwrap();
        time.set(Timestamp::constant(3, 0));
        let accepted = coordinator.make_move(ada, made(Move::Report, first, report));
        accepted.await.unwrap();
        assert_eq!(
            standing(coordinator, first).await,
            (TaskState::Complete, None)
        );
        assert_eq!(standing(coordinator, second).await.0, TaskState::Ready);
        let nothing = coordinator.check_in(ada).await.unwrap();
        assert_eq!(nothing, Standing::HoldsNothing);
        assert_eq!(
            moves(coordinator).await,
            [
                (first, "plan".into(), plan, 2_000),
                (first, "report".into(), report, 3_000),
            ]
        );

        let next = coordinator.next_task(ada).await.unwrap().unwrap();
        assert!(next.is_newly_claimed);
        assert_eq!(next.task.summary.id.0, second);
        let handed_in = next.task.dependencies[0].report.as_ref().unwrap();
        let handed_in = &handed_in.attachment;
        assert_eq!((handed_in.id.0, handed_in.task.0), (report, first));
        assert_eq!(handed_in.worker.as_deref(), Some("ada"));
    }

    #[tokio::test]
    async fn a_move_out_of_order_changes_nothing_and_is_told_what_is_accepted() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let task = add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        next(coordinator, ada).await.unwrap();
        let plan = attach(coordinator, ada, task, AttachmentLabel::Plan, "1").await;
        let revised = attach(coordinator, ada, task, AttachmentLabel::Plan, "2").await;
        let report = attach(coordinator, ada, task, AttachmentLabel::Report, "3").await;
        let [plan, revised, report] = [plan, revised, report].map(Result::unwrap);
        let refused = coordinator
            .make_move(ada, made(Move::Plan, task, plan))
            .await;
        let not_started = (RefusalReason::StartNotConfirmed, vec![]);
        assert_eq!(out_of_order(refused), not_started);
        coordinator.confirm_start(ada, TaskId(task)).await.unwrap();

        let refused = coordinator.make_move(ada, made(Move::Report, task, report));
        let expected = (RefusalReason::MoveOutOfOrder, vec![worker::Move::Plan]);
        assert_eq!(out_of_order(refused.await), expected);
        assert_eq!(moves(coordinator).await, []);
        assert_eq!(standing(coordinator, task).await.1, Some(Stage::Plan));

        let accepted = coordinator.make_move(ada, made(Move::Plan, task, plan));
        accepted.await.unwrap();
        let refused = coordinator.make_move(ada, made(Move::Plan, task, revised));
        let expected = (RefusalReason::MoveOutOfOrder, vec![worker::Move::Report]);
        assert_eq!(out_of_order(refused.await), expected);
        assert_eq!(moves(coordinator).await.len(), 1);
        assert_eq!(
            standing(coordinator, task).await.1,
            Some(Stage::Investigate)
        );
    }

    #[tokio::test]
    async fn a_move_rests_on_an_unused_attachment_of_its_claim_with_the_right_label() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let elsewhere = add(coordinator, "api", Priority::High, &[]).await;
        let first = add(coordinator, "web", Priority::Normal, &[]).await;
        let second = add(coordinator, "web", Priority::Normal, &[first]).await;
        let ada = live(coordinator, "ada").await;
        assert_eq!(start(coordinator, ada).await, elsewhere);
        let [unreadable, _] = hand_in_a_report(coordinator, ada, elsewhere).await;
        assert_eq!(start(coordinator, ada).await, first);
        let [of_dependency, _] = hand_in_a_report(coordinator, ada, first).await;
        assert_eq!(start(coordinator, ada).await, second);
        let earlier = attach(coordinator, ada, second, AttachmentLabel::Plan, "1").await;
        let earlier = earlier.unwrap();
        release(coordinator, second).await.unwrap();
        assert_eq!(start(coordinator, ada).await, second);
        let report = attach(coordinator, ada, second, AttachmentLabel::Report, "1").await;
        let report = report.unwrap();
        let used = attach(coordinator, ada, second, AttachmentLabel::Plan, "2").await;
        let used = used.unwrap();
        sqlx::query("INSERT INTO move_attachments VALUES (?1, 1)")
            .bind(used)
            .execute(coordinator.store.pool())
            .await
            .unwrap();

        let before = moves(coordinator).await;
        for attachment in [unreadable, 99, 0, -1] {
            let refused = coordinator.make_move(ada, made(Move::Plan, second, attachment));
            assert_eq!(reason(refused.await), RefusalReason::NotAllowed);
        }
        for (attachment, expected) in [
            (of_dependency, RefusalReason::AttachmentOfAnotherClaim),
            (earlier, RefusalReason::AttachmentOfAnotherClaim),
            (report, RefusalReason::AttachmentLabel),
            (used, RefusalReason::AttachmentUsed),
        ] {
            let refused = coordinator.make_move(ada, made(Move::Plan, second, attachment));
            let expected = (expected, vec![worker::Move::Plan]);
            assert_eq!(out_of_order(refused.await), expected);
        }
        assert_eq!(moves(coordinator).await, before);
        assert_eq!(standing(coordinator, second).await.1, Some(Stage::Plan));
    }

    #[tokio::test]
    async fn the_last_accepted_move_is_accepted_again_and_no_other() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let first = add(coordinator, "web", Priority::Normal, &[]).await;
        let second = add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        let grace = live(coordinator, "grace").await;
        start(coordinator, ada).await;
        let plan = attach(coordinator, ada, first, AttachmentLabel::Plan, "1").await;
        let plan = made(Move::Plan, first, plan.unwrap());
        for _ in 0..2 {
            coordinator.make_move(ada, plan.clone()).await.unwrap();
        }
        assert_eq!(moves(coordinator).await.len(), 1);
        let report = attach(coordinator, ada, first, AttachmentLabel::Report, "1").await;
        let report = made(Move::Report, first, report.unwrap());
        for _ in 0..2 {
            coordinator.make_move(ada, report.clone()).await.unwrap();
        }
        let refused = coordinator.make_move(ada, plan.clone()).await;
        assert_eq!(reason(refused), RefusalReason::NoTaskHeld);
        let refused = coordinator.make_move(grace, report.clone()).await;
        assert_eq!(reason(refused), RefusalReason::NoTaskHeld);

        assert_eq!(start(coordinator, ada).await, second);
        coordinator.make_move(ada, report.clone()).await.unwrap();
        let refused = coordinator.make_move(ada, plan.clone()).await;
        assert_eq!(reason(refused), RefusalReason::NotAllowed);
        assert_eq!(moves(coordinator).await.len(), 2);
        assert_eq!(standing(coordinator, second).await.1, Some(Stage::Plan));
    }

    #[tokio::test]
    async fn a_released_task_starts_over_and_keeps_what_the_earlier_claim_left() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let task = add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        assert_eq!(start(coordinator, ada).await, task);
        let earlier = attach(coordinator, ada, task, AttachmentLabel::Plan, "How").await;
        let earlier = earlier.unwrap();
        let plan = made(Move::Plan, task, earlier);
        coordinator.make_move(ada, plan.clone()).await.unwrap();

        release(coordinator, task).await.unwrap();
        assert_eq!(standing(coordinator, task).await, (TaskState::Ready, None));
        assert_eq!(moves(coordinator).await.len(), 1);

        assert_eq!(next(coordinator, ada).await, Some((task, true)));
        let start_over = (TaskState::Claimed, Some(Stage::Plan));
        assert_eq!(standing(coordinator, task).await, start_over);
        let confirmed = coordinator.confirm_start(ada, TaskId(task)).await;
        confirmed.unwrap();
        let refused = coordinator.make_move(ada, plan.clone()).await;
        let expected = RefusalReason::AttachmentOfAnotherClaim;
        assert_eq!(reason(refused), expected);

        release(coordinator, task).await.unwrap();
        let grace = live(coordinator, "grace").await;
        assert_eq!(start(coordinator, grace).await, task);
        let read = coordinator.attachment_for_worker(grace, AttachmentId(earlier));
        let (attachment, text) = read.await.unwrap();
        assert_eq!((attachment.worker.as_deref(), &*text), (Some("ada"), "How"));
        hand_in_a_report(coordinator, grace, task).await;
        let complete = (TaskState::Complete, None);
        assert_eq!(standing(coordinator, task).await, complete);
        assert_eq!(moves(coordinator).await.len(), 3);
    }

    #[tokio::test]
    async fn a_cancelled_task_is_never_claimed_and_blocks_what_depends_on_it() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let claimed = add(coordinator, "web", Priority::High, &[]).await;
        let ready = add(coordinator, "web", Priority::High, &[]).await;
        let dependent = add(coordinator, "web", Priority::High, &[claimed, ready]).await;
        let other = add(coordinator, "web", Priority::Low, &[]).await;
        let ada = live(coordinator, "ada").await;
        assert_eq!(start(coordinator, ada).await, claimed);
        for id in [claimed, ready] {
            cancel(coordinator, id).await.unwrap();
            let task = coordinator.task(TaskId(id)).await.unwrap();
            assert_eq!(task.summary.state, TaskState::Cancelled);
            assert_eq!(task.summary.claim, None);
            assert_eq!(task.cancel_reason.as_deref(), Some("Not needed"));
        }
        let blocked = coordinator.task(TaskId(dependent)).await.unwrap().summary;
        assert_eq!(blocked.state, TaskState::Blocked);
        let cancelled = [TaskId(claimed), TaskId(ready)];
        assert_eq!(blocked.cancelled_dependencies, cancelled);

        assert_eq!(start(coordinator, ada).await, other);
        let grace = live(coordinator, "grace").await;
        assert_eq!(next(coordinator, grace).await, None);
        cancel(coordinator, dependent).await.unwrap();
        let state = standing(coordinator, dependent).await.0;
        assert_eq!(state, TaskState::Cancelled);
    }

    #[tokio::test]
    async fn only_a_task_that_has_not_ended_is_cancelled_and_only_a_claimed_one_released() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let complete = add(coordinator, "web", Priority::High, &[]).await;
        let cancelled = add(coordinator, "web", Priority::Normal, &[]).await;
        let ready = add(coordinator, "web", Priority::Normal, &[]).await;
        let blocked = add(coordinator, "web", Priority::Normal, &[ready]).await;
        let ada = live(coordinator, "ada").await;
        assert_eq!(start(coordinator, ada).await, complete);
        hand_in_a_report(coordinator, ada, complete).await;
        cancel(coordinator, cancelled).await.unwrap();
        let recorded = coordinator.history(&HistoryFilter::default()).await;
        let recorded = recorded.unwrap();

        for (id, expected) in [
            (complete, TaskState::Complete),
            (cancelled, TaskState::Cancelled),
        ] {
            match cancel(coordinator, id).await.unwrap_err() {
                ChangeError::TaskEnded { task, state } => {
                    assert_eq!((task, state), (TaskId(id), expected));
                }
                error => panic!("{error}"),
            }
        }
        for (id, expected) in [
            (complete, TaskState::Complete),
            (cancelled, TaskState::Cancelled),
            (ready, TaskState::Ready),
            (blocked, TaskState::Blocked),
        ] {
            match release(coordinator, id).await.unwrap_err() {
                ChangeError::TaskNotClaimed { task, state } => {
                    assert_eq!((task, state), (TaskId(id), expected));
                }
                error => panic!("{error}"),
            }
            assert_eq!(standing(coordinator, id).await.0, expected);
        }
        let after = coordinator.history(&HistoryFilter::default()).await;
        assert_eq!(after.unwrap(), recorded);
    }

    async fn edit(
        coordinator: &Arc<Coordinator>,
        edit: EditTaskRequest,
    ) -> Result<(), ChangeError> {
        let edit = edit.try_into().unwrap();
        coordinator.edit_task(&edit, Door::Board).await
    }

    fn new_title(id: i64) -> EditTaskRequest {
        EditTaskRequest {
            id,
            title: Some("Look again".into()),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn a_claimed_complete_or_cancelled_task_is_frozen() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let complete = add(coordinator, "web", Priority::High, &[]).await;
        let claimed = add(coordinator, "web", Priority::Normal, &[]).await;
        let cancelled = add(coordinator, "web", Priority::Low, &[]).await;
        let ada = live(coordinator, "ada").await;
        assert_eq!(start(coordinator, ada).await, complete);
        hand_in_a_report(coordinator, ada, complete).await;
        assert_eq!(start(coordinator, ada).await, claimed);
        cancel(coordinator, cancelled).await.unwrap();
        let recorded = coordinator.history(&HistoryFilter::default()).await;
        let recorded = recorded.unwrap();

        for (id, expected) in [
            (complete, "Task 1 is complete already, and that is final"),
            (
                claimed,
                "Task 2 is claimed, and a claimed Task cannot be edited: release it first",
            ),
            (cancelled, "Task 3 is cancelled already, and that is final"),
        ] {
            let edits_nothing = EditTaskRequest {
                id,
                ..Default::default()
            };
            for request in [new_title(id), edits_nothing] {
                let refused = edit(coordinator, request).await.unwrap_err();
                assert_eq!(refused.to_string(), expected);
            }
            let task = coordinator.task(TaskId(id)).await.unwrap();
            assert_eq!(task.summary.title, "Look");
        }
        let after = coordinator.history(&HistoryFilter::default()).await;
        assert_eq!(after.unwrap(), recorded);

        release(coordinator, claimed).await.unwrap();
        edit(coordinator, new_title(claimed)).await.unwrap();
        let next = coordinator.next_task(ada).await.unwrap().unwrap();
        assert_eq!(next.task.summary.id, TaskId(claimed));
        assert_eq!(next.task.summary.title, "Look again");
        let after = coordinator.history(&HistoryFilter::default()).await;
        let last = after.unwrap().pop().unwrap();
        assert_eq!(last.door, Door::Board);
        let edited = EditedTask {
            task_id: claimed,
            title: Some(Edited {
                before: "Look".into(),
                after: "Look again".into(),
            }),
            ..EditedTask::default()
        };
        assert_eq!(last.change, Change::TaskEdited(edited.into()));
    }

    #[tokio::test]
    async fn the_state_follows_an_edit_of_the_dependencies() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let complete = add(coordinator, "web", Priority::High, &[]).await;
        let ada = live(coordinator, "ada").await;
        assert_eq!(start(coordinator, ada).await, complete);
        hand_in_a_report(coordinator, ada, complete).await;
        let open = add(coordinator, "web", Priority::Low, &[]).await;
        let cancelled = add(coordinator, "web", Priority::Low, &[]).await;
        cancel(coordinator, cancelled).await.unwrap();
        let edited = add(coordinator, "web", Priority::High, &[open, cancelled]).await;

        for (depends_on, no_longer_depends_on, expected) in [
            (vec![], vec![cancelled], TaskState::Blocked),
            (vec![], vec![open], TaskState::Ready),
            (vec![complete], vec![], TaskState::Ready),
            (vec![cancelled], vec![], TaskState::Blocked),
            (vec![], vec![cancelled], TaskState::Ready),
            (vec![open], vec![complete], TaskState::Blocked),
        ] {
            let request = EditTaskRequest {
                id: edited,
                depends_on,
                no_longer_depends_on,
                ..Default::default()
            };
            edit(coordinator, request).await.unwrap();
            assert_eq!(standing(coordinator, edited).await.0, expected);
        }
        assert_eq!(next(coordinator, ada).await, Some((open, true)));
    }

    #[tokio::test]
    async fn cancel_and_release_are_recorded_with_their_door_the_worker_and_the_reason() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let task_id = add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        for _ in 0..2 {
            start(coordinator, ada).await;
            release(coordinator, task_id).await.unwrap();
        }
        cancel(coordinator, task_id).await.unwrap();
        let other = add(coordinator, "web", Priority::Normal, &[]).await;
        start(coordinator, ada).await;
        cancel(coordinator, other).await.unwrap();

        let released = Change::TaskReleased {
            task_id,
            worker: "ada".into(),
            reason: Some("Start over".into()),
        };
        let cancelled = |task_id, worker: Option<&str>| Change::TaskCancelled {
            task_id,
            worker: worker.map(Into::into),
            reason: Some("Not needed".into()),
        };
        for (id, expected) in [
            (
                task_id,
                vec![
                    (Door::Socket, released.clone()),
                    (Door::Socket, released),
                    (Door::Board, cancelled(task_id, None)),
                ],
            ),
            (other, vec![(Door::Board, cancelled(other, Some("ada")))]),
        ] {
            let filter = HistoryFilter {
                task: Some(TaskId(id)),
                ..HistoryFilter::default()
            };
            let changes = coordinator.history(&filter).await.unwrap();
            let changes = changes.into_iter().skip(1);
            let changes: Vec<_> = changes.map(|entry| (entry.door, entry.change)).collect();
            assert_eq!(changes, expected);
        }
    }

    #[tokio::test]
    async fn a_call_about_a_task_that_was_taken_back_is_told_so_and_is_a_check_in() {
        let (time, clock) = Clock::set_at(Timestamp::constant(1, 0));
        let served = served(clock).await;
        let coordinator = &served.coordinator;
        let ada = live(coordinator, "ada").await;
        let mut second = 1;
        for end in [ClaimEnd::Released, ClaimEnd::Cancelled] {
            let task = add(coordinator, "web", Priority::High, &[]).await;
            assert_eq!(start(coordinator, ada).await, task);
            let plan = attach(coordinator, ada, task, AttachmentLabel::Plan, "How").await;
            let plan = plan.unwrap();
            let accepted = coordinator.make_move(ada, made(Move::Plan, task, plan));
            accepted.await.unwrap();
            match end {
                ClaimEnd::Released => release(coordinator, task).await.unwrap(),
                ClaimEnd::Cancelled | ClaimEnd::Rejected => {
                    cancel(coordinator, task).await.unwrap();
                }
            }
            let before = coordinator.task(TaskId(task)).await.unwrap();

            second += 1;
            time.set(Timestamp::constant(second, 0));
            for told in everything_that_names_a_task(coordinator, ada, task, plan).await {
                assert_eq!(lost(told), lost_task(task, end));
            }
            assert_eq!(check_ins(coordinator).await, [Some(second)]);
            let standing = coordinator.check_in(ada).await.unwrap();
            assert_eq!(standing, Standing::Lost(lost_task(task, end)));
            let after = coordinator.task(TaskId(task)).await.unwrap();
            assert_eq!(after, before);

            for told in everything_that_names_a_task(coordinator, ada, 99, plan).await {
                assert_eq!(reason(told), RefusalReason::NoTaskHeld);
            }
            if end == ClaimEnd::Released {
                cancel(coordinator, task).await.unwrap();
                let standing = coordinator.check_in(ada).await.unwrap();
                assert_eq!(standing, Standing::Lost(lost_task(task, end)));
            }
        }
    }

    #[tokio::test]
    async fn a_check_in_says_nothing_of_a_lost_task_once_its_worker_has_asked_for_another() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let task = add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        for _ in 0..2 {
            assert_eq!(start(coordinator, ada).await, task);
            release(coordinator, task).await.unwrap();
            let lost = Standing::Lost(lost_task(task, ClaimEnd::Released));
            assert_eq!(coordinator.check_in(ada).await.unwrap(), lost);
        }
        cancel(coordinator, task).await.unwrap();
        for _ in 0..2 {
            assert!(coordinator.next_task(ada).await.unwrap().is_none());
            let nothing = coordinator.check_in(ada).await.unwrap();
            assert_eq!(nothing, Standing::HoldsNothing);
        }
        let confirmed = coordinator.confirm_start(ada, TaskId(task)).await;
        assert_eq!(lost(confirmed), lost_task(task, ClaimEnd::Released));
    }

    #[tokio::test]
    async fn only_the_task_of_the_latest_claim_is_no_longer_held() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let first = add(coordinator, "api", Priority::High, &[]).await;
        let ada = live(coordinator, "ada").await;
        assert_eq!(start(coordinator, ada).await, first);
        let plan = attach(coordinator, ada, first, AttachmentLabel::Plan, "How").await;
        let plan = plan.unwrap();
        let accepted = coordinator.make_move(ada, made(Move::Plan, first, plan));
        accepted.await.unwrap();
        cancel(coordinator, first).await.unwrap();

        let second = add(coordinator, "web", Priority::Normal, &[]).await;
        assert_eq!(start(coordinator, ada).await, second);
        for told in everything_that_names_a_task(coordinator, ada, first, plan).await {
            assert_eq!(reason(told), RefusalReason::NotAllowed);
        }
        hand_in_a_report(coordinator, ada, second).await;
        let nothing = coordinator.check_in(ada).await.unwrap();
        assert_eq!(nothing, Standing::HoldsNothing);
        for told in everything_that_names_a_task(coordinator, ada, first, plan).await {
            assert_eq!(reason(told), RefusalReason::NoTaskHeld);
        }
    }
}
