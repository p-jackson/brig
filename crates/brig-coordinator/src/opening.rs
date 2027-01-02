use std::sync::Arc;

use brig_domain::{Move, NewMove, Progress, Stage, TaskId, TaskState};
use brig_proto::host::{self, AddTasksRequest};
use brig_proto::worker::{self, OpenedChange, OpenedRequest, RefusalReason};

use crate::claims::WorkerCallError;
use crate::claims::tests::{add, live, live_in, next, out_of_order, reason, served, start};
use crate::declarations::tests::declare;
use crate::implementing::tests::Building;
use crate::moves::Accepted;
use crate::verdicts::tests::{IN_THE_OPEN_STAGE, OPEN, REVIEW_FIRST, says};
use crate::{Clock, Coordinator, Door, OpenedPullRequest};

pub fn opens(change: &str, number: u32, head: &str) -> OpenedChange {
    OpenedChange {
        change: change.into(),
        url: format!("https://github.com/ada/brig/pull/{number}"),
        branch: format!("eng-1/{change}"),
        head: head.into(),
    }
}

fn opened(task_id: i64, changes: &[OpenedChange]) -> NewMove {
    let changes = changes.to_vec();
    let request = OpenedRequest { task_id, changes };
    request.try_into().unwrap()
}

fn shown(change: &str, number: u32, head: &str) -> OpenedPullRequest {
    let sent = opens(change, number, head);
    OpenedPullRequest {
        worker: "ada".into(),
        change: sent.change,
        url: sent.url,
        branch: sent.branch,
        head: sent.head,
    }
}

pub async fn add_on_top_of(coordinator: &Arc<Coordinator>, dependency: i64) -> i64 {
    let task = host::NewTask {
        project: "web".into(),
        kind: host::TaskKind::PullRequest.into(),
        repository: Some("brig".into()),
        title: "Then".into(),
        ticket: Some("ENG-2".into()),
        depends_on: vec![dependency],
        ..Default::default()
    };
    let tasks = AddTasksRequest { tasks: vec![task] }.try_into().unwrap();
    let added = coordinator.add_tasks(&tasks, Door::Socket).await;
    added.unwrap().ids[0].0
}

async fn pull_requests(coordinator: &Coordinator, task: i64) -> Vec<OpenedPullRequest> {
    let task = coordinator.task(TaskId(task)).await.unwrap();
    task.summary.pull_requests
}

impl Building {
    pub async fn opens(&self, changes: &[OpenedChange]) -> Result<Accepted, WorkerCallError> {
        let made = opened(self.task, changes);
        self.coordinator().make_move(self.worker, made).await
    }

    pub async fn is_to_open(changes: &[&str]) -> (Self, Vec<String>) {
        let building = Self::of(changes).await;
        let heads = building.gets_all_through(changes, OPEN).await;
        (building, heads)
    }

    async fn gets_all_through(
        &self,
        changes: &[&str],
        recommendation: worker::Recommendation,
    ) -> Vec<String> {
        let mut heads = Vec::new();
        for change in changes {
            heads.push(self.gets_through(change, &[(change, "a\n")]).await);
        }
        let verdict = changes.iter().zip(&heads);
        let verdict = verdict.map(|(change, head)| says(change, Some(head)));
        let given = self.recommends(recommendation, verdict.collect()).await;
        given.unwrap();
        heads
    }
}

#[tokio::test]
async fn opened_completes_the_task_and_hands_its_pull_requests_to_the_next() {
    let (building, heads) = Building::is_to_open(&["schema", "api"]).await;
    let (coordinator, ada, task) = (building.coordinator(), building.worker, building.task);
    let then = add_on_top_of(coordinator, task).await;
    let state = async |id| coordinator.task(TaskId(id)).await.unwrap().summary.state;
    assert_eq!(state(then).await, TaskState::Blocked);
    assert_eq!(building.refs().len(), 2);
    let [schema, api] = [&heads[0], &heads[1]];
    let changes = [opens("api", 8, api), opens("schema", 7, schema)];
    let moves = building.count_of_moves().await;
    let accepted = building.opens(&changes).await.unwrap();
    assert_eq!(accepted, Accepted::default());
    assert_eq!(building.count_of_moves().await, moves + 1);
    assert_eq!(state(task).await, TaskState::Complete);
    assert_eq!(state(then).await, TaskState::Ready);
    assert_eq!(building.refs(), Vec::<String>::new());
    let expected = [shown("schema", 7, schema), shown("api", 8, api)];
    assert_eq!(pull_requests(coordinator, task).await, expected);
    assert_eq!(pull_requests(coordinator, then).await, []);

    let grace = live_in(&building.served.coordinator, "grace", "brig").await;
    let claimed = coordinator.next_task(grace).await.unwrap().unwrap();
    assert!(claimed.is_newly_claimed);
    let [dependency] = &claimed.task.dependencies[..] else {
        panic!("{:?}", claimed.task.dependencies);
    };
    assert_eq!(dependency.task.id, TaskId(task));
    assert_eq!(dependency.task.pull_requests, expected);
    let listed = coordinator.tasks_in_held_project(grace).await.unwrap();
    let listed: Vec<_> = listed.iter().map(|task| &task.pull_requests[..]).collect();
    assert_eq!(listed, [&expected[..], &[]]);
    let (read, _) = coordinator
        .task_in_held_project(grace, TaskId(task))
        .await
        .unwrap();
    assert_eq!(read.summary.pull_requests, expected);
    assert_eq!(next(coordinator, ada).await, None);

    let reversed = [changes[1].clone(), changes[0].clone()];
    let repeated = building.opens(&reversed).await.unwrap();
    assert_eq!(repeated, Accepted::default());
    let other = [changes[1].clone(), opens("api", 9, api)];
    let refused = building.opens(&other).await;
    assert_eq!(reason(refused), RefusalReason::NoTaskHeld);
    assert_eq!(building.count_of_moves().await, moves + 1);

    let served = building.served.restart(async || {}).await;
    let after = pull_requests(&served.coordinator, task).await;
    assert_eq!(after, expected);
}

#[tokio::test]
async fn opened_is_refused_unless_it_is_what_the_verdict_allowed() {
    let (building, heads) = Building::is_to_open(&["schema", "api"]).await;
    let coordinator = building.coordinator();
    let schema = opens("schema", 7, &heads[0]);
    let api = opens("api", 8, &heads[1]);
    let mut of_another_owner = api.clone();
    of_another_owner.url = api.url.replace("ada", "grace");
    let mut of_another_repository = api.clone();
    of_another_repository.url = api.url.replace("brig", "brig2");
    let moves = building.count_of_moves().await;
    for (changes, reason) in [
        (vec![schema.clone()], RefusalReason::ChangeNotOpened),
        (
            vec![schema.clone(), api.clone(), opens("web", 9, &heads[1])],
            RefusalReason::NoSuchChange,
        ),
        (
            vec![schema.clone(), opens("api", 8, &heads[0])],
            RefusalReason::HeadNotJudged,
        ),
        (
            vec![schema.clone(), of_another_owner],
            RefusalReason::PullRequestElsewhere,
        ),
        (
            vec![schema.clone(), of_another_repository],
            RefusalReason::PullRequestElsewhere,
        ),
    ] {
        let refused = building.opens(&changes).await;
        let expected = (reason, IN_THE_OPEN_STAGE.to_vec());
        assert_eq!(out_of_order(refused), expected);
    }
    assert_eq!(building.count_of_moves().await, moves);
    assert_eq!(building.refs().len(), 2);
    let task = coordinator.task(TaskId(building.task)).await.unwrap();
    let progress = task.summary.claim.unwrap().progress;
    let expected = Progress {
        stage: Some(Stage::Open),
        change: None,
        round: None,
        accepted_next: vec![Move::Opened, Move::Implement, Move::Plan],
        is_sent_back: false,
    };
    assert_eq!(progress, expected);

    let mut in_other_case = api;
    in_other_case.url = in_other_case.url.replace("ada/brig", "Ada/Brig");
    building.opens(&[schema, in_other_case]).await.unwrap();
}

#[tokio::test]
async fn opened_is_out_of_order_outside_the_open_stage() {
    let building = Building::of(&["schema"]).await;
    let before = building.opens(&[opens("schema", 7, &building.start)]).await;
    let (reason, _) = out_of_order(before);
    assert_eq!(reason, RefusalReason::MoveOutOfOrder);
    let raise = |request: &mut worker::DeclareRequest| {
        request.touches_interface = false;
        request.risk_level = Some(worker::RiskLevel::High.into());
    };
    let (coordinator, worker) = (building.coordinator(), building.worker);
    let raised = declare(coordinator, worker, building.task, "schema", raise);
    raised.await.unwrap();
    let heads = building.gets_all_through(&["schema"], REVIEW_FIRST).await;
    let waiting = building.opens(&[opens("schema", 7, &heads[0])]).await;
    let expected = (RefusalReason::MoveOutOfOrder, vec![]);
    assert_eq!(out_of_order(waiting), expected);

    let served = served(Clock::system()).await;
    let coordinator = &served.coordinator;
    let report = add(coordinator, "web", host::Priority::Normal, &[]).await;
    let ada = live(coordinator, "ada").await;
    start(coordinator, ada).await;
    let sent = opened(report, &[opens("schema", 7, &heads[0])]);
    let refused = coordinator.make_move(ada, sent).await;
    let expected = (RefusalReason::MoveOutOfOrder, vec![worker::Move::Plan]);
    assert_eq!(out_of_order(refused), expected);
}

#[tokio::test]
async fn a_task_that_updates_the_pull_request_of_another_reports_the_same_one() {
    let (mut building, heads) = Building::is_to_open(&["schema"]).await;
    let first = building.task;
    let then = add_on_top_of(building.coordinator(), first).await;
    let opened = building.opens(&[opens("schema", 7, &heads[0])]).await;
    opened.unwrap();
    assert_eq!(start(building.coordinator(), building.worker).await, then);
    building.task = then;
    building.plans(&["schema"]).await;
    let updated = building.gets_all_through(&["schema"], OPEN).await;
    assert_ne!(updated, heads);
    let same = [opens("schema", 7, &updated[0])];
    building.opens(&same).await.unwrap();
    let coordinator = building.coordinator();
    for (task, head) in [(first, &heads[0]), (then, &updated[0])] {
        let expected = [shown("schema", 7, head)];
        assert_eq!(pull_requests(coordinator, task).await, expected);
    }
}
