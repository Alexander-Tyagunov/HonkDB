//! Protects the roles from a client that can change the schema but not the roles.
//!
//! The condition of a role reads fields. A new formula for a computed field, a new list of choices or
//! another time zone can change its result, and then a role shows records that the owner wanted to
//! hide. This part does not try to find out if a change shows more or less: each one needs the owner.

use std::collections::BTreeSet;

use crate::add_fields::SOME_RULE;
use crate::conditions::is_same_type;
use crate::database::damaged_schema;
use crate::error::{ErrorCode, InputError};
use crate::query::{FormulaKind, Place, Resolved};
use crate::writer::Writer;
use crate::{Catalog, Collection, Error, Field, Result, Role};

impl Writer<'_> {
    /// Refuses each change of the schema that can change what a role shows, until the end of this
    /// change. Use it for a client that is not the owner.
    pub fn keep_roles(&mut self) {
        // The first call has the state that the owner made.
        self.change.guarded.get_or_insert_with(|| Box::new(self.catalog.clone()));
    }

    /// Returns `true` when the rule of the role works with this schema. The patterns in it need time to
    /// build.
    pub(crate) fn role_works(&self, catalog: &Catalog, role: &Role) -> Result<bool> {
        self.in_time(|_| Ok(catalog.role_works(role)))
    }

    pub(crate) fn check_roles_are_kept(&self) -> Result<()> {
        let Some(before) = self.change.guarded.as_deref() else { return Ok(()) };
        if !self.change.schema {
            return Ok(());
        }
        self.check_broken_roles()?;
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
        // A role that does not work shows nothing. While there is one, `check_broken` is stricter.
        let mut rules = Vec::new();
        for role in &before.roles {
            if self.role_works(before, role)? {
                rules.push(Resolved::role(before, &role.rule)?);
            }
        }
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

    /// Refuses a change of the schema after which a rule of a role does not work any more, or the same
    /// rule means another collection or another field, also for the owner. A role with a new rule is
    /// what the owner wants, and one that did not work before can stay as it is.
    pub(crate) fn check_places_of_roles(&mut self) -> Result<()> {
        if !self.change.schema {
            return Ok(());
        }
        let (before, now) = (&self.checked_schema, &self.catalog);
        for role in &now.roles {
            let is_old = before.roles.contains(role);
            if is_old && !self.role_works(before, role)? {
                // For another client than the owner.
                self.check_broken(now)?;
                continue;
            }
            self.in_time(|_| now.check_role(role).map_err(|error| self.hide_role(error)))?;
            if !is_old {
                continue;
            }
            let read = |catalog| Resolved::role(catalog, &role.rule);
            let is_same = match (read(before), read(now)) {
                // Another expression of a computed field is in `changed_since_check`, and only the
                // owner can write it, see `check_roles_are_kept`.
                (Ok(old), Ok(new)) => old.is_same_in(before, &new, now),
                (Err(error), _) | (_, Err(error)) => return Err(self.hide_role(error)),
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
        let changed = self.changed_since_check()?;
        self.change.changed_roles.extend(changed);
        self.note_checked_schema()
    }

    /// Refuses the change so far when a role does not work and the client is not the owner, see
    /// [`Writer::check_places_of_roles`]. That one runs at the end. Call this before an answer or
    /// another error that depends on the roles.
    pub fn check_broken_roles(&self) -> Result<()> {
        // Most writes change only records, and need no look at the rules.
        if self.is_owner() || !self.change.schema {
            return Ok(());
        }
        let before = &self.checked_schema;
        for role in &before.roles {
            if !self.role_works(before, role)? {
                return self.check_broken(&self.catalog);
            }
        }
        Ok(())
    }

    /// While a role does not work, only the owner can change what a rule of a role can use. A new name
    /// can be the one that this role needs, and then its clients would see records without a decision
    /// of the owner. An error only for the right name would tell a client what the rule says, so all
    /// names get this one.
    pub(crate) fn check_broken(&self, now: &Catalog) -> Result<()> {
        if self.is_owner() || is_same_for_roles(&self.checked_schema, now) {
            return Ok(());
        }
        let error = format!("only the owner can do this change while {SOME_RULE} does not work");
        Err(InputError::new(error)
            .code(ErrorCode::OwnerOnly)
            .hint("the owner can correct or remove the rule first: lobster check shows it")
            .into())
    }

    /// The error for a role that does not work after this change. Only the owner sees the names in it.
    fn hide_role(&self, error: InputError) -> Error {
        if self.is_owner() {
            return error.into();
        }
        InputError::new(format!("{SOME_RULE} does not work with this change"))
            .code(ErrorCode::NotAllowed)
            .hint("the owner can see the rule, and change it in the same request")
            .into()
    }

    /// The roles whose clients can see other records or fields after this change, although the owner did
    /// not write a new rule: a condition uses a computed field, a list of choices or the time zone, and
    /// this is another one now. Also the roles of [`Writer::roles_changed`].
    ///
    /// Only the owner may see the names. For all others, the list is empty.
    pub fn changed_roles(&self) -> Result<Vec<String>> {
        let mut names = self.change.changed_roles.clone();
        names.extend(self.changed_since_check()?);
        names.extend(self.roles_changed()?.into_iter().map(|role| role.name));
        // A later change of the same request can remove a role.
        names.retain(|name| self.catalog.roles.iter().any(|role| role.name == *name));
        Ok(names.into_iter().collect())
    }

    fn changed_since_check(&self) -> Result<BTreeSet<String>> {
        let (before, now) = (&self.checked_schema, &self.catalog);
        let mut names = BTreeSet::new();
        if !self.change.schema || !self.is_owner() || self.change.limits.is_some() {
            return Ok(names);
        }
        for role in &now.roles {
            let Some(old) = before.roles.iter().find(|old| old.name == role.name) else { continue };
            if self.role_works(before, old)? && shows_other(before, now, old)? {
                names.insert(role.name.clone());
            }
        }
        Ok(names)
    }
}

/// Returns `true` when both schemas are the same in all that the rule of a role can use: the names, the
/// types with their choices, the computed fields and the time zone. An index or a check is not in it.
fn is_same_for_roles(before: &Catalog, now: &Catalog) -> bool {
    let is_same = |old: &Collection, new: &Collection| {
        let mut fields = old.fields.iter().zip(&new.fields);
        old.number == new.number
            && old.name == new.name
            && old.computed == new.computed
            && old.fields.len() == new.fields.len()
            && fields.all(|(old, new)| old.name == new.name && old.ty == new.ty)
    };
    let mut collections = before.collections.iter().zip(&now.collections);
    before.zone == now.zone
        && before.collections.len() == now.collections.len()
        && collections.all(|(old, new)| is_same(old, new))
}

/// Returns `true` when the condition of a role uses something that is not the same any more.
fn shows_other(before: &Catalog, now: &Catalog, role: &Role) -> Result<bool> {
    let rule = Resolved::role(before, &role.rule)?;
    if !rule.has_condition() {
        return Ok(false);
    }
    if before.zone != now.zone {
        return Ok(true);
    }
    for place in rule.places() {
        if changed(before, now, place)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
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
