//! The clocks for everything that must end, also when the computer sleeps.
//!
//! `std::time::Instant` stands still while a computer sleeps, so a session could go on in the
//! morning. This module reads two clocks. Nobody can set the first one, and it counts sleep:
//!
//! - macOS: `CLOCK_MONOTONIC`, which "will continue to increment while the system is asleep"
//!   (`man clock_gettime`). It is the time of day without the time of the start. The system moves
//!   both when somebody sets the time, so the difference stays.
//! - Linux: `CLOCK_BOOTTIME`, which "also includes any time that the system is suspended"
//!   (`man 2 clock_gettime`). `CLOCK_MONOTONIC` does not count this time there.
//! - Other systems: `Instant`, which can stand still.
//!
//! The second clock is the time of day. It can only make an end come earlier.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// The first clock of macOS comes from two values, so it can go back by a very short time.
const TOLERANCE: Duration = Duration::from_secs(1);

/// One time on both clocks. A clock that gives no time is `None`. All processes of a computer have the same
/// clocks, so one can send its time to another one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Moment {
    steady: Option<Duration>,
    day: Option<Duration>,
}

impl Moment {
    fn now() -> Self {
        Self { steady: steady(), day: SystemTime::now().duration_since(UNIX_EPOCH).ok() }
    }

    /// Says if less than `limit` is over since this time. The earlier end wins: one of the two clocks
    /// is enough for a `false`. Without a time, or when the first clock went back, it is `false` too.
    pub fn is_within(self, limit: Duration, now: Self) -> bool {
        let steady = self.steady.zip(now.steady);
        let day = self.day.zip(now.day);
        steady.is_some_and(|(start, now)| {
            start.saturating_sub(now) < TOLERANCE && now.saturating_sub(start) < limit
        }) && day.is_some_and(|(start, now)| now.saturating_sub(start) < limit)
    }

    /// The time since this one, on the clock that shows more. It is `None` when a clock gives no time.
    pub fn elapsed(self, now: Self) -> Option<Duration> {
        let (steady, steady_now) = self.steady.zip(now.steady)?;
        let (day, day_now) = self.day.zip(now.day)?;
        Some(steady_now.saturating_sub(steady).max(day_now.saturating_sub(day)))
    }

    /// The later one of this time and `other`. A time after `now` is not possible, so it changes nothing.
    pub fn or_later(self, other: Self, now: Self) -> Self {
        let is_later = other.steady > self.steady && other.steady <= now.steady;
        if is_later { other } else { self }
    }

    /// The clock that nobody can set. A wait uses only this one: with the time of day, a person
    /// could make a wait shorter, or wait for a year after a correction of the clock.
    pub fn steady(self) -> Option<Duration> {
        self.steady
    }
}

/// Gives the time. A test can use its own clock.
#[derive(Clone)]
pub struct Clock(Arc<dyn Fn() -> Moment + Send + Sync>);

impl Default for Clock {
    fn default() -> Self {
        Self(Arc::new(Moment::now))
    }
}

impl Clock {
    pub fn now(&self) -> Moment {
        (self.0)()
    }
}

#[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
fn steady() -> Option<Duration> {
    #[cfg(target_vendor = "apple")]
    use rustix::time::ClockId;
    use rustix::time::{DynamicClockId, clock_gettime_dynamic};

    #[cfg(target_vendor = "apple")]
    let id = DynamicClockId::Known(ClockId::Monotonic);
    #[cfg(not(target_vendor = "apple"))]
    let id = DynamicClockId::Boottime;
    // The usual function of the library panics after an error. Here an error ends the session.
    clock_gettime_dynamic(id).ok()?.try_into().ok()
}

#[cfg(not(any(target_vendor = "apple", target_os = "linux", target_os = "android")))]
fn steady() -> Option<Duration> {
    use std::sync::LazyLock;
    use std::time::Instant;

    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    Some(START.elapsed())
}

/// A clock for tests. It goes on like the real one, or stands still, and a test can move it.
#[cfg(test)]
#[derive(Clone, Default)]
pub struct Hands {
    still: Option<Moment>,
    /// The seconds to add to the first clock and to the time of day, or `None` for an error.
    moved: Arc<std::sync::Mutex<[Option<i64>; 2]>>,
}

#[cfg(test)]
impl Hands {
    pub fn running() -> Self {
        let hands = Self::default();
        hands.set(Some(0), Some(0));
        hands
    }

    pub fn still() -> Self {
        let still = Moment {
            steady: Some(Duration::from_secs(1_000_000)),
            day: Some(Duration::from_secs(1_800_000_000)),
        };
        Self { still: Some(still), ..Self::running() }
    }

    /// Moves both clocks away from their real time, by seconds.
    pub fn set(&self, steady: Option<i64>, day: Option<i64>) {
        *self.moved.lock().expect("no test stopped here") = [steady, day];
    }

    /// Moves both clocks to this time after their start.
    pub fn at(&self, after: Duration) {
        let seconds = i64::try_from(after.as_secs()).ok();
        self.set(seconds, seconds);
    }

    pub fn clock(&self) -> Clock {
        let hands = self.clone();
        Clock(Arc::new(move || {
            let real = hands.still.unwrap_or_else(Moment::now);
            let [steady, day] = *hands.moved.lock().expect("no test stopped here");
            let add = |time: Option<Duration>, by: Option<i64>| {
                let (time, by) = time.zip(by)?;
                let size = Duration::from_secs(by.unsigned_abs());
                if by < 0 { time.checked_sub(size) } else { time.checked_add(size) }
            };
            Moment { steady: add(real.steady, steady), day: add(real.day, day) }
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMIT: Duration = Duration::from_secs(60);

    /// WEB-07
    #[test]
    fn the_earlier_end_of_both_clocks_wins() {
        let hands = Hands::still();
        let clock = hands.clock();
        let start = clock.now();
        for (steady, day, expected) in [
            (Some(0), Some(0), true),
            (Some(59), Some(59), true),
            (Some(60), Some(0), false),
            (Some(0), Some(60), false),
            // Somebody sets the time of day back. This makes nothing longer.
            (Some(59), Some(-100_000), true),
            (Some(60), Some(-100_000), false),
            // The first clock never goes back, so nobody knows how much time is over.
            (Some(-2), Some(0), false),
            (None, Some(0), false),
            (Some(0), None, false),
        ] {
            hands.set(steady, day);
            assert_eq!(start.is_within(LIMIT, clock.now()), expected, "{steady:?} {day:?}");
        }
        hands.set(None, None);
        let nothing = clock.now();
        hands.set(Some(0), Some(0));
        assert!(!nothing.is_within(LIMIT, clock.now()));
    }

    #[test]
    fn both_clocks_of_this_computer_work() {
        let clock = Clock::default();
        let start = clock.now();
        std::thread::sleep(Duration::from_millis(20));
        let now = clock.now();
        assert!(now.steady() > start.steady(), "{start:?} {now:?}");
        assert!(start.is_within(LIMIT, now), "{start:?} {now:?}");
        assert!(!start.is_within(Duration::from_millis(10), now), "{start:?} {now:?}");
    }
}
