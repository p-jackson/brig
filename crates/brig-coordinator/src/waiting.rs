use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use brig_domain::{AttachmentId, ClaimId, NewStuckReason, NewWait, TaskId};
use jiff::Timestamp;
use tokio::sync::{Notify, watch};

use crate::claims::WorkerCallError;
use crate::decisions::Approved;
use crate::to_its_end::ToItsEnd;
use crate::{Coordinator, Update};

/// What a Worker said when it could not carry on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StuckReason {
    /// Its number.
    pub id: i64,
    /// The Claim it was said under.
    pub claim: ClaimId,
    /// The name of the Worker.
    pub worker: String,
    /// When it said so.
    pub at: Timestamp,
    /// The reason, as it was written.
    pub text: String,
    /// When the Worker stopped being stuck, when it did. None also when the Claim ended first.
    pub ended_at: Option<Timestamp>,
    /// What ended its being stuck. None also when that was not kept yet at the time.
    pub ended_by: Option<StuckEnd>,
    /// Whether it was said before the start on the Task was confirmed, as `brig-worker` does when
    /// the reset before a Task fails.
    pub is_before_start: bool,
}

/// What ended a Worker's being stuck while it held its Task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(rename_all = "snake_case")]
pub enum StuckEnd {
    /// The Worker carried on: it said so, or a Move of its own was accepted.
    Worker,
    /// The Operator approved the Task. The Worker itself may have done nothing.
    Approval,
    /// The Operator sent the Task back. The Worker itself may have done nothing.
    SendBack,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Waited {
    NothingYet,
    NotWaiting,
    AttachmentAdded(AttachmentId),
    SentBack(AttachmentId),
    Approved(Approved),
}

pub struct Waits {
    held: Mutex<BTreeMap<i64, Arc<Notify>>>,
    changes: watch::Sender<()>,
}

struct HeldWait<'a> {
    waits: &'a Waits,
    worker: i64,
    is_replaced: Arc<Notify>,
}

impl Waits {
    pub fn new() -> Self {
        Self {
            held: Mutex::default(),
            changes: watch::Sender::new(()),
        }
    }

    pub fn is_held(&self, worker: i64) -> bool {
        self.lock().contains_key(&worker)
    }

    pub fn look_again(&self, _: &ToItsEnd) {
        self.changes.send_replace(());
    }

    pub fn changes(&self) -> watch::Receiver<()> {
        self.changes.subscribe()
    }

    fn hold(&self, worker: i64) -> HeldWait<'_> {
        let is_replaced = Arc::new(Notify::new());
        let older = self.lock().insert(worker, Arc::clone(&is_replaced));
        if let Some(older) = older {
            older.notify_one();
        }
        HeldWait {
            waits: self,
            worker,
            is_replaced,
        }
    }

    fn lock(&self) -> MutexGuard<'_, BTreeMap<i64, Arc<Notify>>> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for HeldWait<'_> {
    fn drop(&mut self) {
        let mut held = self.waits.lock();
        let newest = held.get(&self.worker);
        if newest.is_some_and(|newest| Arc::ptr_eq(newest, &self.is_replaced)) {
            held.remove(&self.worker);
        }
    }
}

impl Coordinator {
    pub(crate) async fn say_stuck(
        self: &Arc<Self>,
        worker: i64,
        stuck: &NewStuckReason,
    ) -> Result<(), WorkerCallError> {
        let stuck = stuck.clone();
        self.to_its_end(move |coordinator| async move {
            let at = coordinator.clock.now();
            let said = coordinator.store.say_stuck(worker, &stuck, at);
            coordinator.answer(worker, said).await?;
            coordinator.alerts.look_again();
            coordinator.tell(Update::Task(stuck.task));
            Ok(())
        })
        .await
    }

    pub(crate) async fn resume(
        self: &Arc<Self>,
        worker: i64,
        task: TaskId,
    ) -> Result<(), WorkerCallError> {
        self.to_its_end(move |coordinator| async move {
            let at = coordinator.clock.now();
            let resumed = coordinator.store.resume(worker, task, at);
            coordinator.answer(worker, resumed).await?;
            coordinator.let_waits_look_again();
            coordinator.tell(Update::Task(task));
            Ok(())
        })
        .await
    }

    pub(crate) async fn wait(&self, worker: i64, wait: NewWait) -> Result<Waited, WorkerCallError> {
        let mut changes = self.waits.changes();
        let at = self.clock.now();
        let waiting = self.store.waiting_claim(worker, wait.task, at);
        let Some(claim) = self.answer(worker, waiting).await? else {
            return Ok(Waited::NotWaiting);
        };
        let held = self.waits.hold(worker);
        let end = async {
            loop {
                if let Some(waited) = self.store.end_of_wait(claim).await? {
                    return Ok(waited);
                }
                let _ = changes.changed().await;
            }
        };
        tokio::select! {
            end = end => end,
            () = held.is_replaced.notified() => Ok(Waited::NothingYet),
            () = self.clock.sleep(wait.hold) => Ok(Waited::NothingYet),
        }
    }
}

#[cfg(test)]
pub mod tests {
    use std::time::Duration;

    use brig_domain::{AttachmentLabel, Move};
    use brig_proto::host::Priority;
    use brig_proto::worker::{RefusalReason, StuckRequest, WaitRequest};
    use tokio::task::{JoinHandle, yield_now};
    use tokio::time::timeout;

    use super::*;
    use crate::Clock;
    use crate::attachments::tests::{attach, guide};
    use crate::claims::ClaimEnd;
    use crate::claims::tests::{
        add, cancel, live, lost, lost_task, made, next, reason, release, served, start,
    };

    const MINUTE: Duration = Duration::from_secs(60);
    const PATIENCE: Duration = Duration::from_secs(20);

    pub async fn say_stuck(
        coordinator: &Arc<Coordinator>,
        worker: i64,
        task_id: i64,
        reason: &str,
    ) -> Result<(), WorkerCallError> {
        let reason = reason.into();
        let stuck = StuckRequest { task_id, reason }.try_into().unwrap();
        coordinator.say_stuck(worker, &stuck).await
    }

    pub async fn wait(
        coordinator: &Coordinator,
        worker: i64,
        task_id: i64,
        hold: Duration,
    ) -> Result<Waited, WorkerCallError> {
        let hold_ms = hold.as_millis().try_into().unwrap();
        let wait = WaitRequest { task_id, hold_ms }.try_into().unwrap();
        coordinator.wait(worker, wait).await
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "this ends a test that nothing else would end"
    )]
    pub async fn held(
        coordinator: &Arc<Coordinator>,
        worker: i64,
        task: i64,
    ) -> JoinHandle<Result<Waited, WorkerCallError>> {
        let newest = || coordinator.waits.lock().get(&worker).cloned();
        let before = newest();
        let waiting = Arc::clone(coordinator);
        let waiting = tokio::spawn(async move {
            let waited = timeout(PATIENCE, wait(&waiting, worker, task, 9 * MINUTE)).await;
            waited.expect("nothing ended the Wait")
        });
        while newest().map(|wait| Arc::as_ptr(&wait)) == before.as_ref().map(Arc::as_ptr) {
            assert!(!waiting.is_finished());
            yield_now().await;
        }
        waiting
    }

    async fn is_stuck(coordinator: &Coordinator, task: i64) -> bool {
        let task = coordinator.task(TaskId(task)).await.unwrap();
        task.summary.claim.unwrap().is_stuck
    }

    async fn said(coordinator: &Coordinator, task: i64) -> Vec<(String, i64, String)> {
        let task = coordinator.task(TaskId(task)).await.unwrap();
        let said = task.stuck_reasons.into_iter();
        said.map(|said| (said.worker, said.at.as_second(), said.text))
            .collect()
    }

    #[tokio::test]
    async fn a_task_is_stuck_until_its_worker_resumes_or_its_next_move_is_accepted() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let task = add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        next(coordinator, ada).await.unwrap();
        say_stuck(coordinator, ada, task, "- The reset failed")
            .await
            .unwrap();
        assert!(is_stuck(coordinator, task).await);
        coordinator.confirm_start(ada, TaskId(task)).await.unwrap();
        assert!(is_stuck(coordinator, task).await);
        for _ in 0..2 {
            coordinator.resume(ada, TaskId(task)).await.unwrap();
            assert!(!is_stuck(coordinator, task).await);
        }

        let plan = attach(coordinator, ada, task, AttachmentLabel::Plan, "How").await;
        let plan = made(Move::Plan, task, plan.unwrap());
        say_stuck(coordinator, ada, task, "What for?")
            .await
            .unwrap();
        let report = made(Move::Report, task, plan.attachment.unwrap().0);
        reason(coordinator.make_move(ada, report.clone()).await);
        assert!(is_stuck(coordinator, task).await);
        coordinator.make_move(ada, plan.clone()).await.unwrap();
        assert!(!is_stuck(coordinator, task).await);
        say_stuck(coordinator, ada, task, "And now?").await.unwrap();
        coordinator.make_move(ada, plan.clone()).await.unwrap();
        assert!(is_stuck(coordinator, task).await);
    }

    #[tokio::test]
    async fn a_reason_given_again_is_kept_once_while_the_task_stays_stuck() {
        let (time, clock) = Clock::set_at(Timestamp::constant(1, 0));
        let served = served(clock).await;
        let coordinator = &served.coordinator;
        let task = add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        start(coordinator, ada).await;
        for (second, text) in [(2, "A"), (3, "A"), (4, "B"), (5, "A")] {
            time.set(Timestamp::constant(second, 0));
            say_stuck(coordinator, ada, task, text).await.unwrap();
        }
        coordinator.resume(ada, TaskId(task)).await.unwrap();
        time.set(Timestamp::constant(6, 0));
        say_stuck(coordinator, ada, task, "A").await.unwrap();
        let expected = [(2, "A"), (4, "B"), (5, "A"), (6, "A")];
        let expected = expected.map(|(at, text)| ("ada".to_owned(), at, text.to_owned()));
        assert_eq!(said(coordinator, task).await, expected);
    }

    #[tokio::test]
    async fn a_reason_says_under_which_claim_it_was_given_and_when_it_ended() {
        let (time, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
        let served = served(clock).await;
        let coordinator = &served.coordinator;
        let task = add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        next(coordinator, ada).await.unwrap();
        say_stuck(coordinator, ada, task, "No reset").await.unwrap();
        time.pass(MINUTE);
        coordinator.resume(ada, TaskId(task)).await.unwrap();
        assert_eq!(start(coordinator, ada).await, task);
        say_stuck(coordinator, ada, task, "Why?").await.unwrap();
        release(coordinator, task).await.unwrap();
        start(coordinator, ada).await;
        say_stuck(coordinator, ada, task, "How?").await.unwrap();
        let task = coordinator.task(TaskId(task)).await.unwrap();
        let current = task.summary.claim.unwrap().id;
        let reasons = task.stuck_reasons.into_iter().map(|reason| {
            let is_current = reason.claim == current;
            let ended_at = reason.ended_at.map(Timestamp::as_second);
            (reason.text, is_current, ended_at, reason.is_before_start)
        });
        let expected = [
            ("No reset".to_owned(), false, Some(60), true),
            ("Why?".to_owned(), false, None, false),
            ("How?".to_owned(), true, None, false),
        ];
        assert_eq!(reasons.collect::<Vec<_>>(), expected);
    }

    #[tokio::test]
    async fn a_claim_keeps_100_reasons_and_the_task_those_of_every_claim() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let task = add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        start(coordinator, ada).await;
        for number in 1..=100 {
            let text = number.to_string();
            say_stuck(coordinator, ada, task, &text).await.unwrap();
        }
        say_stuck(coordinator, ada, task, "100").await.unwrap();
        let one_more = say_stuck(coordinator, ada, task, "101").await;
        assert_eq!(reason(one_more), RefusalReason::TooManyStuckReasons);
        assert_eq!(said(coordinator, task).await.len(), 100);

        release(coordinator, task).await.unwrap();
        let grace = live(coordinator, "grace").await;
        assert_eq!(start(coordinator, grace).await, task);
        assert!(!is_stuck(coordinator, task).await);
        say_stuck(coordinator, grace, task, "101").await.unwrap();
        let said = said(coordinator, task).await;
        assert_eq!(said.len(), 101);
        assert_eq!((&*said[99].0, &*said[100].0), ("ada", "grace"));
    }

    #[tokio::test]
    async fn a_wait_is_held_only_while_the_task_waits_and_no_longer_than_was_asked() {
        let (time, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
        let served = served(clock).await;
        let coordinator = &served.coordinator;
        let task = add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        start(coordinator, ada).await;
        let at_once = wait(coordinator, ada, task, MINUTE).await;
        assert_eq!(at_once.unwrap(), Waited::NotWaiting);

        say_stuck(coordinator, ada, task, "What for?")
            .await
            .unwrap();
        let waiting = held(coordinator, ada, task).await;
        time.pass(8 * MINUTE);
        time.pass(Duration::from_secs(59));
        say_stuck(coordinator, ada, task, "And why?").await.unwrap();
        for _ in 0..100 {
            yield_now().await;
        }
        assert!(!waiting.is_finished());
        time.pass(Duration::from_secs(1));
        assert_eq!(waiting.await.unwrap().unwrap(), Waited::NothingYet);
    }

    #[tokio::test]
    async fn a_held_wait_ends_when_the_task_is_taken_back_or_carried_on_with() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let task = add(coordinator, "web", Priority::High, &[]).await;
        let other = add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        let grace = live(coordinator, "grace").await;
        start(coordinator, ada).await;
        start(coordinator, grace).await;
        let plan = attach(coordinator, ada, task, AttachmentLabel::Plan, "How").await;
        let plan = made(Move::Plan, task, plan.unwrap());

        say_stuck(coordinator, ada, task, "What for?")
            .await
            .unwrap();
        let waiting = held(coordinator, ada, task).await;
        coordinator.resume(ada, TaskId(task)).await.unwrap();
        assert_eq!(waiting.await.unwrap().unwrap(), Waited::NotWaiting);

        say_stuck(coordinator, ada, task, "What for?")
            .await
            .unwrap();
        let waiting = held(coordinator, ada, task).await;
        coordinator.make_move(ada, plan.clone()).await.unwrap();
        assert_eq!(waiting.await.unwrap().unwrap(), Waited::NotWaiting);

        say_stuck(coordinator, ada, task, "What for?")
            .await
            .unwrap();
        say_stuck(coordinator, grace, other, "Me too")
            .await
            .unwrap();
        let of_grace = held(coordinator, grace, other).await;
        let waiting = held(coordinator, ada, task).await;
        release(coordinator, task).await.unwrap();
        let expected = lost_task(task, ClaimEnd::Released);
        assert_eq!(lost(waiting.await.unwrap()), expected);

        start(coordinator, ada).await;
        say_stuck(coordinator, ada, task, "What for?")
            .await
            .unwrap();
        let waiting = held(coordinator, ada, task).await;
        cancel(coordinator, task).await.unwrap();
        let expected = lost_task(task, ClaimEnd::Cancelled);
        assert_eq!(lost(waiting.await.unwrap()), expected);
        assert!(!of_grace.is_finished());
    }

    #[tokio::test]
    async fn a_worker_listens_while_a_wait_is_held_and_a_newer_one_ends_the_older() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let task = add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        live(coordinator, "grace").await;
        start(coordinator, ada).await;
        say_stuck(coordinator, ada, task, "What for?")
            .await
            .unwrap();
        let listening = async || {
            let workers = coordinator.workers().await.unwrap();
            let listening = workers.iter().map(|worker| worker.is_listening);
            listening.collect::<Vec<_>>()
        };
        assert_eq!(listening().await, [false, false]);
        let older = held(coordinator, ada, task).await;
        assert_eq!(listening().await, [true, false]);

        let newer = held(coordinator, ada, task).await;
        assert_eq!(older.await.unwrap().unwrap(), Waited::NothingYet);
        assert_eq!(listening().await, [true, false]);
        assert!(!newer.is_finished());

        newer.abort();
        newer.await.unwrap_err();
        assert_eq!(listening().await, [false, false]);
    }

    async fn read(coordinator: &Coordinator, worker: i64, id: i64) {
        let read = coordinator.attachment_for_worker(worker, AttachmentId(id));
        read.await.unwrap();
    }

    #[tokio::test]
    async fn guidance_ends_a_held_wait_of_its_own_task_only() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let task = add(coordinator, "web", Priority::High, &[]).await;
        let other = add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        let grace = live(coordinator, "grace").await;
        for (worker, task) in [(ada, task), (grace, other)] {
            start(coordinator, worker).await;
            say_stuck(coordinator, worker, task, "What for?")
                .await
                .unwrap();
        }
        let of_grace = held(coordinator, grace, other).await;
        let waiting = held(coordinator, ada, task).await;
        let id = guide(coordinator, task, "- For speed").await.unwrap();
        let expected = Waited::AttachmentAdded(AttachmentId(id));
        assert_eq!(waiting.await.unwrap().unwrap(), expected);
        assert!(is_stuck(coordinator, task).await);
        read(coordinator, grace, id).await;
        assert!(!of_grace.is_finished());
        let again = wait(coordinator, ada, task, MINUTE).await;
        assert_eq!(again.unwrap(), expected);
    }

    #[tokio::test]
    async fn guidance_added_between_two_waits_is_told_until_the_worker_has_read_it() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let task = add(coordinator, "web", Priority::Normal, &[]).await;
        let first = guide(coordinator, task, "- One").await.unwrap();
        let ada = live(coordinator, "ada").await;
        start(coordinator, ada).await;
        let waited = async || wait(coordinator, ada, task, MINUTE).await.unwrap();
        assert_eq!(waited().await, Waited::NotWaiting);
        say_stuck(coordinator, ada, task, "What for?")
            .await
            .unwrap();
        let second = guide(coordinator, task, "- Two").await.unwrap();
        for id in [first, second] {
            for _ in 0..2 {
                let expected = Waited::AttachmentAdded(AttachmentId(id));
                assert_eq!(waited().await, expected);
            }
            for _ in 0..2 {
                read(coordinator, ada, id).await;
            }
        }
        let waiting = held(coordinator, ada, task).await;
        for _ in 0..100 {
            yield_now().await;
        }
        assert!(!waiting.is_finished());

        release(coordinator, task).await.unwrap();
        lost(waiting.await.unwrap());
        start(coordinator, ada).await;
        say_stuck(coordinator, ada, task, "And now?").await.unwrap();
        let expected = Waited::AttachmentAdded(AttachmentId(first));
        assert_eq!(waited().await, expected);
    }
}
