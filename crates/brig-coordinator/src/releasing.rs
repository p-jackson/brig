use std::time::Duration;

use brig_domain::{HistoryFilter, ShownClaim, TaskAndReason, TaskId, TaskState};
use brig_proto::host::{Priority, ReleaseTaskRequest};
use jiff::Timestamp;
use tokio::task::yield_now;

use crate::claims::tests::{
    add, cancel, hand_in_a_report, live, lost, lost_task, next, release, served, start,
};
use crate::implementing::tests::Building;
use crate::server::tests::Served;
use crate::waiting::tests::say_stuck;
use crate::workers::tests::begin_and_leave;
use crate::{
    Change, ChangeError, ClaimEnd, Clock, ClockHands, Coordinator, Door, PastClaim, Update,
};

const UNTIL_SILENT: Duration = Duration::from_mins(15);

struct Held {
    served: Served,
    time: ClockHands,
    ada: i64,
    task: i64,
}

impl Held {
    async fn by_ada() -> Self {
        let (time, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
        let served = served(clock).await;
        let task = add(&served.coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(&served.coordinator, "ada").await;
        assert_eq!(start(&served.coordinator, ada).await, task);
        Self {
            served,
            time,
            ada,
            task,
        }
    }

    async fn is_stuck(&self) {
        let said = say_stuck(&self.served.coordinator, self.ada, self.task, "Which key?");
        said.await.unwrap();
    }

    async fn claim(&self) -> ShownClaim {
        claim(&self.served.coordinator, self.task).await
    }

    async fn release(&self, claim: ShownClaim) -> Result<(), ChangeError> {
        let release = reasoned(self.task);
        self.served.coordinator.release_claim(&release, claim).await
    }

    async fn is_refused(&self, claim: ShownClaim) {
        let refused = self.release(claim).await;
        assert!(matches!(refused, Err(ChangeError::NoLongerHeldUp { .. })));
    }
}

fn reasoned(id: i64) -> TaskAndReason {
    let reason = Some("Start over".into());
    ReleaseTaskRequest { id, reason }.try_into().unwrap()
}

async fn claim(coordinator: &Coordinator, task: i64) -> ShownClaim {
    let task = coordinator.task(TaskId(task)).await.unwrap();
    let claim = task.summary.claim.unwrap();
    ShownClaim {
        id: claim.id,
        held_up: claim.held_up,
    }
}

async fn releases(coordinator: &Coordinator, task: i64) -> Vec<(Door, Change)> {
    let of_it = HistoryFilter {
        task: Some(TaskId(task)),
        ..HistoryFilter::default()
    };
    let history = coordinator.history(&of_it).await.unwrap();
    let history = history.into_iter().map(|entry| (entry.door, entry.change));
    history
        .filter(|(_, change)| matches!(change, Change::TaskReleased { .. }))
        .collect()
}

#[tokio::test]
async fn the_board_releases_the_task_of_a_stuck_or_a_silent_worker() {
    for is_silent in [false, true] {
        let held = Held::by_ada().await;
        let coordinator = &held.served.coordinator;
        if is_silent {
            held.time.pass(UNTIL_SILENT);
        } else {
            held.is_stuck().await;
        }
        let claim = held.claim().await;
        let mut updates = coordinator.updates();
        held.release(claim).await.unwrap();
        assert_eq!(updates.next().await, Some(Update::Task(TaskId(held.task))));
        let task = coordinator.task(TaskId(held.task)).await.unwrap();
        assert_eq!(task.summary.state, TaskState::Ready);
        let released = Change::TaskReleased {
            task_id: held.task,
            worker: "ada".into(),
            reason: Some("Start over".into()),
        };
        let expected = [(Door::Board, released)];
        assert_eq!(releases(coordinator, held.task).await, expected);
        let told = coordinator.resume(held.ada, TaskId(held.task)).await;
        assert_eq!(lost(told), lost_task(held.task, ClaimEnd::Released));
        let past = PastClaim {
            worker: "ada".into(),
            lost_as: Some(ClaimEnd::Released),
            has_checked_in: is_silent,
        };
        let id = TaskId(held.task);
        assert_eq!(coordinator.claim(id, claim).await.unwrap(), Some(past));
        assert_eq!(coordinator.claim(TaskId(99), claim).await.unwrap(), None);
    }
}

#[tokio::test]
async fn the_board_does_not_release_the_task_of_a_worker_that_carries_on() {
    let held = Held::by_ada().await;
    let coordinator = &held.served.coordinator;
    held.is_stuck().await;
    let stuck = held.claim().await;
    let id = TaskId(held.task);
    coordinator.resume(held.ada, id).await.unwrap();
    held.is_refused(stuck).await;

    held.time.pass(UNTIL_SILENT);
    let silent = held.claim().await;
    coordinator.check_in(held.ada).await.unwrap();
    held.is_refused(silent).await;
    held.is_refused(held.claim().await).await;
    assert_eq!(held.claim().await.id, stuck.id);
    assert_eq!(releases(coordinator, held.task).await, []);
    release(coordinator, held.task).await.unwrap();
}

#[tokio::test]
async fn a_worker_that_is_held_up_anew_is_not_released_for_what_held_it_up_before() {
    let held = Held::by_ada().await;
    let coordinator = &held.served.coordinator;
    let id = TaskId(held.task);
    held.is_stuck().await;
    let first = held.claim().await;
    let again = say_stuck(coordinator, held.ada, held.task, "Or that one?");
    again.await.unwrap();
    assert_eq!(held.claim().await, first, "it has not carried on");
    coordinator.resume(held.ada, id).await.unwrap();
    held.is_stuck().await;
    let second = held.claim().await;
    held.is_refused(first).await;

    coordinator.resume(held.ada, id).await.unwrap();
    held.time.pass(UNTIL_SILENT);
    let silent = held.claim().await;
    held.is_refused(second).await;
    coordinator.check_in(held.ada).await.unwrap();
    held.time.pass(UNTIL_SILENT);
    held.is_refused(silent).await;
    let silent_again = held.claim().await;
    held.time.sleep(UNTIL_SILENT);
    held.is_refused(silent_again).await;
    held.time.pass(UNTIL_SILENT);
    held.release(silent_again).await.unwrap();
}

#[tokio::test]
async fn a_silence_is_over_with_the_call_that_ends_it_before_the_worker_counts_as_heard() {
    let held = Held::by_ada().await;
    let coordinator = &held.served.coordinator;
    held.time.pass(UNTIL_SILENT);
    let silent = held.claim().await;
    let at = coordinator.clock.now();
    coordinator.store.check_in(held.ada, at).await.unwrap();
    assert!(held.claim().await.held_up.silent_since_ms.is_some());
    held.is_refused(silent).await;
}

#[tokio::test]
async fn the_board_releases_no_claim_but_the_one_it_showed() {
    let held = Held::by_ada().await;
    let coordinator = &held.served.coordinator;
    held.is_stuck().await;
    let first = held.claim().await;
    release(coordinator, held.task).await.unwrap();
    let refused = held.release(first).await;
    assert!(matches!(refused, Err(ChangeError::TaskNotClaimed { .. })));

    assert_eq!(next(coordinator, held.ada).await, Some((held.task, true)));
    held.is_stuck().await;
    let second = held.claim().await;
    assert_ne!(first.id, second.id);
    let refused = held.release(first).await;
    assert!(matches!(
        refused,
        Err(ChangeError::NotTheCurrentClaim { .. })
    ));
    assert_eq!(held.claim().await, second);
    held.release(second).await.unwrap();
}

#[tokio::test]
async fn a_task_that_ended_first_is_not_released_from_the_board() {
    for is_cancelled in [false, true] {
        let held = Held::by_ada().await;
        let coordinator = &held.served.coordinator;
        held.is_stuck().await;
        let claim = held.claim().await;
        if is_cancelled {
            cancel(coordinator, held.task).await.unwrap();
        } else {
            hand_in_a_report(coordinator, held.ada, held.task).await;
        }
        let refused = held.release(claim).await;
        assert!(matches!(refused, Err(ChangeError::TaskNotClaimed { .. })));
        let past = coordinator.claim(TaskId(held.task), claim).await.unwrap();
        assert_eq!(
            past.unwrap().lost_as,
            is_cancelled.then_some(ClaimEnd::Cancelled)
        );
    }
}

#[tokio::test]
async fn of_two_releases_of_one_claim_one_is_taken() {
    let held = Held::by_ada().await;
    held.is_stuck().await;
    let claim = held.claim().await;
    let (first, second) = tokio::join!(held.release(claim), held.release(claim));
    assert_ne!(first.is_ok(), second.is_ok());
    assert_eq!(releases(&held.served.coordinator, held.task).await.len(), 1);
}

#[tokio::test]
async fn a_task_that_waits_for_review_is_released_from_the_board_only_while_it_is_stuck() {
    let building = Building::waits(Clock::system()).await;
    let coordinator = building.coordinator();
    let waits = claim(coordinator, building.task).await;
    let release = reasoned(building.task);
    let refused = coordinator.release_claim(&release, waits).await;
    assert!(matches!(refused, Err(ChangeError::NoLongerHeldUp { .. })));
    let said = say_stuck(coordinator, building.worker, building.task, "Which key?");
    said.await.unwrap();
    let waits = claim(coordinator, building.task).await;
    coordinator.release_claim(&release, waits).await.unwrap();
    let told = coordinator.resume(building.worker, TaskId(building.task));
    assert_eq!(
        lost(told.await),
        lost_task(building.task, ClaimEnd::Released)
    );
}

#[tokio::test]
async fn a_release_whose_caller_stopped_waiting_is_told() {
    let held = Held::by_ada().await;
    held.is_stuck().await;
    let claim = held.claim().await;
    let mut updates = held.served.coordinator.updates();
    begin_and_leave(&mut Box::pin(async {
        let _ = held.release(claim).await;
    }))
    .await;
    while updates.next().await != Some(Update::Task(TaskId(held.task))) {
        yield_now().await;
    }
    assert_eq!(releases(&held.served.coordinator, held.task).await.len(), 1);
}
