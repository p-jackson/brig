use std::collections::HashMap;
use std::error::Error;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use brig_domain::TaskId;
use brig_proto::host::GetTaskUsageResponse;
use tokio::sync::{RwLock, watch};

use crate::clock::Moment;
use crate::{Coordinator, ReadError, Unknown};

const SHORTEST_REST: Duration = Duration::from_secs(1);
const RESTS_FOR_TIMES_THE_READING: u32 = 10;
const LONGEST_REST_AFTER_A_FAILURE: Duration = Duration::from_mins(1);

#[derive(Clone, Default)]
pub struct FollowedUsage {
    tasks: Arc<Mutex<HashMap<TaskId, Arc<Followed>>>>,
    hold: Arc<RwLock<()>>,
}

struct Followed {
    changes: watch::Sender<u64>,
    last: Mutex<Option<Reading>>,
    one_at_a_time: tokio::sync::Mutex<()>,
}

/// What the last reading of a Task's Usage gave.
#[derive(Debug, Clone, PartialEq)]
pub enum LastTaskUsage {
    /// There is no such Task.
    NoSuchTask,
    /// How it stood.
    Read(Arc<GetTaskUsageResponse>),
    /// It could not be read. This is how it stood when it last could, if it ever could.
    Failed(Option<Arc<GetTaskUsageResponse>>),
}

#[derive(Clone)]
struct Reading {
    number: u64,
    of: u64,
    usage: LastTaskUsage,
    failures: u32,
    done: Moment,
    rest: Duration,
}

impl Reading {
    fn rests_at(&self, now: Moment) -> bool {
        now.passed().saturating_sub(self.done.passed()) < self.rest
    }
}

fn rest_after(took: Duration, failures: u32) -> Duration {
    if failures == 0 {
        return SHORTEST_REST.max(took * RESTS_FOR_TIMES_THE_READING);
    }
    let doubled = 2_u32.saturating_pow(failures - 1);
    let rest = SHORTEST_REST.saturating_mul(doubled);
    rest.min(LONGEST_REST_AFTER_A_FAILURE)
}

impl FollowedUsage {
    fn followed(&self) -> MutexGuard<'_, HashMap<TaskId, Arc<Followed>>> {
        self.tasks.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn follow(&self, task: TaskId, now: Moment) -> Arc<Followed> {
        let mut followed = self.followed();
        followed.retain(|&other, it| {
            let rests = || it.last().as_ref().is_some_and(|last| last.rests_at(now));
            other == task || Arc::strong_count(it) > 1 || rests()
        });
        let it = followed.entry(task).or_insert_with(|| {
            Arc::new(Followed {
                changes: watch::Sender::new(1),
                last: Mutex::default(),
                one_at_a_time: tokio::sync::Mutex::default(),
            })
        });
        Arc::clone(it)
    }

    pub fn is_empty(&self) -> bool {
        self.followed().is_empty()
    }

    pub fn may_have_changed(&self, task: TaskId) {
        if let Some(it) = self.followed().get(&task) {
            it.changes.send_modify(|changes| *changes += 1);
        }
    }

    pub fn all_may_have_changed(&self) {
        for it in self.followed().values() {
            it.changes.send_modify(|changes| *changes += 1);
        }
    }
}

impl Followed {
    fn last(&self) -> MutexGuard<'_, Option<Reading>> {
        self.last.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn read_after(
        self: &Arc<Self>,
        coordinator: &Arc<Coordinator>,
        task: TaskId,
        number: u64,
    ) -> Reading {
        let it = Arc::clone(self);
        coordinator
            .to_its_end(move |coordinator| async move {
                let _turn = it.one_at_a_time.lock().await;
                let last = it.last().clone();
                if let Some(last) = last.as_ref().filter(|last| last.number > number) {
                    return last.clone();
                }
                let _may_read = coordinator.feed.usage.hold.read().await;
                let of = *it.changes.borrow();
                let began = coordinator.clock.moment().awake;
                let read = coordinator.task_usage(task).await;
                let done = coordinator.clock.moment();
                let (usage, failures) = match read {
                    Ok(usage) => (LastTaskUsage::Read(Arc::new(usage.into())), 0),
                    Err(ReadError::Unknown(Unknown::Task(_))) => (LastTaskUsage::NoSuchTask, 0),
                    Err(error) => {
                        let error: &dyn Error = &error;
                        let failures = last.as_ref().map_or(0, |last| last.failures) + 1;
                        tracing::error!(error, %task, failures, "could not read a Task's Usage");
                        let before = last.as_ref().and_then(|last| last.usage.figures());
                        (LastTaskUsage::Failed(before), failures)
                    }
                };
                let reading = Reading {
                    number: last.map_or(0, |last| last.number) + 1,
                    of,
                    usage,
                    failures,
                    done,
                    rest: rest_after(done.awake.saturating_sub(began), failures),
                };
                *it.last() = Some(reading.clone());
                reading
            })
            .await
    }
}

impl LastTaskUsage {
    fn figures(&self) -> Option<Arc<GetTaskUsageResponse>> {
        match self {
            Self::NoSuchTask => None,
            Self::Read(usage) => Some(Arc::clone(usage)),
            Self::Failed(before) => before.clone(),
        }
    }
}

/// The Usage of one Task, as [`Coordinator::task_usage`] gives it and `GetTaskUsage` sends it, for a
/// reader that shows it for as long as it changes. Everyone who follows the same Task shares what was
/// read, and nothing is read while nobody asks. After each reading the Coordinator rests from that
/// Task for a second, or for ten times as long as the reading took if that is longer, and nobody who
/// asks cuts that short. After one that failed it rests for a second, then twice as long each time,
/// and a minute at most, however long the reading took.
pub struct TaskUsageUpdates {
    coordinator: Arc<Coordinator>,
    task: TaskId,
    followed: Arc<Followed>,
    changes: watch::Receiver<u64>,
    seen: u64,
}

impl TaskUsageUpdates {
    /// How it stands. What was read last is given again when nothing changed since, and also while the
    /// Coordinator rests from this Task: [`next`](Self::next) then gives what changed. A caller that
    /// stops waiting loses nothing: it is read all the same, and `next` gives it.
    pub async fn now(&mut self) -> LastTaskUsage {
        let last = self.followed.last().clone();
        let number = last.as_ref().map_or(0, |last| last.number);
        let now = self.coordinator.clock.moment();
        let changes = *self.changes.borrow();
        let is_enough =
            |last: &Reading| last.rests_at(now) || (last.failures == 0 && last.of >= changes);
        match last.filter(is_enough) {
            Some(last) => self.give(last),
            None => self.read_after(number).await,
        }
    }

    /// What was read last for anyone, without waiting for a reading.
    #[must_use]
    pub fn last(&mut self) -> Option<LastTaskUsage> {
        let last = self.followed.last().clone()?;
        Some(self.give(last))
    }

    /// Waits for a reading later than the one this last gave. There is one when something may have
    /// changed or when the last one failed, once the rest is over. What changes meanwhile is joined.
    pub async fn next(&mut self) -> LastTaskUsage {
        let last = self.followed.last().clone();
        if let Some(last) = last.filter(|last| last.number <= self.seen) {
            if last.failures == 0 {
                let has_changed = |&changes: &u64| changes > last.of;
                if self.changes.wait_for(has_changed).await.is_err() {
                    std::future::pending::<()>().await;
                }
            }
            let clock = &self.coordinator.clock;
            clock.sleep_since(last.done.now, last.rest).await;
        }
        self.read_after(self.seen).await
    }

    async fn read_after(&mut self, number: u64) -> LastTaskUsage {
        let followed = Arc::clone(&self.followed);
        let reading = followed.read_after(&self.coordinator, self.task, number);
        let reading = reading.await;
        self.give(reading)
    }

    fn give(&mut self, reading: Reading) -> LastTaskUsage {
        self.seen = reading.number;
        reading.usage
    }
}

impl Coordinator {
    /// Follows the Usage of a Task: the requests that come in for it, and what it was spent on.
    #[must_use]
    pub fn follow_task_usage(self: &Arc<Self>, task: TaskId) -> TaskUsageUpdates {
        let followed = self.feed.usage.follow(task, self.clock.moment());
        TaskUsageUpdates {
            coordinator: Arc::clone(self),
            task,
            changes: followed.changes.subscribe(),
            followed,
            seen: 0,
        }
    }

    /// Lets no reading of a Task's Usage that is followed begin until `let_go` completes, and waits
    /// for those that are under way first. It is how a test makes sure that a page has to wait for
    /// one: `brig` never calls it.
    pub async fn hold_followed_usage(&self, let_go: impl Future<Output = ()>) {
        let _held = self.feed.usage.hold.write().await;
        let_go.await;
    }
}

#[cfg(test)]
mod tests {
    use std::future::poll_fn;
    use std::pin::pin;
    use std::task::Poll;

    use brig_domain::{AttachmentLabel, Move, Usage, UsagePlace, UsageRow};
    use brig_proto::host::{self, Priority};
    use jiff::Timestamp;
    use tokio::sync::oneshot;

    use super::*;
    use crate::attachments::tests::attach;
    use crate::claims::tests::{add, hand_in_a_report, live, made, served, start};
    use crate::server::tests::Served;
    use crate::store::Store;
    use crate::{Clock, ClockHands};

    const NOW: Timestamp = Timestamp::constant(1_000_000, 0);
    const SECOND: Duration = Duration::from_secs(1);

    struct Used {
        time: ClockHands,
        served: Served,
        ada: i64,
        task: TaskId,
    }

    impl Used {
        async fn begin() -> Self {
            let (time, clock) = Clock::set_at(NOW);
            let served = served(clock).await;
            let ada = live(&served.coordinator, "ada").await;
            add(&served.coordinator, "web", Priority::Normal, &[]).await;
            let task = TaskId(start(&served.coordinator, ada).await);
            Self {
                time,
                served,
                ada,
                task,
            }
        }

        fn follow(&self, task: TaskId) -> TaskUsageUpdates {
            self.served.coordinator.follow_task_usage(task)
        }

        async fn asks(&self, id: &str, requested_at: Timestamp) {
            let row = UsageRow {
                requested_at,
                session_id: "session".into(),
                request_id: id.into(),
                model: "model".into(),
                effort: None,
                speed: "normal".into(),
                source: "repl_main_thread".into(),
                skill_name: None,
                agent_name: None,
                input_tokens: 1,
                output_tokens: 1,
                cache_read_tokens: 1,
                cache_write_tokens: 1,
                duration_ms: 0,
                estimate_usd_micros: 1,
            };
            let usage = Usage {
                rows: vec![row],
                ..Usage::default()
            };
            let coordinator = &self.served.coordinator;
            let added = coordinator.add_usage(self.ada, &usage, requested_at);
            added.await.unwrap();
        }
    }

    fn figures(last: LastTaskUsage) -> Arc<GetTaskUsageResponse> {
        match last {
            LastTaskUsage::Read(usage) => usage,
            other => panic!("it was not read: {other:?}"),
        }
    }

    fn requests(usage: &GetTaskUsageResponse) -> u64 {
        usage.total.as_ref().unwrap().requests
    }

    async fn hide_claims(store: &Store, hides: bool) {
        let rename = if hides {
            "ALTER TABLE claims RENAME TO hidden"
        } else {
            "ALTER TABLE hidden RENAME TO claims"
        };
        sqlx::query(rename).execute(store.pool()).await.unwrap();
    }

    async fn is_waiting(future: impl Future) -> bool {
        let mut future = pin!(future);
        for _ in 0..10 {
            let is_done = poll_fn(|cx| Poll::Ready(future.as_mut().poll(cx).is_ready())).await;
            if is_done {
                return false;
            }
            Clock::system().sleep(Duration::from_millis(3)).await;
        }
        true
    }

    #[tokio::test]
    async fn what_comes_in_is_joined_and_everyone_shares_one_reading_a_second() {
        let used = Used::begin().await;
        let mut first = used.follow(used.task);
        let mut second = used.follow(used.task);
        assert_eq!(first.last(), None);
        let read = figures(first.now().await);
        assert_eq!(requests(&read), 0);
        assert!(Arc::ptr_eq(&read, &figures(second.now().await)));
        assert!(is_waiting(first.next()).await);

        for id in ["a", "b", "c"] {
            used.asks(id, NOW).await;
        }
        used.time.pass(Duration::from_millis(999));
        assert!(is_waiting(first.next()).await);
        for _ in 0..3 {
            let mut opened_now = used.follow(used.task);
            assert!(Arc::ptr_eq(&read, &figures(opened_now.now().await)));
            assert!(is_waiting(opened_now.next()).await);
        }
        used.time.pass(Duration::from_millis(1));
        let read = figures(first.next().await);
        assert_eq!(requests(&read), 3);
        used.asks("d", NOW).await;
        let shared = figures(second.next().await);
        assert!(Arc::ptr_eq(&read, &shared), "it is not read once for each");
        assert!(is_waiting(second.next()).await);

        used.time.pass(SECOND);
        let read = figures(used.follow(used.task).now().await);
        assert_eq!(requests(&read), 4);
        assert!(Arc::ptr_eq(&read, &figures(first.next().await)));
        used.time.pass(SECOND);
        assert!(is_waiting(first.next()).await);
        let again = figures(used.follow(used.task).now().await);
        assert!(Arc::ptr_eq(&read, &again), "nothing changed");
    }

    #[test]
    fn the_rest_grows_with_the_reading_or_with_each_failure_up_to_a_minute() {
        for (took_ms, failures, rest_ms) in [
            (0, 0, 1_000),
            (100, 0, 1_000),
            (101, 0, 1_010),
            (9_000, 0, 90_000),
            (0, 1, 1_000),
            (0, 2, 2_000),
            (0, 6, 32_000),
            (0, 7, 60_000),
            (0, u32::MAX, 60_000),
            (30_000, 1, 1_000),
            (30_000, 2, 2_000),
            (30_000, 7, 60_000),
        ] {
            let rest = rest_after(Duration::from_millis(took_ms), failures);
            assert_eq!(rest, Duration::from_millis(rest_ms));
        }
    }

    #[tokio::test]
    async fn a_reading_that_fails_keeps_the_figures_and_is_tried_again_ever_less_often() {
        let used = Used::begin().await;
        let store = &used.served.coordinator.store;
        used.asks("a", NOW).await;
        let mut updates = used.follow(used.task);
        let read = figures(updates.now().await);
        used.asks("b", NOW).await;
        hide_claims(store, true).await;
        used.time.pass(SECOND);
        let failed = LastTaskUsage::Failed(Some(Arc::clone(&read)));
        assert_eq!(updates.next().await, failed);
        for rest in [1, 2, 4, 8, 16, 32, 60, 60] {
            used.time.pass(Duration::from_millis(rest * 1_000 - 1));
            used.asks(&format!("after {rest}"), NOW).await;
            assert!(is_waiting(updates.next()).await, "{rest}");
            let mut opened_now = used.follow(used.task);
            assert_eq!(opened_now.now().await, failed);
            assert!(is_waiting(opened_now.next()).await, "{rest}");
            used.time.pass(Duration::from_millis(1));
            assert_eq!(updates.next().await, failed);
        }
        hide_claims(store, false).await;
        used.time.pass(Duration::from_secs(60));
        assert_eq!(requests(&figures(updates.next().await)), 9);
        used.asks("c", NOW).await;
        used.time.pass(SECOND);
        assert_eq!(requests(&figures(updates.next().await)), 10);
    }

    #[tokio::test]
    async fn everyone_is_told_when_it_cannot_be_said_whose_usage_came_in() {
        let used = Used::begin().await;
        let store = &used.served.coordinator.store;
        let mut updates = used.follow(used.task);
        assert_eq!(requests(&figures(updates.now().await)), 0);
        hide_claims(store, true).await;
        used.asks("the last", NOW).await;
        hide_claims(store, false).await;
        used.time.pass(SECOND);
        assert_eq!(requests(&figures(updates.next().await)), 1);
    }

    #[tokio::test]
    async fn only_who_follows_the_task_of_a_request_is_told_and_nobody_through_the_feed() {
        let used = Used::begin().await;
        let coordinator = &used.served.coordinator;
        used.time.pass(SECOND);
        hand_in_a_report(coordinator, used.ada, used.task.0).await;
        add(coordinator, "web", Priority::Normal, &[]).await;
        used.time.pass(SECOND);
        let next = TaskId(start(coordinator, used.ada).await);
        let (ended, held) = (used.follow(used.task), used.follow(next));
        let mut updates = coordinator.updates();
        let told = || (*ended.changes.borrow(), *held.changes.borrow());
        assert_eq!(told(), (1, 1));
        used.asks("now", NOW + 3 * SECOND).await;
        assert_eq!(told(), (1, 2));
        used.asks("late", NOW + SECOND / 2).await;
        assert_eq!(told(), (2, 2));
        used.asks("between", NOW + SECOND + SECOND / 2).await;
        used.asks("before", NOW - SECOND).await;
        assert_eq!(told(), (2, 2));
        assert!(is_waiting(updates.next()).await);
    }

    #[tokio::test]
    async fn a_move_changes_what_a_request_was_spent_on() {
        let used = Used::begin().await;
        let coordinator = &used.served.coordinator;
        used.asks("a", NOW).await;
        used.time.pass(SECOND);
        let places = |usage: &GetTaskUsageResponse| {
            let lines = usage.claims[0].lines.iter();
            let used = lines.filter(|line| line.spent.as_ref().unwrap().requests > 0);
            used.map(host::UsageLine::place).collect::<Vec<_>>()
        };
        let mut updates = used.follow(used.task);
        let before = figures(updates.now().await);
        assert_eq!(places(&before), [UsagePlace::NoMoveFollowed.into()]);
        let label = AttachmentLabel::Plan;
        let plan = attach(coordinator, used.ada, used.task.0, label, "- Look").await;
        let plan = made(Move::Plan, used.task.0, plan.unwrap());
        coordinator.make_move(used.ada, plan).await.unwrap();
        used.time.pass(SECOND);
        let after = figures(updates.next().await);
        assert_eq!(places(&after), [UsagePlace::Plan.into()]);
    }

    #[tokio::test]
    async fn a_reading_nobody_waited_for_is_kept_for_the_next_to_ask() {
        let used = Used::begin().await;
        let mut updates = used.follow(used.task);
        {
            let mut left = pin!(updates.now());
            let is_ready = poll_fn(|cx| Poll::Ready(left.as_mut().poll(cx).is_ready()));
            assert!(!is_ready.await);
        }
        let mut other = used.follow(used.task);
        while other.last().is_none() {
            Clock::system().sleep(Duration::from_millis(1)).await;
        }
        let read = figures(other.last().unwrap());
        assert!(Arc::ptr_eq(&read, &figures(updates.next().await)));
    }

    #[tokio::test]
    async fn a_reading_that_is_held_begins_once_it_is_let_go() {
        let used = Used::begin().await;
        let mut updates = used.follow(used.task);
        let (let_go, is_let_go) = oneshot::channel::<()>();
        let coordinator = &used.served.coordinator;
        let held = coordinator.hold_followed_usage(async { is_let_go.await.unwrap() });
        let read = async {
            assert!(is_waiting(updates.now()).await);
            assert_eq!(updates.last(), None);
            used.asks("a", NOW).await;
            let_go.send(()).unwrap();
            figures(updates.now().await)
        };
        let ((), read) = tokio::join! { biased; held, read };
        assert_eq!(requests(&read), 1);
    }

    #[tokio::test]
    async fn a_task_that_is_not_there_is_waited_for() {
        let used = Used::begin().await;
        let later = TaskId(used.task.0 + 1);
        let mut updates = used.follow(later);
        assert_eq!(updates.now().await, LastTaskUsage::NoSuchTask);
        assert!(is_waiting(updates.next()).await);
        let coordinator = &used.served.coordinator;
        add(coordinator, "web", Priority::Normal, &[]).await;
        used.time.pass(SECOND);
        let read = figures(updates.next().await);
        assert_eq!(read.claims, []);
    }

    #[tokio::test]
    async fn what_nobody_follows_any_more_is_forgotten() {
        let used = Used::begin().await;
        let followed = &used.served.coordinator.feed.usage;
        assert!(followed.is_empty());
        let first = used.follow(TaskId(1));
        let second = used.follow(TaskId(2));
        drop(first);
        let third = used.follow(TaskId(3));
        let mut tasks: Vec<_> = followed.followed().keys().map(|task| task.0).collect();
        tasks.sort_unstable();
        assert_eq!(tasks, [2, 3]);
        drop((second, third));
        used.follow(used.task).now().await;
        drop(used.follow(TaskId(4)));
        assert!(followed.followed().contains_key(&used.task), "it rests");
        used.time.pass(SECOND);
        drop(used.follow(TaskId(4)));
        assert!(!followed.followed().contains_key(&used.task));
    }
}
