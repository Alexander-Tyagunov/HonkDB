//! The pause of a frame after a reading that gave no result.
//!
//! Each open page asks again and again, and the database server must not get a query for each of
//! these requests. So the pause depends only on the failures of the frame, and not on its readers.

use std::time::Duration;

use super::clock::Moment;
use super::results::Nothing;

/// The pause after the first failure. Each further failure doubles it.
const FIRST: Duration = Duration::from_secs(5);
/// The longest pause.
pub const MOST: Duration = Duration::from_secs(300);

struct Failure {
    /// The version of the frame. A new one starts without a pause.
    version: u64,
    why: Nothing,
    at: Moment,
    lasts: Duration,
}

/// The last failure of a frame, until a reading gives a result.
#[derive(Default)]
pub struct Pause(Option<Failure>);

impl Pause {
    /// The answer for a page during the pause, or `None` when the frame can read.
    pub fn now(&self, version: u64, now: Moment) -> Option<Nothing> {
        let failure = self.0.as_ref().filter(|own| own.version == version)?;
        (now.since(failure.at) < failure.lasts).then_some(failure.why)
    }

    pub fn fail(&mut self, version: u64, why: Nothing, now: Moment) {
        let earlier = self.0.as_ref().filter(|own| own.version == version);
        let lasts = earlier.map_or(FIRST, |own| (own.lasts * 2).min(MOST));
        self.0 = Some(Failure { version, why, at: now, lasts });
    }

    /// A reading gave a result, so the next failure is a first one again.
    pub fn end(&mut self) {
        self.0 = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    /// Fails, and returns the time after the pause of so many seconds.
    fn fail(pause: &mut Pause, version: u64, now: Moment, seconds: u32) -> Moment {
        pause.fail(version, Nothing::Later, now);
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
    fn a_pause_grows_with_each_failure_until_five_minutes() {
        let (mut pause, mut now) = (Pause::default(), Moment::now());
        assert_eq!(pause.now(1, now), None);
        for seconds in [5, 10, 20, 40, 80, 160, 300, 300] {
            now = fail(&mut pause, 1, now, seconds);
        }
    }

    #[test]
    fn a_result_and_a_new_version_start_with_the_shortest_pause() {
        let (mut pause, mut now) = (Pause::default(), Moment::now());
        for seconds in [5, 10] {
            now = fail(&mut pause, 1, now, seconds);
        }
        pause.end();
        assert_eq!(pause.now(1, now), None);
        for seconds in [5, 10] {
            now = fail(&mut pause, 1, now, seconds);
        }
        pause.fail(1, Nothing::Refused, now);
        assert_eq!(pause.now(1, now), Some(Nothing::Refused));
        assert_eq!(pause.now(2, now), None, "the owner published something else");
        fail(&mut pause, 2, now, 5);
    }
}
