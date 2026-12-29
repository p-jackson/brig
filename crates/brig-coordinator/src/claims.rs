use brig_domain::TaskId;
use brig_proto::worker::RefusalReason;

use crate::coordinator::Coordinator;
use crate::{StoreError, Task, TaskSummary};

pub struct NextTask {
    pub task: Task,
    pub is_newly_claimed: bool,
}

#[derive(Debug)]
pub enum WorkerCallError {
    Refused(RefusalReason),
    Store(StoreError),
}

impl From<RefusalReason> for WorkerCallError {
    fn from(reason: RefusalReason) -> Self {
        Self::Refused(reason)
    }
}

impl From<StoreError> for WorkerCallError {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

impl From<sqlx::Error> for WorkerCallError {
    fn from(error: sqlx::Error) -> Self {
        Self::Store(error.into())
    }
}

impl Coordinator {
    pub(crate) async fn hello(&self, worker: i64) -> Result<(), WorkerCallError> {
        self.store.hello(worker, self.clock.now()).await
    }

    pub(crate) async fn next_task(&self, worker: i64) -> Result<Option<NextTask>, WorkerCallError> {
        self.store.next_task(worker, self.clock.now()).await
    }

    pub(crate) async fn confirm_start(
        &self,
        worker: i64,
        task: TaskId,
    ) -> Result<(), WorkerCallError> {
        let at = self.clock.now();
        self.store.confirm_start(worker, task, at).await
    }

    pub(crate) async fn check_in(
        &self,
        worker: i64,
    ) -> Result<Option<(TaskId, String)>, WorkerCallError> {
        self.store.check_in(worker, self.clock.now()).await
    }

    pub(crate) async fn tasks_in_held_project(
        &self,
        worker: i64,
    ) -> Result<Vec<TaskSummary>, WorkerCallError> {
        let at = self.clock.now();
        self.store.tasks_in_held_project(worker, at).await
    }

    pub(crate) async fn task_in_held_project(
        &self,
        worker: i64,
        id: TaskId,
    ) -> Result<(Task, bool), WorkerCallError> {
        let at = self.clock.now();
        self.store.task_in_held_project(worker, id, at).await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use brig_domain::{Stage, TaskFilter, TaskState};
    use brig_proto::host::{self, AddTasksRequest, Priority};
    use jiff::Timestamp;
    use tokio::sync::watch;

    use super::*;
    use crate::server::tests::{Served, new_worker};
    use crate::{Claim, Clock, Door};

    async fn served(clock: Clock) -> Served {
        let served = Served::new(clock).await;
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

    async fn live(coordinator: &Coordinator, name: &str) -> i64 {
        let id = pending(coordinator, name).await;
        coordinator.confirm_worker(name).await.unwrap();
        id
    }

    async fn add(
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

    async fn next(coordinator: &Coordinator, worker: i64) -> Option<(i64, bool)> {
        let next = coordinator.next_task(worker).await.unwrap();
        next.map(|next| (next.task.summary.id.0, next.is_newly_claimed))
    }

    async fn execute(coordinator: &Coordinator, sql: &'static str) {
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

    fn reason<T>(result: Result<T, WorkerCallError>) -> RefusalReason {
        match result.err().unwrap() {
            WorkerCallError::Refused(reason) => reason,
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
        let (_time, clock) = watch::channel(Timestamp::constant(7, 0));
        let served = served(Clock::set_by(clock)).await;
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
        let (time, clock) = watch::channel(Timestamp::constant(1, 0));
        let served = served(Clock::set_by(clock)).await;
        let coordinator = &served.coordinator;
        let id = TaskId(add(coordinator, "web", Priority::Normal, &[]).await);
        let ada = live(coordinator, "ada").await;
        live(coordinator, "grace").await;
        assert_eq!(check_ins(coordinator).await, [None, None]);
        let at = |second| time.send(Timestamp::constant(second, 0)).unwrap();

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
    }
}
