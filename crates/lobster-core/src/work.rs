//! The limit for the work of one change, because all other writers wait until it ends.

use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use lobster_store::PAGE_SIZE;

use crate::error::{ErrorCode, InputError};
use crate::{Result, Writer};

/// A look at the clock costs more than a small record, so a loop looks only after this many steps.
const STEPS: u32 = 256;
/// One part of a list has this share of the limit for the memory, because nobody looks at the limit
/// before the part is written.
const PARTS: u64 = 8;

/// The work of the change that is open now.
#[derive(Debug, Default)]
pub(crate) struct ChangeWork {
    /// The bytes of the records that it read and wrote. A record counts each time.
    bytes: Cell<u64>,
    steps: Cell<u32>,
    max_bytes: Option<u64>,
    end: Option<(Instant, Duration)>,
    /// The bytes of the lists that the change keeps until its end, or until the next write of an index.
    held: Cell<u64>,
    max_memory: Option<u64>,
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

    pub(crate) fn has_memory_limit(&self) -> bool {
        self.max_memory.is_some()
    }

    /// Counts bytes that stay in the memory. [`Writer::check_memory`] compares them with the limit.
    pub(crate) fn hold(&self, bytes: usize) {
        self.held.set(self.held.get().saturating_add(bytes as u64));
    }

    /// The memory of these bytes is free again.
    pub(crate) fn release(&self, bytes: usize) {
        self.held.set(self.held.get().saturating_sub(bytes as u64));
    }

    /// The most bytes of a list that a loop writes before it reads the next part. `usual` is the
    /// number without a limit.
    pub(crate) fn part(&self, usual: usize) -> usize {
        let part = self.max_memory.map(|max| usize::try_from(max / PARTS).unwrap_or(usize::MAX));
        part.map_or(usual, |part| part.min(usual))
    }

    /// The most changes of an index that wait for one write. In a large index, each one can change
    /// another page.
    pub(crate) fn most_keys(&self, usual: usize) -> usize {
        self.part(usual * PAGE_SIZE).div_ceil(PAGE_SIZE)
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
    let hint = "send fewer changes in one request. For a large change of the schema or a large \
                undo, the owner can stop the server and run: lobster schema apply DB --file FILE, \
                or lobster undo DB CHANGE";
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
        self.change.work.max_bytes = Some(max_bytes);
        self.change.work.end = None;
        if let Some(time) = time {
            self.limit_time(Duration::ZERO, time);
        }
    }

    /// Sets the time of this change. `spent` is the time of its earlier runs, so that all runs
    /// together have one limit.
    pub fn limit_time(&mut self, spent: Duration, time: Duration) {
        // A time past the end of the clock is no limit.
        let end = Instant::now().checked_add(time.saturating_sub(spent));
        self.change.work.end = end.map(|end| (end, time));
    }

    /// Sets the most memory of this transaction: all pages that it changed until now, and the lists of
    /// this change. It is for a change of the schema, an undo and a purge. They look at the limit
    /// after each part of at most an eighth of it, so they can need a little more. Without a limit,
    /// a new index needs about its size.
    pub fn limit_memory(&mut self, max_bytes: u64) {
        self.change.work.max_memory = Some(max_bytes);
    }

    /// Counts bytes of a list for [`Writer::limit_memory`], and looks at the limit.
    pub(crate) fn hold(&self, bytes: usize) -> Result<()> {
        self.change.work.hold(bytes);
        self.check_memory()
    }

    /// Fails when the transaction needs more memory than its limit. Then nobody can save it.
    pub(crate) fn check_memory(&self) -> Result<()> {
        let work = &self.change.work;
        let Some(max) = work.max_memory else { return Ok(()) };
        if (self.txn.memory() as u64).saturating_add(work.held.get()) <= max {
            return Ok(());
        }
        work.stop();
        Err(too_large(format!("the changes need more than {} MiB of memory", max >> 20)))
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
