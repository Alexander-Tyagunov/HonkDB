//! The limits of a query: its time and its memory.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::QueryOptions;
use crate::Result;
use crate::error::{ErrorCode, InputError};

/// The most bytes that patterns read between two looks at the clock. One text can be longer.
const UNWATCHED: usize = 4 << 10;

/// The work of a query, with its limits. The planner and the executor share it.
pub(crate) struct Work {
    pub(crate) scanned: u64,
    pub(super) budget: Budget,
}

impl Work {
    pub(super) fn new(budget: Budget) -> Self {
        Self { scanned: 0, budget }
    }
}

/// The time when some work must end, or no limit.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Deadline(Option<(Instant, Duration)>);

impl Deadline {
    pub(crate) const NONE: Self = Self(None);

    /// The limit to read one record outside of a query, with the patterns of a role and of the
    /// computed fields.
    pub(crate) fn for_one_record() -> Self {
        Self::within(Some(Duration::from_secs(10)))
    }

    /// A limit past the end of the clock is no limit.
    pub(crate) fn within(limit: Option<Duration>) -> Self {
        Self::since(Instant::now(), limit)
    }

    /// A limit for work that started earlier.
    pub(crate) fn since(start: Instant, limit: Option<Duration>) -> Self {
        Self(limit.and_then(|limit| Some((start.checked_add(limit)?, limit))))
    }

    /// Fails with [`ErrorCode::QueryTimeout`] when the time is over.
    pub(crate) fn look(self) -> std::result::Result<(), InputError> {
        match self.0 {
            Some((at, limit)) if Instant::now() > at => {
                Err(InputError::new(format!("the query took more than {limit:?}"))
                    .code(ErrorCode::QueryTimeout)
                    .hint("filter on an indexed field, or read fewer records"))
            }
            _ => Ok(()),
        }
    }
}

/// Stops a query that uses too much time or memory.
#[derive(Clone)]
pub(super) struct Budget {
    /// The bytes that the query can still use.
    memory: usize,
    max_memory: usize,
    pub(super) deadline: Deadline,
    pub(super) cancel: Option<Arc<AtomicBool>>,
    steps: u32,
    /// The bytes that patterns can still read before the next look at the clock.
    unwatched: usize,
}

impl Budget {
    pub(super) fn new(options: &QueryOptions) -> Self {
        let deadline =
            Deadline::since(options.started.unwrap_or_else(Instant::now), options.timeout);
        let (max_memory, cancel) = (options.max_memory, options.cancel.clone());
        Self { memory: max_memory, max_memory, deadline, cancel, steps: 0, unwatched: 0 }
    }

    /// Counts one row. A look at the clock costs more than a row, so most calls skip it.
    pub(super) fn step(&mut self) -> Result<()> {
        self.steps = self.steps.wrapping_add(1);
        if self.steps.is_multiple_of(256) { self.look() } else { Ok(()) }
    }

    /// Looks at the clock, before work that can take longer than many rows.
    pub(super) fn look(&self) -> Result<()> {
        // The flag says only that nobody waits, so the order of other memory does not matter.
        if self.cancel.as_ref().is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
            return Err(InputError::new("the query was stopped").code(ErrorCode::Canceled).into());
        }
        Ok(self.deadline.look()?)
    }

    /// Counts a text that a pattern is going to read. The first one looks at the clock.
    pub(super) fn read(&mut self, bytes: usize) -> Result<()> {
        // A short text needs time too.
        let bytes = bytes.saturating_add(64);
        if self.unwatched < bytes {
            self.look()?;
            self.unwatched = UNWATCHED;
        }
        self.unwatched = self.unwatched.saturating_sub(bytes);
        Ok(())
    }

    /// Counts the memory that patterns can use.
    pub(super) fn take_patterns(&mut self, bytes: usize) -> Result<()> {
        self.memory = self.memory.checked_sub(bytes).ok_or_else(|| {
            InputError::new("the patterns of the query need too much memory")
                .code(ErrorCode::QueryTooLarge)
                .hint("use fewer patterns: join them with |, as in \"DE.*|FR.*\"")
        })?;
        Ok(())
    }

    pub(super) fn take(&mut self, bytes: usize) -> Result<()> {
        self.memory = self.memory.checked_sub(bytes).ok_or_else(|| {
            let limit = self.max_memory >> 20;
            InputError::new(format!("the query needs more than {limit} MiB of memory"))
                .code(ErrorCode::QueryTooLarge)
                .hint("use where or take, or select fewer fields")
        })?;
        Ok(())
    }

    pub(super) fn give_back(&mut self, bytes: usize) {
        self.memory = self.memory.saturating_add(bytes).min(self.max_memory);
    }
}
