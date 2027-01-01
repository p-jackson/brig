use std::future::pending;
use std::time::{Duration, Instant};

use jiff::Timestamp;
use rustix::time::{ClockId, clock_gettime};
use tokio::sync::watch;

/// The one place the Coordinator reads the time from, and waits on.
#[derive(Debug, Clone)]
pub struct Clock(Source);

#[derive(Debug, Clone)]
enum Source {
    System {
        made_at: Instant,
        made_at_with_sleep: Duration,
    },
    Set(watch::Receiver<Moment>),
}

/// What moves a set [`Clock`]. The clock stands still between two calls, and for good once this
/// is dropped.
#[derive(Debug)]
pub struct ClockHands(watch::Sender<Moment>);

#[derive(Debug, Clone, Copy)]
pub struct Moment {
    pub now: Timestamp,
    pub awake: Duration,
    pub asleep: Duration,
}

impl Moment {
    pub fn passed(self) -> Duration {
        self.awake + self.asleep
    }
}

impl ClockHands {
    /// Lets time pass on a machine that is awake.
    pub fn pass(&self, duration: Duration) {
        self.0.send_modify(|moment| {
            moment.now += duration;
            moment.awake += duration;
        });
    }

    /// Lets the machine sleep and wake again.
    pub fn sleep(&self, duration: Duration) {
        self.0.send_modify(|moment| {
            moment.now += duration;
            moment.asleep += duration;
        });
    }

    /// Changes what the clock says while no time passes, as a correction of the system's clock
    /// does.
    pub fn correct(&self, now: Timestamp) {
        self.0.send_modify(|moment| moment.now = now);
    }

    /// Sets the time. Time that passes this way passes on a machine that is awake.
    pub fn set(&self, now: Timestamp) {
        self.0.send_modify(|moment| {
            let passed = Duration::try_from(now.duration_since(moment.now));
            moment.now = now;
            moment.awake += passed.unwrap_or_default();
        });
    }
}

impl Clock {
    /// The operating system's clock.
    #[must_use]
    #[expect(clippy::disallowed_methods, reason = "this is the Clock")]
    pub fn system() -> Self {
        Self(Source::System {
            made_at: Instant::now(),
            made_at_with_sleep: time_with_sleep(),
        })
    }

    /// A clock that stands still at `now` until its hands move it.
    #[must_use]
    pub fn set_at(now: Timestamp) -> (ClockHands, Self) {
        let (hands, moment) = watch::channel(Moment {
            now,
            awake: Duration::ZERO,
            asleep: Duration::ZERO,
        });
        (ClockHands(hands), Self(Source::Set(moment)))
    }

    pub(crate) fn now(&self) -> Timestamp {
        self.moment().now
    }

    #[expect(clippy::disallowed_methods, reason = "this is the Clock")]
    pub(crate) fn moment(&self) -> Moment {
        match &self.0 {
            Source::System {
                made_at,
                made_at_with_sleep,
            } => {
                let awake = made_at.elapsed();
                let passed = time_with_sleep().saturating_sub(*made_at_with_sleep);
                Moment {
                    now: Timestamp::now(),
                    awake,
                    asleep: passed.saturating_sub(awake),
                }
            }
            Source::Set(moment) => *moment.borrow(),
        }
    }

    #[expect(clippy::disallowed_methods, reason = "this is the Clock")]
    pub(crate) async fn sleep(&self, duration: Duration) {
        match &self.0 {
            Source::System { .. } => tokio::time::sleep(duration).await,
            Source::Set(_) => self.sleep_since(self.now(), duration).await,
        }
    }

    #[expect(clippy::disallowed_methods, reason = "this is the Clock")]
    pub(crate) async fn sleep_since(&self, start: Timestamp, duration: Duration) {
        let end = start + duration;
        match &self.0 {
            Source::System { .. } => {
                let left = Duration::try_from(self.now().duration_until(end));
                tokio::time::sleep(left.unwrap_or_default().min(duration)).await;
            }
            Source::Set(moment) => {
                let mut moment = moment.clone();
                let most = moment.borrow().passed() + duration;
                let is_over = |moment: &Moment| moment.now >= end || moment.passed() >= most;
                if moment.wait_for(is_over).await.is_err() {
                    pending::<()>().await;
                }
            }
        }
    }
}

#[cfg(target_os = "linux")]
const COUNTS_SLEEP: ClockId = ClockId::Boottime;
#[cfg(not(target_os = "linux"))]
const COUNTS_SLEEP: ClockId = ClockId::Monotonic;

fn time_with_sleep() -> Duration {
    clock_gettime(COUNTS_SLEEP).try_into().unwrap_or_default()
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "this test times the system clock's wait with tokio's paused time"
)]
mod tests {
    use tokio::time::Instant;

    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_system_clock_that_was_set_back_does_not_make_a_wait_longer() {
        let minute = Duration::from_secs(60);
        let before_it_was_set_back = Timestamp::now() + 120 * minute;
        let started = Instant::now();
        Clock::system()
            .sleep_since(before_it_was_set_back, minute)
            .await;
        assert_eq!(started.elapsed(), minute);
    }
}
