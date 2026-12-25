//! The clock of the computer, for the age of the keys of writes. Only a test can let it jump: the
//! program has no code for that.

#[cfg(test)]
use std::sync::Arc;
#[cfg(test)]
use std::sync::atomic::{AtomicI64, Ordering};
#[cfg(test)]
use std::time::Duration;

use lobster_core::Timestamp;

#[derive(Clone, Default)]
pub struct Clock {
    /// Microseconds. All clones share them.
    #[cfg(test)]
    ahead: Arc<AtomicI64>,
}

impl Clock {
    #[cfg(not(test))]
    #[allow(clippy::unused_self, reason = "the one of the tests uses it")]
    pub fn now(&self) -> Timestamp {
        Timestamp::now()
    }

    #[cfg(test)]
    pub fn now(&self) -> Timestamp {
        let now = Timestamp::now();
        let ahead = self.ahead.load(Ordering::SeqCst);
        Timestamp::from_micros(now.micros() + ahead).unwrap_or(now)
    }

    /// Sets how far this clock is ahead of the real one. The time that only goes forward, and all other
    /// clocks of the server, stay as they are.
    #[cfg(test)]
    pub fn set_ahead(&self, time: Duration) {
        self.ahead.store(time.as_micros() as i64, Ordering::SeqCst);
    }
}
