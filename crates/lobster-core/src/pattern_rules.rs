//! The patterns in the rules of a schema.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use lobster_store::Feature;

use crate::error::{ErrorCode, InputError};
use crate::query::count_patterns;
use crate::writer::Writer;
use crate::{Catalog, Collection, Result};

/// The most patterns in all rules of a collection, in a role, and in all scheduled actions. A change
/// builds them again.
const MAX_PATTERNS: usize = 20;
/// The most patterns in all rules of a database. Each opening and each new schema builds all of them.
const MAX_IN_FILE: usize = 500;
/// The end of the errors for too many patterns, also of the one for a single rule.
const TOO_MANY: &str = " patterns";
/// The most patterns that the rules of a change keep in memory. Each one can use 2 MiB. A role and a
/// collection always have space.
const MAX_IN_USE: usize = 2 * MAX_PATTERNS;

/// The number of patterns that the rules of a change keep in memory.
#[derive(Debug, Default)]
pub(crate) struct PatternsInUse(Arc<AtomicUsize>);

/// A place for some patterns. It is free again when this goes away.
#[derive(Debug, Default)]
pub(crate) struct Held {
    count: usize,
    all: Arc<AtomicUsize>,
}

impl Drop for Held {
    fn drop(&mut self) {
        // Only the thread of the writer changes the number.
        self.all.fetch_sub(self.count, Ordering::Relaxed);
    }
}

impl Held {
    pub(crate) fn is_empty(&self) -> bool {
        self.count == 0
    }
}

impl PatternsInUse {
    fn has_space(&self, more: usize) -> bool {
        self.0.load(Ordering::Relaxed) + more <= MAX_IN_USE
    }
}

fn within(count: usize, name: &str, most: usize) -> std::result::Result<(), InputError> {
    if count <= most {
        return Ok(());
    }
    Err(InputError::new(format!("the rules of {name} can have at most {most}{TOO_MANY}"))
        .hint("join patterns with |, as in \"DE.*|FR.*\""))
}

/// Returns `true` when a rule or a database has more patterns than this version permits.
pub(crate) fn has_too_many(error: &InputError) -> bool {
    error.message.ends_with(TOO_MANY)
}

impl Collection {
    fn patterns(&self) -> usize {
        self.patterns_of_values() + self.patterns_of_triggers()
    }

    /// The patterns in the checks, the computed fields and the defaults.
    pub(crate) fn patterns_of_values(&self) -> usize {
        let checks = self.checks.iter().map(|check| &check.condition);
        let computed = self.computed.iter().map(|field| &field.expression);
        let defaults = self.fields.iter().filter_map(|field| field.default_expression.as_ref());
        checks.chain(computed).chain(defaults).map(|text| count_patterns(text)).sum()
    }

    pub(crate) fn patterns_of_triggers(&self) -> usize {
        self.triggers.iter().map(|trigger| count_patterns(&trigger.rule)).sum()
    }

    /// Fails when the rules of the collection have too many patterns.
    pub(crate) fn check_patterns(&self) -> std::result::Result<(), InputError> {
        within(self.patterns(), &self.name, MAX_PATTERNS)
    }
}

impl Catalog {
    /// Fails when a collection, a role, the scheduled actions or all of them together have too many
    /// patterns.
    pub(crate) fn check_patterns(&self) -> std::result::Result<(), InputError> {
        self.collections.iter().try_for_each(Collection::check_patterns)?;
        let schedules = self.schedules.iter().map(|schedule| count_patterns(&schedule.rule)).sum();
        within(schedules, "the scheduled actions", MAX_PATTERNS)?;
        let mut all = self.collections.iter().map(Collection::patterns).sum::<usize>() + schedules;
        for role in &self.roles {
            let count = count_patterns(&role.rule);
            within(count, &role.name, MAX_PATTERNS)?;
            all += count;
        }
        within(all, "the database", MAX_IN_FILE)
    }

    fn has_patterns(&self) -> bool {
        self.collections.iter().any(|collection| collection.patterns() > 0)
            || self.roles.iter().any(|role| count_patterns(&role.rule) > 0)
            || self.schedules.iter().any(|schedule| count_patterns(&schedule.rule) > 0)
    }
}

impl Writer<'_> {
    /// Takes the place for some patterns before they are built. When there is none, the rules of the
    /// other collections go away: the next record that needs them builds them again.
    pub(crate) fn hold_patterns(&mut self, count: usize) -> Result<Held> {
        if count > 0 && !self.patterns.has_space(count) {
            self.formulas.retain(|_, formulas| !formulas.has_patterns());
            // The triggers that run now, a scheduled action and a role stay.
            if !self.patterns.has_space(count) {
                let error = format!(
                    "the rules of this change need more than {MAX_IN_USE} patterns at once"
                );
                return Err(InputError::new(error)
                    .code(ErrorCode::QueryTooLarge)
                    .hint("use fewer patterns in triggers that start each other")
                    .into());
            }
        }
        self.patterns.0.fetch_add(count, Ordering::Relaxed);
        Ok(Held { count, all: Arc::clone(&self.patterns.0) })
    }

    /// Makes older programs refuse the file, because they cannot read a rule with a pattern.
    pub(crate) fn use_patterns(&mut self) -> Result<()> {
        if self.catalog.has_patterns() {
            self.txn.use_feature(Feature::Patterns)?;
        }
        Ok(())
    }
}
