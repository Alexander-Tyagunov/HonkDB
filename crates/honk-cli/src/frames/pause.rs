//! The pause of a frame after a reading that gave no result.
//!
//! Each open page asks again and again, and the database server must not get a query for each of
//! these requests. So the pause depends only on the failures of the frame, and not on its readers.
//!
//! A failure that was much work gets a pause that grows until [`MOST`]. A server that is away for a
//! moment costs almost nothing, and an open page clears itself after 60 seconds without an answer.
//! So the frame then tries often in the first half minute, and at least every 30 seconds later.

use std::time::Duration;

use super::clock::Moment;
use super::results::Nothing;

const FIRST: Duration = Duration::from_secs(5);
/// The longest pause.
pub const MOST: Duration = Duration::from_secs(300);
/// The longest pause after failures that were little work.
const MOST_SMALL: Duration = Duration::from_secs(30);
/// So many small failures get the first pause, before it grows.
const SMALL_TRIES: u32 = 6;

/// How much work a failure was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cost {
    Small,
    Large,
}

impl Cost {
    /// The pause after so many failures of this kind.
    fn pause(self, count: u32) -> Duration {
        let (same, most) = match self {
            Self::Small => (SMALL_TRIES, MOST_SMALL),
            Self::Large => (1, MOST),
        };
        // More steps are not necessary for the longest pause.
        let steps = count.saturating_sub(same).min(6);
        (FIRST * 2_u32.pow(steps)).min(most)
    }
}

/// The failures of one kind since the last result.
struct Failures {
    count: u32,
    /// These three are from the last one.
    why: Nothing,
    at: Moment,
    lasts: Duration,
}

/// The failures of a frame, until a reading gives a result. Each kind has its own count, so a small
/// failure between two large ones does not make their pause short again.
#[derive(Default)]
pub struct Pause {
    /// The version of the frame. A new one starts without a pause.
    version: u64,
    small: Option<Failures>,
    large: Option<Failures>,
}

impl Pause {
    /// The answer for a page during the pause, or `None` when the frame can read.
    pub fn now(&self, version: u64, now: Moment) -> Option<Nothing> {
        if version != self.version {
            return None;
        }
        // Only a check of the token can fail during a pause, and it is small. So this one is newer.
        let mut all = [&self.small, &self.large].into_iter().flatten();
        all.find(|own| now.since(own.at) < own.lasts).map(|own| own.why)
    }

    pub fn fail(&mut self, version: u64, why: Nothing, cost: Cost, now: Moment) {
        if version != self.version {
            *self = Self { version, ..Self::default() };
        }
        let own = match cost {
            Cost::Small => &mut self.small,
            Cost::Large => &mut self.large,
        };
        let count = own.as_ref().map_or(1, |own| own.count.saturating_add(1));
        *own = Some(Failures { count, why, at: now, lasts: cost.pause(count) });
    }

    /// A reading gave a result, so the next failure is a first one again.
    pub fn end(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    /// Fails, and returns the time after the pause of so many seconds.
    fn fail(pause: &mut Pause, version: u64, cost: Cost, now: Moment, seconds: u32) -> Moment {
        pause.fail(version, Nothing::Later, cost, now);
        let last = now.after(SECOND * (seconds - 1));
        // Many questions during the pause change nothing.
        for _ in 0..100 {
            assert_eq!(pause.now(version, last), Some(Nothing::Later), "{seconds}");
        }
        let end = now.after(SECOND * seconds);
        assert_eq!(pause.now(version, end), None, "{seconds}");
        end
    }

    #[test]
    fn a_pause_after_much_work_doubles_until_five_minutes() {
        let (mut pause, mut now) = (Pause::default(), Moment::now());
        assert_eq!(pause.now(1, now), None);
        for seconds in [5, 10, 20, 40, 80, 160, 300, 300] {
            now = fail(&mut pause, 1, Cost::Large, now, seconds);
        }
    }

    #[test]
    fn a_pause_after_little_work_is_never_longer_than_30_seconds() {
        let (mut pause, start) = (Pause::default(), Moment::now());
        let mut now = start;
        for seconds in [5, 5, 5, 5, 5, 5, 10, 20, 30, 30] {
            now = fail(&mut pause, 1, Cost::Small, now, seconds);
        }
        // All tries of the first 40 seconds are at most 10 seconds apart.
        assert_eq!(now.since(start), SECOND * 120);
    }

    #[test]
    fn a_small_failure_does_not_start_the_large_ones_again() {
        let (mut pause, mut now) = (Pause::default(), Moment::now());
        for (cost, seconds) in [
            (Cost::Large, 5),
            (Cost::Large, 10),
            (Cost::Small, 5),
            (Cost::Large, 20),
            (Cost::Small, 5),
            (Cost::Small, 5),
            (Cost::Large, 40),
        ] {
            now = fail(&mut pause, 1, cost, now, seconds);
        }
        // A small failure also does not end a long pause that is not over.
        pause.fail(1, Nothing::Later, Cost::Large, now);
        pause.fail(1, Nothing::Refused, Cost::Small, now);
        assert_eq!(pause.now(1, now), Some(Nothing::Refused));
        assert_eq!(pause.now(1, now.after(SECOND * 79)), Some(Nothing::Later));
        assert_eq!(pause.now(1, now.after(SECOND * 80)), None);
    }

    #[test]
    fn a_result_and_a_new_version_start_with_the_shortest_pause() {
        let (mut pause, mut now) = (Pause::default(), Moment::now());
        for seconds in [5, 10] {
            now = fail(&mut pause, 1, Cost::Large, now, seconds);
        }
        pause.end();
        assert_eq!(pause.now(1, now), None);
        for seconds in [5, 10] {
            now = fail(&mut pause, 1, Cost::Large, now, seconds);
        }
        pause.fail(1, Nothing::Refused, Cost::Large, now);
        assert_eq!(pause.now(1, now), Some(Nothing::Refused));
        assert_eq!(pause.now(2, now), None, "the owner published something else");
        fail(&mut pause, 2, Cost::Large, now, 5);
    }
}
