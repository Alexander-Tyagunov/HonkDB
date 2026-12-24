//! The age of saved answers by a clock that only goes forward. The clock of the computer can jump, and
//! then an answer would look older than it is.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// The answers of so much time share one entry.
const STEP: Duration = Duration::from_secs(60);

/// Which answers this program saved in the last time. All clones share it.
///
/// Nobody knows the age of an answer from before the start, so it counts from the start.
#[derive(Clone)]
pub(crate) struct Ages(Arc<Mutex<State>>);

struct State {
    /// The start of a [`STEP`], and the lowest time that an answer of this step has in the file.
    steps: VecDeque<(Instant, u64)>,
    #[cfg(test)]
    skipped: Duration,
}

impl State {
    fn now(&self) -> Instant {
        #[cfg(test)]
        let skipped = self.skipped;
        #[cfg(not(test))]
        let skipped = Duration::ZERO;
        Instant::now() + skipped
    }
}

impl Default for Ages {
    fn default() -> Self {
        // An answer in the file can have each time.
        let steps = VecDeque::from([(Instant::now(), 0)]);
        Self(Arc::new(Mutex::new(State {
            steps,
            #[cfg(test)]
            skipped: Duration::ZERO,
        })))
    }
}

impl Ages {
    /// Notes a new answer with the time `at` in the file.
    pub(crate) fn add(&self, at: u64) {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let now = state.now();
        match state.steps.back_mut() {
            Some((start, lowest)) if now.duration_since(*start) < STEP => *lowest = at.min(*lowest),
            _ => state.steps.push_back((now, at)),
        }
    }

    /// The lowest time in the file that an answer younger than `life` can have. All answers with a
    /// lower time are older.
    pub(crate) fn lowest(&self, life: Duration) -> u64 {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let now = state.now();
        // The last answer of a step can be younger than its start.
        while state.steps.front().is_some_and(|(start, _)| now.duration_since(*start) > life + STEP)
        {
            state.steps.pop_front();
        }
        state.steps.iter().map(|(_, lowest)| *lowest).min().unwrap_or(u64::MAX)
    }

    /// Lets time pass without a wait.
    #[cfg(test)]
    pub(crate) fn skip(&self, time: Duration) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).skipped += time;
    }
}
