//! The limit for the work of one change, because all other writers wait until it ends.

use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::error::{ErrorCode, InputError};
use crate::{Result, Writer};

/// A look at the clock costs more than a small record, so a loop looks only after this many steps.
const STEPS: u32 = 256;

/// The work of the change that is open now.
#[derive(Debug, Default)]
pub(crate) struct ChangeWork {
    /// The bytes of the records that it read and wrote. A record counts each time.
    bytes: Cell<u64>,
    steps: Cell<u32>,
    max_bytes: Option<u64>,
    end: Option<(Instant, Duration)>,
    /// The change stops when one of these is `true`.
    stops: Vec<Arc<AtomicBool>>,
    /// A loop stopped before its end, so only a part of its writes is there.
    is_partial: Cell<bool>,
}

impl ChangeWork {
    pub(crate) fn add(&self, bytes: usize) {
        self.bytes.set(self.bytes.get().saturating_add(bytes as u64));
    }

    /// Counts one step of a loop over many records, which read or write `bytes`. After an error, the
    /// change cannot be saved.
    pub(crate) fn step(&self, bytes: usize) -> Result<()> {
        self.add(bytes);
        self.check_bytes().inspect_err(|_| self.stop())?;
        self.tick()
    }

    /// The same for a loop that must end also when the change is over the limit for its bytes.
    pub(crate) fn tick(&self) -> Result<()> {
        self.steps.set(self.steps.get().wrapping_add(1));
        if self.steps.get().is_multiple_of(STEPS) {
            self.check_stop().inspect_err(|_| self.stop())?;
        }
        Ok(())
    }

    /// Makes sure that nobody saves a part of a change.
    pub(crate) fn stop(&self) {
        self.is_partial.set(true);
    }

    pub(crate) fn is_partial(&self) -> bool {
        self.is_partial.get()
    }

    fn check_bytes(&self) -> Result<()> {
        match self.max_bytes {
            Some(max) if self.bytes.get() > max => {
                let max = max >> 20;
                Err(too_large(format!("the changes read and write more than {max} MiB of records")))
            }
            _ => Ok(()),
        }
    }

    fn check_stop(&self) -> Result<()> {
        // The flag says only that the change must stop, so the order of other memory does not matter.
        if self.stops.iter().any(|stop| stop.load(Ordering::Relaxed)) {
            let error = InputError::new("the change was stopped, and nothing was saved");
            return Err(error.code(ErrorCode::Canceled).into());
        }
        self.check_time()
    }

    fn check_time(&self) -> Result<()> {
        match self.end {
            Some((end, time)) if Instant::now() > end => {
                Err(too_large(format!("the changes take more than {time:?}")))
            }
            _ => Ok(()),
        }
    }
}

fn too_large(error: String) -> crate::Error {
    let hint = "send fewer changes in one request. The owner can make a large change of the schema \
                with: lobster schema apply";
    InputError::new(error).code(ErrorCode::WriteTooLarge).hint(hint).into()
}

impl Writer<'_> {
    /// Sets the limits of this change: the bytes of the records that it reads and writes, and its
    /// time from now on. A record counts each time, also in triggers, in rules of a role and in the
    /// history. Without a limit, an import can be as long as it must be.
    ///
    /// A change of the schema and an undo can read all records, so they stop at a limit themselves.
    /// Before each other change, call [`Writer::check_work`].
    pub fn limit_work(&mut self, max_bytes: u64, time: Option<Duration>) {
        let work = &mut self.change.work;
        work.max_bytes = Some(max_bytes);
        // A time past the end of the clock is no limit.
        work.end = time.and_then(|time| Some((Instant::now().checked_add(time)?, time)));
    }

    /// Stops a long loop over records soon after one of the flags is `true`, for example when nobody
    /// waits for this change any more. The error has the code [`ErrorCode::Canceled`]. A change of a
    /// few records does not look at the flags, so it is saved also when its client goes away.
    pub fn stop_when(&mut self, flags: &[Arc<AtomicBool>]) {
        self.change.work.stops = flags.to_vec();
    }

    /// Fails when this change is over a limit of [`Writer::limit_work`]. Call it before each step, so
    /// that one step on a very large record can always finish.
    pub fn check_work(&self) -> Result<()> {
        self.change.work.check_bytes()?;
        self.change.work.check_time()
    }

    /// Fails when the time is over, or when a flag of [`Writer::stop_when`] is `true`. It is for a loop
    /// that only reads what this change did.
    pub fn check_stop(&self) -> Result<()> {
        self.change.work.check_stop()
    }
}
