use brig_domain::{NewMove, TaskId};
use brig_proto::worker::{Refusal, RefusalReason};

use crate::coordinator::Coordinator;
use crate::{StoreError, Task, TaskSummary};

/// The Task a Worker is to work on.
#[derive(Debug)]
pub struct NextTask {
    /// The Task.
    pub task: Task,
    /// Whether the Worker has yet to confirm that it started.
    pub is_newly_claimed: bool,
}

/// Why a Worker's call was not accepted.
#[derive(Debug, thiserror::Error)]
pub enum WorkerCallError {
    /// The Coordinator refused it.
    #[error("{refusal}")]
    Refused {
        /// What the Worker is told.
        refusal: Refusal,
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
            failed @ Self::Store(_) => failed,
        }
    }
}

impl From<Refusal> for WorkerCallError {
    fn from(refusal: Refusal) -> Self {
        Self::Refused {
            refusal,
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
        let answer = call.await?;
        self.listening.hear(worker, &self.clock);
        self.heard.notify_one();
        Ok(answer)
    }

    pub(crate) async fn hello(&self, worker: i64) -> Result<(), WorkerCallError> {
        let at = self.clock.now();
        self.answer(worker, self.store.hello(worker, at)).await
    }

    /// Answers a Worker that asks what to work on: the Task it holds, or else one that is newly
    /// claimed for it, or none when there is nothing it may claim.
    pub async fn next_task(&self, worker: i64) -> Result<Option<NextTask>, WorkerCallError> {
        self.listening.hear(worker, &self.clock);
        let silence = self.silence();
        self.answer(worker, self.store.next_task(worker, &silence))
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

    pub(crate) async fn check_in(
        &self,
        worker: i64,
    ) -> Result<Option<(TaskId, String)>, WorkerCallError> {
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

    pub(crate) async fn make_move(
        &self,
        worker: i64,
        made: NewMove,
    ) -> Result<(), WorkerCallError> {
        let at = self.clock.now();
        self.answer(worker, self.store.make_move(worker, made, at))
            .await
    }
}

#[cfg(test)]
pub mod tests {
    use std::sync::Arc;

    use brig_domain::{AttachmentId, AttachmentLabel, Move, Stage, TaskFilter, TaskState};
    use brig_proto::host::{self, AddTasksRequest, Priority};
    use brig_proto::worker;
    use jiff::Timestamp;

    use super::*;
    use crate::attachments::tests::attach;
    use crate::server::tests::{Served, new_worker};
    use crate::{Claim, Clock, Config, Door};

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

    async fn pending(coordinator: &Coordinator, name: &str) -> i64 {
        let mut worker = new_worker(name);
        worker.repository_name = None;
        coordinator.register_worker(worker).await.unwrap();
        let workers = coordinator.store.workers().await.unwrap();
        let worker = workers.into_iter().find(|worker| worker.name == name);
        worker.unwrap().id
    }

    pub async fn live(coordinator: &Coordinator, name: &str) -> i64 {
        let id = pending(coordinator, name).await;
        coordinator.confirm_worker(name).await.unwrap();
        id
    }

    pub async fn add(
        coordinator: &Coordinator,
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
        coordinator.add_tasks(&tasks, Door::Socket).await.unwrap()[0].0
    }

    pub async fn next(coordinator: &Coordinator, worker: i64) -> Option<(i64, bool)> {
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

    pub async fn start(coordinator: &Coordinator, worker: i64) -> i64 {
        let (task, is_newly_claimed) = next(coordinator, worker).await.unwrap();
        assert!(is_newly_claimed);
        let confirmed = coordinator.confirm_start(worker, TaskId(task)).await;
        confirmed.unwrap();
        task
    }

    fn made(kind: Move, task: i64, attachment: i64) -> NewMove {
        NewMove {
            task: TaskId(task),
            kind,
            attachment: AttachmentId(attachment),
        }
    }

    pub async fn hand_in_a_report(coordinator: &Coordinator, worker: i64, task: i64) -> [i64; 2] {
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

    async fn release_everything(coordinator: &Coordinator) {
        execute(coordinator, "UPDATE claims SET ended_at_ms = 1").await;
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

    async fn standing(coordinator: &Coordinator, id: i64) -> (TaskState, Option<Stage>) {
        let task = coordinator.task(TaskId(id)).await.unwrap().summary;
        (task.state, task.claim.map(|claim| claim.stage))
    }

    fn out_of_order(result: Result<(), WorkerCallError>) -> (RefusalReason, Vec<worker::Move>) {
        match result.err().unwrap() {
            WorkerCallError::Refused { refusal, .. } => {
                assert_eq!(refusal.reason().kind(), brig_proto::RefusalKind::OutOfOrder);
                (refusal.reason(), refusal.accepted_next().collect())
            }
            WorkerCallError::Store(error) => panic!("{error}"),
        }
    }

    pub fn reason<T>(result: Result<T, WorkerCallError>) -> RefusalReason {
        match result.err().unwrap() {
            WorkerCallError::Refused { refusal, .. } => refusal.reason(),
            WorkerCallError::Store(error) => panic!("{error}"),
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
    async fn a_pull_request_task_is_not_handed_out() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        add(coordinator, "web", Priority::Normal, &[]).await;
        execute(coordinator, "UPDATE tasks SET kind = 'pull-request'").await;
        let ada = live(coordinator, "ada").await;
        assert_eq!(next(coordinator, ada).await, None);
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
            worker: "ada".into(),
            stage: Stage::Plan,
            is_worker_silent: false,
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
        assert_eq!(coordinator.check_in(ada).await.unwrap(), None);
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
        assert_eq!(held, Some((id, "Look".into())));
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
        assert_eq!(coordinator.check_in(ada).await.unwrap(), None);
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
        assert_eq!((handed_in.id.0, handed_in.task.0), (report, first));
        assert_eq!(handed_in.worker, "ada");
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
        release_everything(coordinator).await;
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
            coordinator.make_move(ada, plan).await.unwrap();
        }
        assert_eq!(moves(coordinator).await.len(), 1);
        let report = attach(coordinator, ada, first, AttachmentLabel::Report, "1").await;
        let report = made(Move::Report, first, report.unwrap());
        for _ in 0..2 {
            coordinator.make_move(ada, report).await.unwrap();
        }
        let refused = coordinator.make_move(ada, plan).await;
        assert_eq!(reason(refused), RefusalReason::NoTaskHeld);
        let refused = coordinator.make_move(grace, report).await;
        assert_eq!(reason(refused), RefusalReason::NoTaskHeld);

        assert_eq!(start(coordinator, ada).await, second);
        coordinator.make_move(ada, report).await.unwrap();
        let refused = coordinator.make_move(ada, plan).await;
        assert_eq!(reason(refused), RefusalReason::NotAllowed);
        assert_eq!(moves(coordinator).await.len(), 2);
        assert_eq!(standing(coordinator, second).await.1, Some(Stage::Plan));
    }
}
