//! The limits of a query: its time and its memory.

use std::time::{Duration, Instant};

use super::QueryOptions;
use crate::Result;
use crate::error::InputError;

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

/// Stops a query that uses too much time or memory.
pub(super) struct Budget {
    /// The bytes that the query can still use.
    memory: usize,
    max_memory: usize,
    deadline: Option<(Instant, Duration)>,
    steps: u32,
}

impl Budget {
    pub(super) fn new(options: &QueryOptions) -> Self {
        // A timeout past the end of the clock is no timeout.
        let deadline = options.timeout.and_then(|t| Some((Instant::now().checked_add(t)?, t)));
        Self { memory: options.max_memory, max_memory: options.max_memory, deadline, steps: 0 }
    }

    /// Counts one row. A look at the clock costs more than a row, so most calls skip it.
    pub(super) fn step(&mut self) -> Result<()> {
        self.steps = self.steps.wrapping_add(1);
        match self.deadline {
            Some((at, limit)) if self.steps.is_multiple_of(256) && Instant::now() > at => {
                let error = InputError::new(format!("the query took more than {limit:?}"));
                Err(error.hint("filter on an indexed field, or read fewer records").into())
            }
            _ => Ok(()),
        }
    }

    pub(super) fn take(&mut self, bytes: usize) -> Result<()> {
        self.memory = self.memory.checked_sub(bytes).ok_or_else(|| {
            let limit = self.max_memory >> 20;
            InputError::new(format!("the query needs more than {limit} MiB of memory"))
                .hint("use where or take, or select fewer fields")
        })?;
        Ok(())
    }

    pub(super) fn give_back(&mut self, bytes: usize) {
        self.memory = self.memory.saturating_add(bytes).min(self.max_memory);
    }
}
