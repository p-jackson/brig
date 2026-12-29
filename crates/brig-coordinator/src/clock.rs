use std::future::pending;
use std::time::Duration;

use jiff::Timestamp;
use tokio::sync::watch;

/// The one place the Coordinator reads the time from, and waits on.
#[derive(Debug, Clone)]
pub struct Clock(Source);

#[derive(Debug, Clone)]
enum Source {
    System,
    SetBy(watch::Receiver<Timestamp>),
}

impl Clock {
    /// The operating system's clock.
    #[must_use]
    pub fn system() -> Self {
        Self(Source::System)
    }

    /// A clock that stands still until the other end of the channel sends another time.
    #[must_use]
    pub fn set_by(time: watch::Receiver<Timestamp>) -> Self {
        Self(Source::SetBy(time))
    }

    #[expect(clippy::disallowed_methods, reason = "this is the Clock")]
    pub(crate) fn now(&self) -> Timestamp {
        match &self.0 {
            Source::System => Timestamp::now(),
            Source::SetBy(time) => *time.borrow(),
        }
    }

    #[expect(clippy::disallowed_methods, reason = "this is the Clock")]
    pub(crate) async fn sleep(&self, duration: Duration) {
        match &self.0 {
            Source::System => tokio::time::sleep(duration).await,
            Source::SetBy(_) => self.sleep_since(self.now(), duration).await,
        }
    }

    #[expect(clippy::disallowed_methods, reason = "this is the Clock")]
    pub(crate) async fn sleep_since(&self, start: Timestamp, duration: Duration) {
        let end = start + duration;
        match &self.0 {
            Source::System => {
                let left = Duration::try_from(self.now().duration_until(end));
                tokio::time::sleep(left.unwrap_or_default().min(duration)).await;
            }
            Source::SetBy(time) => {
                if time.clone().wait_for(|now| *now >= end).await.is_err() {
                    pending::<()>().await;
                }
            }
        }
    }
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
