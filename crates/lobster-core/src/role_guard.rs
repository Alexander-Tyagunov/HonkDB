//! Protects the roles from a client that can change the schema but not the roles.
//!
//! The condition of a role reads fields. A new formula for a computed field, a new list of choices or
//! another time zone can change its result, and then a role shows records that the owner wanted to
//! hide. This part does not try to find out if a change shows more or less: each one needs the owner.

use std::sync::Arc;

use crate::add_fields::SOME_RULE;
use crate::conditions::is_same_type;
use crate::database::damaged_schema;
use crate::error::{ErrorCode, InputError};
use crate::query::{FormulaKind, Place, Resolved};
use crate::writer::Writer;
use crate::{Catalog, Field, Result};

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
        let rules = before.roles.iter().map(|role| Resolved::role(before, &role.rule));
        let mut rules = rules.collect::<std::result::Result<Vec<_>, _>>()?;
        rules.retain(Resolved::has_condition);
        if rules.is_empty() {
            return Ok(());
        }
        // A condition can compare a time with a day, with or without the name of a function.
        if before.zone != now.zone {
            return refuse("the time zone".to_owned());
        }
        for place in rules.iter().flat_map(Resolved::places) {
            if let Some(what) = changed(before, now, place)? {
                return refuse(what);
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

/// What a condition uses at this place, when it is not the same any more. A collection has its number
/// and a stored field its position, so another name alone changes nothing.
fn changed(before: &Catalog, now: &Catalog, place: Place) -> Result<Option<String>> {
    let number = match place {
        Place::State { .. } => return Ok(None),
        Place::Collection(c)
        | Place::LinkFrom(c, _)
        | Place::Id(c)
        | Place::Field(c, _)
        | Place::Computed(c, _) => c,
    };
    let old = before.numbered(number).ok_or_else(damaged_schema)?;
    let Some(new) = now.numbered(number) else {
        return Ok(Some(old.name.clone()));
    };
    match place {
        Place::State { .. } | Place::Collection(_) | Place::Id(_) => Ok(None),
        Place::Field(_, f) | Place::LinkFrom(_, f) => {
            let field = old.fields.get(f).ok_or_else(damaged_schema)?;
            let same = |new: &Field| is_same_type((before, &field.ty), (now, &new.ty));
            let is_kept = new.fields.get(f).is_some_and(same);
            Ok((!is_kept).then(|| format!("'{}' of {}", field.name, old.name)))
        }
        Place::Computed(_, i) => {
            let field = old.computed.get(i).ok_or_else(damaged_schema)?;
            let what = format!("'{}' of {}", field.name, old.name);
            let kind = FormulaKind::Calculation;
            let rule = Resolved::formula(before, old, kind, &field.expression)?;
            // The rule of the role has the name, and the list can have another order.
            let same = new.computed.iter().find(|other| other.name == field.name);
            let same = same.map(|other| Resolved::formula(now, new, kind, &other.expression));
            if !matches!(same, Some(Ok(other)) if rule.is_same(&other)) {
                return Ok(Some(what));
            }
            // An expression uses only stored fields, so this goes one step down.
            for place in rule.places() {
                if let Some(what) = changed(before, now, place)? {
                    return Ok(Some(what));
                }
            }
            Ok(None)
        }
    }
}
