use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use brig_domain::TaskId;
use jiff::Timestamp;
use tokio::sync::Notify;

use crate::clock::Moment;
use crate::feed::Unstored;
use crate::{Clock, Coordinator};

const SHORTEST_SLEEP: Duration = Duration::from_secs(1);
const LONGEST_BETWEEN_LOOKS: Duration = Duration::from_secs(60);

pub struct Silence<'a> {
    pub now: Timestamp,
    awake: Duration,
    silent_after: Duration,
    listening: &'a Listening,
}

#[derive(Clone, Copy, Default)]
struct Heard {
    at: Duration,
    quiet_period: i64,
}

pub struct Holder {
    pub claim: i64,
    pub worker: i64,
    pub worker_name: String,
    pub task: TaskId,
    pub quiet_period: i64,
}

impl Silence<'_> {
    pub fn is_silent(&self, worker: i64) -> bool {
        self.time_left(worker).is_none()
    }

    pub fn is_silent_in(&self, worker: i64, quiet_period: i64) -> bool {
        self.listening.catch_up(worker, quiet_period);
        self.is_silent(worker)
    }

    fn time_left(&self, worker: i64) -> Option<Duration> {
        let quiet_since = self.listening.quiet_since(worker);
        self.silent_after
            .checked_sub(self.awake.saturating_sub(quiet_since))
            .filter(|left| !left.is_zero())
    }
}

pub struct Listening {
    clock: Clock,
    listened: Mutex<Listened>,
    woke: Notify,
}

struct Listened {
    since: Duration,
    asleep: Duration,
    heard: BTreeMap<i64, Heard>,
    unrecorded_wakes: Vec<Timestamp>,
}

impl Listening {
    pub fn start(clock: &Clock) -> Self {
        let moment = clock.moment();
        Self {
            clock: clock.clone(),
            listened: Mutex::new(Listened {
                since: moment.awake,
                asleep: moment.asleep,
                heard: BTreeMap::new(),
                unrecorded_wakes: Vec::new(),
            }),
            woke: Notify::new(),
        }
    }

    pub fn know(&self, quiet_periods: impl IntoIterator<Item = (i64, i64)>) {
        let known = quiet_periods.into_iter().map(|(worker, quiet_period)| {
            let at = Duration::ZERO;
            (worker, Heard { at, quiet_period })
        });
        self.lock().heard.extend(known);
    }

    pub fn hear(&self, worker: i64) {
        let mut listened = self.lock();
        listened.heard.entry(worker).or_default().at = self.clock.moment().awake;
    }

    pub fn catch_up(&self, worker: i64, quiet_period: i64) {
        let mut listened = self.lock();
        let heard = listened.heard.entry(worker).or_default();
        if heard.quiet_period < quiet_period {
            let at = self.clock.moment().awake;
            *heard = Heard { at, quiet_period };
        }
    }

    pub fn look(&self) -> Moment {
        let mut listened = self.lock();
        let moment = self.clock.moment();
        let asleep = moment.asleep.saturating_sub(listened.asleep);
        if asleep >= SHORTEST_SLEEP {
            tracing::info!(?asleep, "the machine woke from sleep");
            listened.since = moment.awake;
            listened.unrecorded_wakes.push(moment.now);
            self.woke.notify_one();
        }
        listened.asleep = moment.asleep;
        moment
    }

    pub async fn woke(&self) {
        self.woke.notified().await;
    }

    pub fn first_unrecorded_wake(&self) -> Option<Timestamp> {
        self.lock().unrecorded_wakes.first().copied()
    }

    pub fn forget_recorded_wake(&self, woke_at: Timestamp) {
        self.lock().unrecorded_wakes.retain(|&wake| wake != woke_at);
    }

    fn quiet_since(&self, worker: i64) -> Duration {
        let listened = self.lock();
        let heard = listened.heard.get(&worker).copied();
        heard.unwrap_or_default().at.max(listened.since)
    }

    fn lock(&self) -> MutexGuard<'_, Listened> {
        self.listened.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[cfg(test)]
    pub fn silence(&self) -> Silence<'_> {
        Silence {
            now: Timestamp::UNIX_EPOCH,
            awake: Duration::ZERO,
            silent_after: LONGEST_BETWEEN_LOOKS,
            listening: self,
        }
    }
}

impl Coordinator {
    pub(crate) async fn count_silence_afresh(&self, worker: i64) {
        self.listening.hear(worker);
        if let Ok(quiet_period) = self.store.quiet_period(worker).await {
            self.listening.catch_up(worker, quiet_period);
        }
        self.heard.notify_one();
    }

    pub(crate) fn silence(&self) -> Silence<'_> {
        let moment = self.listening.look();
        let minutes = u64::from(self.config.silent_after_minutes);
        Silence {
            now: moment.now,
            awake: moment.awake,
            silent_after: Duration::from_secs(minutes * 60),
            listening: &self.listening,
        }
    }

    pub(crate) async fn watch_for_silence(&self) -> ! {
        let mut silent = BTreeSet::new();
        loop {
            let silence = self.silence();
            let mut until_next_look = LONGEST_BETWEEN_LOOKS;
            match self.store.holders_to_hear_from().await {
                Ok(holders) => {
                    let mut silent_now = BTreeSet::new();
                    for holder in holders {
                        let Holder {
                            claim,
                            worker,
                            worker_name,
                            task,
                            quiet_period,
                        } = holder;
                        self.listening.catch_up(worker, quiet_period);
                        if let Some(left) = silence.time_left(worker) {
                            until_next_look = until_next_look.min(left);
                            if silent.contains(&claim) {
                                tracing::info!(worker = worker_name, %task, "a Worker no longer counts as silent");
                            }
                        } else {
                            silent_now.insert(claim);
                            if !silent.contains(&claim) {
                                tracing::warn!(worker = worker_name, %task, "a Worker has gone silent");
                            }
                        }
                    }
                    if silent != silent_now {
                        silent = silent_now;
                        self.feed.tell_unstored(Unstored::Silence);
                        self.alerts.look_again();
                    }
                }
                Err(error) => {
                    let error: &dyn Error = &error;
                    tracing::warn!(error, "could not look for silent Workers");
                }
            }
            tokio::select! {
                () = self.clock.sleep_since(silence.now, until_next_look) => {}
                () = self.heard.notified() => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use brig_domain::TaskFilter;
    use brig_proto::host::Priority;
    use tokio::task::JoinHandle;

    use super::*;
    use crate::Update;
    use crate::claims::WorkerCallError;
    use crate::claims::tests::{
        add, execute, hand_in_a_report, live, next, release, served_as, start,
    };
    use crate::server::tests::Served;
    use crate::{ClockHands, Config, Updates};

    const MINUTE: Duration = Duration::from_secs(60);

    #[test]
    fn a_sleep_is_noticed_once_and_time_awake_or_a_corrected_clock_is_not_one() {
        let (time, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
        let listening = Listening::start(&clock);
        let wake = || {
            listening.look();
            listening.first_unrecorded_wake()
        };
        time.pass(20 * MINUTE);
        assert_eq!(wake(), None);
        time.correct(Timestamp::constant(1_000_000, 0));
        assert_eq!(wake(), None);
        time.correct(Timestamp::UNIX_EPOCH);
        assert_eq!(wake(), None);
        time.pass(MINUTE);
        time.sleep(MINUTE);
        time.pass(MINUTE);
        let woke_at = Timestamp::constant(180, 0);
        for _ in 0..2 {
            assert_eq!(wake(), Some(woke_at));
        }
        listening.forget_recorded_wake(woke_at);
        assert_eq!(wake(), None);
    }

    #[tokio::test]
    async fn the_operating_systems_clock_has_not_slept() {
        let clock = Clock::system();
        let listening = Listening::start(&clock);
        clock.sleep(Duration::from_millis(20)).await;
        listening.look();
        assert_eq!(listening.first_unrecorded_wake(), None);
        assert!(clock.moment().awake >= Duration::from_millis(20));
    }

    struct Watched {
        served: Served,
        time: ClockHands,
        updates: Updates,
        watching: JoinHandle<()>,
    }

    impl Watched {
        async fn new(silent_after_minutes: u32) -> Self {
            let (time, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
            let config = Config {
                silent_after_minutes,
                ..Config::default()
            };
            let served = served_as(clock, config).await;
            let coordinator = Arc::clone(&served.coordinator);
            let updates = coordinator.updates();
            let watching = tokio::spawn(async move { coordinator.watch_for_silence().await });
            Self {
                served,
                time,
                updates,
                watching,
            }
        }

        async fn silent(&self) -> Vec<bool> {
            let coordinator = &self.served.coordinator;
            let tasks = coordinator.tasks(&TaskFilter::default()).await.unwrap();
            let claims = tasks.into_iter().filter_map(|task| task.claim);
            claims.map(|claim| claim.is_worker_silent).collect()
        }

        async fn told(&mut self) {
            let told = async {
                while !matches!(self.updates.next().await, None | Some(Update::Silence)) {}
            };
            tokio::select! {
                () = told => {}
                _ = &mut self.watching => panic!("the watch ended"),
            }
        }
    }

    #[tokio::test]
    async fn becoming_silent_and_being_heard_again_are_told_when_they_happen() {
        let mut watched = Watched::new(15).await;
        let coordinator = Arc::clone(&watched.served.coordinator);
        add(&coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(&coordinator, "ada").await;
        next(&coordinator, ada).await.unwrap();
        for _ in 0..2 {
            watched.time.pass(14 * MINUTE);
            watched.time.pass(Duration::from_secs(59));
            assert_eq!(watched.silent().await, [false]);
            watched.time.pass(Duration::from_secs(1));
            watched.told().await;
            assert_eq!(watched.silent().await, [true]);
            coordinator.check_in(ada).await.unwrap();
            watched.told().await;
            assert_eq!(watched.silent().await, [false]);
        }
    }

    #[tokio::test]
    async fn the_time_is_the_one_in_the_configuration() {
        let watched = Watched::new(10).await;
        let coordinator = &watched.served.coordinator;
        add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        next(coordinator, ada).await.unwrap();
        watched.time.pass(9 * MINUTE);
        assert_eq!(watched.silent().await, [false]);
        watched.time.pass(MINUTE);
        assert_eq!(watched.silent().await, [true]);
    }

    #[tokio::test]
    async fn a_worker_with_no_task_never_counts_as_silent() {
        let watched = Watched::new(15).await;
        let coordinator = &watched.served.coordinator;
        let task = add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        live(coordinator, "grace").await;
        coordinator.check_in(ada).await.unwrap();
        assert_eq!(start(coordinator, ada).await, task);
        hand_in_a_report(coordinator, ada, task).await;
        watched.time.pass(20 * MINUTE);
        assert_eq!(watched.silent().await, Vec::<bool>::new());
        assert_eq!(
            coordinator
                .store
                .holders_to_hear_from()
                .await
                .unwrap()
                .len(),
            0
        );
    }

    #[tokio::test]
    async fn a_claim_that_ends_ends_the_silence() {
        let mut watched = Watched::new(15).await;
        let coordinator = Arc::clone(&watched.served.coordinator);
        add(&coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(&coordinator, "ada").await;
        next(&coordinator, ada).await.unwrap();
        watched.time.pass(15 * MINUTE);
        watched.told().await;
        execute(&coordinator, "UPDATE claims SET ended_at_ms = 1").await;
        watched.time.pass(MINUTE);
        watched.told().await;
        assert_eq!(watched.silent().await, Vec::<bool>::new());
    }

    #[tokio::test]
    async fn a_worker_told_that_it_no_longer_holds_its_task_was_heard() {
        let watched = Watched::new(15).await;
        let coordinator = &watched.served.coordinator;
        let task = add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        assert_eq!(start(coordinator, ada).await, task);
        watched.time.pass(15 * MINUTE);
        release(coordinator, task).await.unwrap();
        assert!(coordinator.silence().is_silent(ada));
        let told = coordinator.confirm_start(ada, TaskId(task)).await;
        assert!(matches!(told, Err(WorkerCallError::NoLongerHeld(_))));
        assert!(!coordinator.silence().is_silent(ada));
    }

    #[tokio::test]
    async fn correcting_the_clock_neither_starts_nor_ends_nor_delays_silence() {
        let watched = Watched::new(15).await;
        let coordinator = &watched.served.coordinator;
        add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        watched.time.correct(Timestamp::constant(7_200, 0));
        next(coordinator, ada).await.unwrap();
        watched.time.correct(Timestamp::constant(100_000, 0));
        assert_eq!(watched.silent().await, [false]);
        watched.time.correct(Timestamp::UNIX_EPOCH);
        watched.time.pass(14 * MINUTE);
        assert_eq!(watched.silent().await, [false]);
        watched.time.pass(MINUTE);
        assert_eq!(watched.silent().await, [true]);
        watched.time.correct(Timestamp::constant(100_000, 0));
        assert_eq!(watched.silent().await, [true]);
    }

    #[tokio::test]
    async fn a_worker_that_was_long_idle_is_not_silent_when_it_claims() {
        let watched = Watched::new(15).await;
        let coordinator = &watched.served.coordinator;
        add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        watched.time.pass(20 * MINUTE);
        next(coordinator, ada).await.unwrap();
        assert_eq!(watched.silent().await, [false]);
    }
}
