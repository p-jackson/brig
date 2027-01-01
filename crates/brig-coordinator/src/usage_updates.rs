use std::collections::HashMap;
use std::future::pending;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use brig_domain::TaskId;
use brig_proto::host::GetTaskUsageResponse;
use jiff::Timestamp;
use tokio::sync::watch;

use crate::workers::to_its_end;
use crate::{Coordinator, ReadError, Unknown};

const SHORTEST_REST: Duration = Duration::from_secs(1);
const RESTS_FOR_TIMES_THE_READING: u32 = 10;

#[derive(Clone, Default)]
pub struct FollowedUsage(Arc<Mutex<HashMap<TaskId, Arc<Followed>>>>);

struct Followed {
    changes: watch::Sender<u64>,
    last: Mutex<Option<Reading>>,
    one_at_a_time: tokio::sync::Mutex<()>,
}

#[derive(Clone)]
struct Reading {
    of: u64,
    usage: Option<Arc<GetTaskUsageResponse>>,
    done_at: Timestamp,
    rest: Duration,
}

impl FollowedUsage {
    fn followed(&self) -> MutexGuard<'_, HashMap<TaskId, Arc<Followed>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn follow(&self, task: TaskId) -> Arc<Followed> {
        let mut followed = self.followed();
        followed.retain(|&other, it| other == task || Arc::strong_count(it) > 1);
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
}

impl Followed {
    fn last(&self) -> MutexGuard<'_, Option<Reading>> {
        self.last.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn read(
        self: &Arc<Self>,
        coordinator: &Arc<Coordinator>,
        task: TaskId,
        wanted: u64,
    ) -> Result<Reading, ReadError> {
        let (it, coordinator) = (Arc::clone(self), Arc::clone(coordinator));
        to_its_end(async move {
            let _turn = it.one_at_a_time.lock().await;
            let last = it.last().clone();
            if let Some(last) = last.filter(|last| last.of >= wanted) {
                return Ok(last);
            }
            let of = *it.changes.borrow();
            let began = coordinator.clock.moment().awake;
            let usage = match coordinator.task_usage(task).await {
                Ok(usage) => Some(Arc::new(usage.into())),
                Err(ReadError::Unknown(Unknown::Task(_))) => None,
                Err(error) => return Err(error),
            };
            let took = coordinator.clock.moment().awake.saturating_sub(began);
            let reading = Reading {
                of,
                usage,
                done_at: coordinator.clock.now(),
                rest: SHORTEST_REST.max(took * RESTS_FOR_TIMES_THE_READING),
            };
            *it.last() = Some(reading.clone());
            Ok(reading)
        })
        .await
    }
}

/// The Usage of one Task, as [`Coordinator::task_usage`] gives it and `GetTaskUsage` sends it, for a
/// reader that shows it for as long as it changes. Everyone who follows the same Task shares what was
/// read, and nothing is read while nobody asks.
pub struct TaskUsageUpdates {
    coordinator: Arc<Coordinator>,
    task: TaskId,
    followed: Arc<Followed>,
    changes: watch::Receiver<u64>,
    seen: u64,
}

impl TaskUsageUpdates {
    /// How it stands now. None when there is no such Task. A caller that stops waiting loses nothing:
    /// it is read all the same, and [`next`](Self::next) gives it.
    pub async fn now(&mut self) -> Result<Option<Arc<GetTaskUsageResponse>>, ReadError> {
        let wanted = *self.changes.borrow();
        self.read(wanted).await
    }

    /// How it stood when it was last read for anyone, without reading it.
    #[must_use]
    pub fn last_read(&self) -> Option<Arc<GetTaskUsageResponse>> {
        self.followed.last().as_ref()?.usage.clone()
    }

    /// Waits until it may have changed since this last gave it, and gives it as it stands then. What
    /// changes meanwhile is joined: a Task is read at most once a second, and the Coordinator rests
    /// from it for ten times as long as it took.
    pub async fn next(&mut self) -> Result<Option<Arc<GetTaskUsageResponse>>, ReadError> {
        let seen = self.seen;
        if self.changes.wait_for(|&now| now > seen).await.is_err() {
            pending::<()>().await;
        }
        let last = self.followed.last().clone();
        if let Some(last) = last.filter(|last| last.of <= seen) {
            let clock = &self.coordinator.clock;
            clock.sleep_since(last.done_at, last.rest).await;
        }
        self.read(seen + 1).await
    }

    async fn read(&mut self, wanted: u64) -> Result<Option<Arc<GetTaskUsageResponse>>, ReadError> {
        let followed = Arc::clone(&self.followed);
        let reading = followed.read(&self.coordinator, self.task, wanted).await?;
        self.seen = reading.of;
        Ok(reading.usage)
    }
}

impl Coordinator {
    /// Follows the Usage of a Task: the requests that come in for it, and what it was spent on.
    #[must_use]
    pub fn follow_task_usage(self: &Arc<Self>, task: TaskId) -> TaskUsageUpdates {
        let followed = self.feed.usage.follow(task);
        TaskUsageUpdates {
            coordinator: Arc::clone(self),
            task,
            changes: followed.changes.subscribe(),
            followed,
            seen: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::future::poll_fn;
    use std::pin::pin;
    use std::task::Poll;

    use brig_domain::{AttachmentLabel, Move, Usage, UsagePlace, UsageRow};
    use brig_proto::host::{self, Priority};

    use super::*;
    use crate::attachments::tests::attach;
    use crate::claims::tests::{add, hand_in_a_report, live, made, served, start};
    use crate::server::tests::Served;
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

    fn requests(usage: Option<&Arc<GetTaskUsageResponse>>) -> u64 {
        usage.unwrap().total.as_ref().unwrap().requests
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
        assert_eq!(first.last_read(), None);
        let read = first.now().await.unwrap().unwrap();
        assert_eq!(requests(Some(&read)), 0);
        let shared = second.now().await.unwrap().unwrap();
        assert!(Arc::ptr_eq(&read, &shared));
        assert!(is_waiting(first.next()).await);

        for id in ["a", "b", "c"] {
            used.asks(id, NOW).await;
        }
        used.time.pass(Duration::from_millis(999));
        assert!(is_waiting(first.next()).await);
        assert!(Arc::ptr_eq(&read, &second.last_read().unwrap()));
        used.time.pass(Duration::from_millis(1));
        let read = first.next().await.unwrap().unwrap();
        assert_eq!(requests(Some(&read)), 3);
        used.asks("d", NOW).await;
        let shared = second.next().await.unwrap().unwrap();
        assert!(Arc::ptr_eq(&read, &shared), "it is not read once for each");
        assert!(is_waiting(second.next()).await);

        let opened_now = used.follow(used.task).now().await.unwrap();
        assert_eq!(requests(opened_now.as_ref()), 4);
        let shared = first.next().await.unwrap();
        assert_eq!(requests(shared.as_ref()), 4);
        used.time.pass(SECOND);
        assert!(is_waiting(first.next()).await);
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
        let before = updates.now().await.unwrap().unwrap();
        assert_eq!(places(&before), [UsagePlace::NoMoveFollowed.into()]);
        let label = AttachmentLabel::Plan;
        let plan = attach(coordinator, used.ada, used.task.0, label, "- Look").await;
        let plan = made(Move::Plan, used.task.0, plan.unwrap());
        coordinator.make_move(used.ada, plan).await.unwrap();
        used.time.pass(SECOND);
        let after = updates.next().await.unwrap().unwrap();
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
        while updates.last_read().is_none() {
            Clock::system().sleep(Duration::from_millis(1)).await;
        }
        let read = updates.last_read().unwrap();
        let next = updates.next().await.unwrap().unwrap();
        assert!(Arc::ptr_eq(&read, &next));
    }

    #[tokio::test]
    async fn a_task_that_is_not_there_is_waited_for() {
        let used = Used::begin().await;
        let later = TaskId(used.task.0 + 1);
        let mut updates = used.follow(later);
        assert_eq!(updates.now().await.unwrap(), None);
        assert!(is_waiting(updates.next()).await);
        let coordinator = &used.served.coordinator;
        add(coordinator, "web", Priority::Normal, &[]).await;
        used.time.pass(SECOND);
        let read = updates.next().await.unwrap().unwrap();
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
    }
}
