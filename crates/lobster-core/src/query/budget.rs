//! The limits of a query: its time and its memory.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::QueryOptions;
use crate::Result;
use crate::error::{ErrorCode, InputError};

/// The work of a query, with its limits. The planner and the executor share it.
pub(crate) struct Work {
    pub(crate) scanned: u64,
    pub(super) budget: Budget,
}

impl Work {
    pub(crate) fn new(options: &QueryOptions) -> Self {
        Self { scanned: 0, budget: Budget::new(options) }
    }
}

/// The time when some work must end, or no limit.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Deadline(Option<(Instant, Duration)>);

impl Deadline {
    pub(crate) const NONE: Self = Self(None);

    /// A limit past the end of the clock is no limit.
    pub(crate) fn within(limit: Option<Duration>) -> Self {
        Self(limit.and_then(|limit| Some((Instant::now().checked_add(limit)?, limit))))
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
    cancel: Option<Arc<AtomicBool>>,
    steps: u32,
}

impl Budget {
    pub(super) fn new(options: &QueryOptions) -> Self {
        let deadline = Deadline::within(options.timeout);
        let (max_memory, cancel) = (options.max_memory, options.cancel.clone());
        Self { memory: max_memory, max_memory, deadline, cancel, steps: 0 }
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
