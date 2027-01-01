use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use crate::Clock;

const MINUTE: Duration = Duration::from_secs(60);

pub struct CallRate {
    clock: Clock,
    between_calls: Duration,
    time_to_refill: Duration,
    taken: Mutex<Taken>,
}

struct Taken {
    time_to_give_back: Duration,
    at: Duration,
}

impl CallRate {
    pub fn new(calls_per_minute: u32, clock: Clock) -> Self {
        let calls_per_minute = calls_per_minute.max(1);
        Self::of(calls_per_minute, MINUTE / calls_per_minute, clock)
    }

    pub fn of(at_once: u32, between_calls: Duration, clock: Clock) -> Self {
        Self {
            between_calls,
            time_to_refill: between_calls * at_once,
            taken: Mutex::new(Taken {
                time_to_give_back: Duration::ZERO,
                at: passed(&clock),
            }),
            clock,
        }
    }

    pub fn take(&self) -> Result<(), Duration> {
        let now = passed(&self.clock);
        let mut taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        let since_the_last = now.saturating_sub(taken.at);
        taken.time_to_give_back = taken.time_to_give_back.saturating_sub(since_the_last);
        taken.at = now;
        let with_this_call = taken.time_to_give_back + self.between_calls;
        if with_this_call > self.time_to_refill {
            return Err(with_this_call.saturating_sub(self.time_to_refill));
        }
        taken.time_to_give_back = with_this_call;
        Ok(())
    }
}

fn passed(clock: &Clock) -> Duration {
    let moment = clock.moment();
    moment.awake + moment.asleep
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;

    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    fn taken_at_once(rate: &CallRate) -> (usize, Duration) {
        let mut taken = 0;
        loop {
            match rate.take() {
                Ok(()) => taken += 1,
                Err(wait) => return (taken, wait),
            }
        }
    }

    #[test]
    fn a_minutes_calls_are_taken_at_once_and_then_one_in_each_part_of_it() {
        let (time, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
        let rate = CallRate::new(60, clock);
        assert_eq!(taken_at_once(&rate), (60, SECOND));
        time.pass(SECOND / 4);
        assert_eq!(taken_at_once(&rate), (0, SECOND * 3 / 4));
        time.pass(SECOND * 3 / 4);
        assert_eq!(taken_at_once(&rate), (1, SECOND));
        time.pass(SECOND * 5 / 2);
        assert_eq!(taken_at_once(&rate), (2, SECOND / 2));
        time.pass(MINUTE * 60);
        assert_eq!(taken_at_once(&rate), (60, SECOND));
    }

    #[test]
    fn a_correction_of_the_clock_changes_nothing() {
        let hour = MINUTE * 60;
        for corrected in [Timestamp::UNIX_EPOCH - hour, Timestamp::UNIX_EPOCH + hour] {
            let (time, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
            let rate = CallRate::new(60, clock);
            for _ in 0..20 {
                assert_eq!(rate.take(), Ok(()));
            }
            time.correct(corrected);
            assert_eq!(taken_at_once(&rate), (40, SECOND));
            time.pass(SECOND);
            assert_eq!(taken_at_once(&rate), (1, SECOND));
        }
    }

    #[test]
    fn time_asleep_gives_calls_back_too() {
        let (time, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
        let rate = CallRate::new(60, clock);
        assert_eq!(taken_at_once(&rate), (60, SECOND));
        time.sleep(SECOND * 30);
        assert_eq!(taken_at_once(&rate), (30, SECOND));
    }

    #[test]
    fn any_number_of_calls_can_be_configured() {
        for (calls, wait) in [(1, MINUTE), (7, MINUTE / 7), (90, MINUTE / 90)] {
            let (_, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
            let rate = CallRate::new(calls, clock);
            assert_eq!(taken_at_once(&rate), (calls as usize, wait));
        }
        let (_, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
        assert_eq!(CallRate::new(u32::MAX, clock).take(), Ok(()));
    }
}
