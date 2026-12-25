//! The limit for the work of one change, because all other writers wait until it ends.

use std::cell::Cell;
use std::time::{Duration, Instant};

use crate::error::{ErrorCode, InputError};
use crate::{Result, Writer};

/// The work of the change that is open now.
#[derive(Debug, Default)]
pub(crate) struct ChangeWork {
    /// The bytes of the records that it read and wrote. A record counts each time.
    bytes: Cell<u64>,
    max_bytes: Option<u64>,
    end: Option<(Instant, Duration)>,
}

impl ChangeWork {
    pub(crate) fn add(&self, bytes: usize) {
        self.bytes.set(self.bytes.get().saturating_add(bytes as u64));
    }
}

impl Writer<'_> {
    /// Sets the limits for [`Writer::check_work`]: the bytes of the records that this change reads
    /// and writes, and its time from now on. A record counts each time, also in triggers, in rules
    /// of a role and in the history. Without a limit, an import can be as long as it must be.
    pub fn limit_work(&mut self, max_bytes: u64, time: Option<Duration>) {
        let work = &mut self.change.work;
        work.max_bytes = Some(max_bytes);
        // A time past the end of the clock is no limit.
        work.end = time.and_then(|time| Some((Instant::now().checked_add(time)?, time)));
    }

    /// Fails when this change is over a limit of [`Writer::limit_work`]. Call it before each step,
    /// so that one step on a very large record can always finish.
    pub fn check_work(&self) -> Result<()> {
        let work = &self.change.work;
        let error = match (work.max_bytes, work.end) {
            (Some(max), _) if work.bytes.get() > max => {
                format!("the changes read and write more than {} MiB of records", max >> 20)
            }
            (_, Some((end, time))) if Instant::now() > end => {
                format!("the changes take more than {time:?}")
            }
            _ => return Ok(()),
        };
        let error = InputError::new(error).code(ErrorCode::WriteTooLarge);
        Err(error.hint("send fewer changes in one request").into())
    }
}
