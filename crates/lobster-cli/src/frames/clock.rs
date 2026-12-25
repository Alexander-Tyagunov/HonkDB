//! The time for limits that must also hold while the computer sleeps.

use std::time::{Duration, Instant, SystemTime};

/// A moment on two clocks. The steady one can stop while the computer sleeps, and a person can set
/// the other one back. The time between two moments is the longer one, so a limit is never late.
#[derive(Clone, Copy, Debug)]
pub struct Moment {
    pub steady: Instant,
    wall: SystemTime,
}

impl Moment {
    pub fn now() -> Self {
        Self { steady: Instant::now(), wall: SystemTime::now() }
    }

    pub fn since(self, earlier: Self) -> Duration {
        let wall = self.wall.duration_since(earlier.wall).unwrap_or_default();
        self.steady.saturating_duration_since(earlier.steady).max(wall)
    }

    #[cfg(test)]
    pub fn after(self, time: Duration) -> Self {
        Self { steady: self.steady + time, wall: self.wall + time }
    }
}

/// Gives the time. A test can move it forward.
#[derive(Default)]
pub struct Clock {
    #[cfg(test)]
    ahead: std::sync::Mutex<Duration>,
}

impl Clock {
    #[cfg(not(test))]
    pub fn now(&self) -> Moment {
        Moment::now()
    }

    #[cfg(test)]
    pub fn now(&self) -> Moment {
        Moment::now().after(*self.ahead.lock().expect("no test stopped here"))
    }

    #[cfg(test)]
    pub fn go(&self, time: Duration) {
        *self.ahead.lock().expect("no test stopped here") += time;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sleep_counts_and_a_clock_that_goes_back_does_not() {
        let start = Moment::now();
        let hour = Duration::from_secs(3600);
        let slept = Moment { wall: start.wall + hour, ..start };
        assert_eq!(slept.since(start), hour);
        let back = Moment { wall: start.wall - hour, ..start.after(hour) };
        assert_eq!(back.since(start), hour);
    }
}
