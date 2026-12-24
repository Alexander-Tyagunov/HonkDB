//! The patterns in the rules of a schema.

use lobster_store::Feature;

use crate::error::InputError;
use crate::query::count_patterns;
use crate::writer::Writer;
use crate::{Catalog, Collection, Result};

/// The most patterns in all rules of a collection, and in a role. A change builds them again.
const MAX_PATTERNS: usize = 20;

fn within(count: usize, name: &str) -> std::result::Result<(), InputError> {
    if count <= MAX_PATTERNS {
        return Ok(());
    }
    Err(InputError::new(format!("the rules of {name} can have at most {MAX_PATTERNS} patterns"))
        .hint("join patterns with |, as in \"DE.*|FR.*\""))
}

impl Collection {
    fn patterns(&self) -> usize {
        let checks = self.checks.iter().map(|check| &check.condition);
        let computed = self.computed.iter().map(|field| &field.expression);
        let defaults = self.fields.iter().filter_map(|field| field.default_expression.as_ref());
        let triggers = self.triggers.iter().map(|trigger| &trigger.rule);
        let all = checks.chain(computed).chain(defaults).chain(triggers);
        all.map(|text| count_patterns(text)).sum()
    }

    /// Fails when the rules of the collection have too many patterns.
    pub(crate) fn check_patterns(&self) -> std::result::Result<(), InputError> {
        within(self.patterns(), &self.name)
    }
}

impl Catalog {
    /// Fails when a collection or a role has too many patterns.
    pub(crate) fn check_patterns(&self) -> std::result::Result<(), InputError> {
        self.collections.iter().try_for_each(Collection::check_patterns)?;
        let mut roles = self.roles.iter();
        roles.try_for_each(|role| within(count_patterns(&role.rule), &role.name))
    }

    fn has_patterns(&self) -> bool {
        self.collections.iter().any(|collection| collection.patterns() > 0)
            || self.roles.iter().any(|role| count_patterns(&role.rule) > 0)
            || self.schedules.iter().any(|schedule| count_patterns(&schedule.rule) > 0)
    }
}

impl Writer<'_> {
    /// Makes older programs refuse the file, because they cannot read a rule with a pattern.
    pub(crate) fn use_patterns(&mut self) -> Result<()> {
        if self.catalog.has_patterns() {
            self.txn.use_feature(Feature::Patterns)?;
        }
        Ok(())
    }
}
