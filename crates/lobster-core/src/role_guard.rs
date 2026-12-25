//! Protects the roles from a client that can change the schema but not the roles.
//!
//! The condition of a role reads fields. A new formula for a computed field, a new list of choices or
//! another time zone can change its result, and then a role shows records that the owner wanted to
//! hide. This part does not try to find out if a change shows more or less: each one needs the owner.

use std::collections::BTreeSet;
use std::sync::Arc;

use crate::add_fields::SOME_RULE;
use crate::error::{ErrorCode, InputError};
use crate::query::{Resolved, Token, tokenize};
use crate::writer::Writer;
use crate::{Catalog, Collection, Result};

impl Writer<'_> {
    /// Refuses each change of the schema that can change what a role shows, until the end of this
    /// change. Use it for a client that is not the owner.
    pub fn keep_roles(&mut self) {
        // The first call has the state that the owner made.
        self.change.guarded.get_or_insert_with(|| Box::new(self.catalog.clone()));
    }

    pub(crate) fn check_roles_are_kept(&self) -> Result<()> {
        let Some(before) = self.change.guarded.as_deref() else { return Ok(()) };
        if !self.change.schema {
            return Ok(());
        }
        let refuse = |what: String| {
            Err(InputError::new(format!("only the owner can change {what}"))
                .code(ErrorCode::NotAllowed)
                .hint("a role uses it to decide which records it shows")
                .into())
        };
        let now = &self.catalog;
        if before.roles != now.roles {
            return refuse("the roles".to_owned());
        }
        let words = words_of_conditions(before)?;
        if words.is_empty() {
            return Ok(());
        }
        // A condition can compare a time with a day, with or without the name of a function.
        if before.zone != now.zone {
            return refuse("the time zone".to_owned());
        }
        for old in &before.collections {
            // The number, because another collection can have the name now.
            let Some(new) = now.collections.iter().find(|new| new.number == old.number) else {
                return refuse(old.name.clone());
            };
            if let Some(name) = changed(old, new, &words)? {
                return refuse(format!("'{name}' of {}", old.name));
            }
        }
        Ok(())
    }

    /// Refuses a change of the schema after which the same rule of a role means another collection or
    /// another field, also for the owner. A role with a new rule is what the owner wants.
    pub(crate) fn check_places_of_roles(&mut self) -> Result<()> {
        if !self.change.schema {
            return Ok(());
        }
        let (before, now) = (&self.checked_schema, &self.catalog);
        for role in &now.roles {
            if !before.roles.contains(role) {
                continue;
            }
            let read = |catalog| {
                Resolved::role(catalog, &role.rule)
                    .map_err(|error| error.in_rule(format!("the role '{}'", role.name)))
            };
            let is_same = match (read(before), read(now)) {
                (Ok(old), Ok(new)) => old.is_same(&new),
                (Err(error), _) | (_, Err(error)) => return Err(self.hide_rule(error.into())),
            };
            if !is_same {
                let what = match self.is_owner() {
                    true => format!("the role '{}'", role.name),
                    false => SOME_RULE.to_owned(),
                };
                let error = format!("{what} would mean another field or collection");
                return Err(InputError::new(error)
                    .code(ErrorCode::NotAllowed)
                    .hint("the owner can change the rule of the role in the same request")
                    .into());
            }
        }
        self.checked_schema = Arc::new(self.catalog.clone());
        Ok(())
    }
}

/// All words in the rules of the roles that have a condition. It is empty when no role has one.
fn words_of_conditions(catalog: &Catalog) -> Result<BTreeSet<String>> {
    let mut all = BTreeSet::new();
    for role in &catalog.roles {
        let words = words(&role.rule)?;
        if words.iter().any(|word| word.eq_ignore_ascii_case("where")) {
            all.extend(words);
        }
    }
    Ok(all)
}

fn words(text: &str) -> Result<BTreeSet<String>> {
    let words = tokenize(text)?.into_iter().filter_map(|(token, _)| match token {
        Token::Word(word) => Some(word),
        _ => None,
    });
    Ok(words.collect())
}

/// The first field that a condition can use and that is not the same any more. A field with the name
/// of any word in a rule counts, so this refuses too much rather than too little.
fn changed(
    old: &Collection,
    new: &Collection,
    words_of_rules: &BTreeSet<String>,
) -> Result<Option<String>> {
    let mut used = words_of_rules.clone();
    for field in old.computed.iter().filter(|field| words_of_rules.contains(&field.name)) {
        if !new.computed.contains(field) {
            return Ok(Some(field.name.clone()));
        }
        used.extend(words(&field.expression)?);
    }
    let has_other_type = |(i, field): &(usize, &crate::Field)| {
        let same = |other: &crate::Field| other.name == field.name && other.ty == field.ty;
        used.contains(&field.name) && !new.fields.get(*i).is_some_and(same)
    };
    let field = old.fields.iter().enumerate().find(has_other_type);
    Ok(field.map(|(_, field)| field.name.clone()))
}
