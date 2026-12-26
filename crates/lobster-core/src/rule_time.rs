//! The time for the rules of a change: checks, computed fields, defaults and roles.
//!
//! A rule can have a pattern, and a long text can need much time for it. A server gives a limit,
//! because all other writers wait for a change.

use std::cell::Cell;
use std::time::{Duration, Instant};

use crate::error::{ErrorCode, InputError};
use crate::query::Deadline;
use crate::writer::Writer;
use crate::{Error, Result};

/// The time that the rules of a change used, and its limit.
#[derive(Debug, Default)]
pub(crate) struct RuleTime {
    limit: Option<Duration>,
    used: Cell<Duration>,
}

impl RuleTime {
    pub(crate) fn new(limit: Option<Duration>) -> Self {
        Self { limit, used: Cell::default() }
    }

    /// Runs a part of the rules `of` something, which must stop at the time that it gets.
    pub(crate) fn run<T>(&self, of: &str, work: impl FnOnce(Deadline) -> Result<T>) -> Result<T> {
        let Self { limit: Some(limit), used } = self else { return work(Deadline::NONE) };
        let too_slow = || {
            InputError::new(format!("the rules of {of} need more than {limit:?}"))
                .code(ErrorCode::QueryTimeout)
                .hint("use simpler patterns, shorter texts or fewer changes at once")
        };
        let left = limit.checked_sub(used.get()).ok_or_else(too_slow)?;
        let start = Instant::now();
        let result = work(Deadline::within(Some(left)));
        used.set(used.get().saturating_add(start.elapsed()));
        result.map_err(|error| if Self::is_over(&error) { too_slow().into() } else { error })
    }

    /// Returns `true` for the error of a work that had no more time.
    pub(crate) fn is_over(error: &Error) -> bool {
        matches!(error, Error::Input(error) if error.code == ErrorCode::QueryTimeout)
    }
}

impl Writer<'_> {
    /// Lets the checks, computed fields, defaults and roles of this change together use at most this
    /// time. A new check reads all records of its collection, and that time counts too. The default
    /// is no limit, so a program that takes changes from others must set one.
    pub fn limit_rules(&mut self, time: Duration) {
        self.change.rule_time.limit = Some(time);
    }

    /// Runs a part of the rules, which must stop at the time that it gets.
    pub(crate) fn in_time<T>(&self, work: impl FnOnce(Deadline) -> Result<T>) -> Result<T> {
        self.change.rule_time.run("this change", work)
    }
}
