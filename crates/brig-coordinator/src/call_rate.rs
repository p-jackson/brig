use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use jiff::Timestamp;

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
    at: Timestamp,
}

impl CallRate {
    pub fn new(calls_per_minute: u32, clock: Clock) -> Self {
        let between_calls = MINUTE / calls_per_minute.max(1);
        Self {
            between_calls,
            time_to_refill: between_calls * calls_per_minute.max(1),
            taken: Mutex::new(Taken {
                time_to_give_back: Duration::ZERO,
                at: clock.now(),
            }),
            clock,
        }
    }

    pub fn take(&self) -> Result<(), Duration> {
        let now = self.clock.now();
        let mut taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        let passed = Duration::try_from(now.duration_since(taken.at)).unwrap_or_default();
        taken.time_to_give_back = taken.time_to_give_back.saturating_sub(passed);
        taken.at = now;
        let with_this_call = taken.time_to_give_back + self.between_calls;
        if with_this_call > self.time_to_refill {
            return Err(with_this_call.saturating_sub(self.time_to_refill));
        }
        taken.time_to_give_back = with_this_call;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use tokio::sync::watch;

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
        let (time, clock) = watch::channel(Timestamp::UNIX_EPOCH);
        let rate = CallRate::new(60, Clock::set_by(clock));
        assert_eq!(taken_at_once(&rate), (60, SECOND));
        time.send_modify(|now| *now += SECOND / 4);
        assert_eq!(taken_at_once(&rate), (0, SECOND * 3 / 4));
        time.send_modify(|now| *now += SECOND * 3 / 4);
        assert_eq!(taken_at_once(&rate), (1, SECOND));
        time.send_modify(|now| *now += SECOND * 5 / 2);
        assert_eq!(taken_at_once(&rate), (2, SECOND / 2));
        time.send_modify(|now| *now += MINUTE * 60);
        assert_eq!(taken_at_once(&rate), (60, SECOND));
    }

    #[test]
    fn a_clock_that_is_set_back_makes_no_wait_longer() {
        let (time, clock) = watch::channel(Timestamp::UNIX_EPOCH);
        let rate = CallRate::new(60, Clock::set_by(clock));
        assert_eq!(taken_at_once(&rate), (60, SECOND));
        time.send_modify(|now| *now -= MINUTE * 60);
        assert_eq!(taken_at_once(&rate), (0, SECOND));
        time.send_modify(|now| *now += SECOND);
        assert_eq!(taken_at_once(&rate), (1, SECOND));
    }

    #[test]
    fn a_clock_that_is_set_back_takes_no_calls_away() {
        let (time, clock) = watch::channel(Timestamp::UNIX_EPOCH);
        let rate = CallRate::new(60, Clock::set_by(clock));
        time.send_modify(|now| *now -= MINUTE * 60);
        for _ in 0..20 {
            assert_eq!(rate.take(), Ok(()));
        }
        time.send_modify(|now| *now -= MINUTE * 60);
        assert_eq!(taken_at_once(&rate), (40, SECOND));
    }

    #[test]
    fn any_number_of_calls_can_be_configured() {
        for (calls, wait) in [(1, MINUTE), (7, MINUTE / 7), (90, MINUTE / 90)] {
            let (_time, clock) = watch::channel(Timestamp::UNIX_EPOCH);
            let rate = CallRate::new(calls, Clock::set_by(clock));
            assert_eq!(taken_at_once(&rate), (calls as usize, wait));
        }
        let (_time, clock) = watch::channel(Timestamp::UNIX_EPOCH);
        assert_eq!(CallRate::new(u32::MAX, Clock::set_by(clock)).take(), Ok(()));
    }
}
