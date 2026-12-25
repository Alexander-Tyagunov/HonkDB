//! Gives a field or a collection another name.
//!
//! Records and indexes use numbers and positions, so they stay as they are. The names are in the types
//! of links, in the unique groups and in the texts of the saved rules. This part writes each text again
//! and makes sure that it means the same as before. Otherwise nothing changes.

use std::sync::Arc;

use crate::add_fields::SOME_RULE;
use crate::catalog::validate_new_name;
use crate::conditions::MAX_TEXT;
use crate::error::{ErrorCode, InputError};
use crate::query::{FormulaKind, Resolved};
use crate::triggers::MAX_RULE;
use crate::{Catalog, Error, Result, Type, Writer};

type Input<T> = std::result::Result<T, InputError>;

/// What [`Writer::rename_field`] or [`Writer::rename_collection`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Renamed {
    /// The collection of the field, or the old name of the collection.
    pub collection: String,
    /// The old name of the field, or `None` for a collection.
    pub field: Option<String>,
    /// The new name.
    pub to: String,
    /// The rules and the unique groups with a new text, for example `the trigger 'paid' of orders`.
    /// Only the owner may see them.
    pub rules: Vec<String>,
    /// How many link fields have the new name of their collection.
    pub links: usize,
    /// It is the first rename in the file, so older programs cannot open the file any more.
    pub is_first: bool,
}

/// A saved text with names.
struct Rule<'r> {
    text: &'r str,
    /// The most bytes of the text.
    max: usize,
    /// Only the owner can change it.
    is_of_owner: bool,
    /// The name of the rule in an error for the owner.
    what: String,
}

/// The position of a field in its list.
enum Target {
    Stored(usize),
    Computed(usize),
}

impl Writer<'_> {
    /// Gives a stored or a computed field another name. All saved rules keep their meaning.
    ///
    /// The old name stays in a list of the file, see [`Writer::reuse_names`]. After the first rename in
    /// a file, older programs cannot open it.
    pub fn rename_field(&mut self, collection: &str, field: &str, to: &str) -> Result<Renamed> {
        self.refuse_role("rename a field")?;
        let c = self.catalog.position(collection)?;
        let old = &self.catalog.collections[c];
        let target = match old.computed.iter().position(|one| one.name == field) {
            Some(i) => Target::Computed(i),
            None => Target::Stored(old.field(field)?),
        };
        check_other(field, to)?;
        match &target {
            Target::Stored(f) => old.fields[*f].check_new_name(to)?,
            Target::Computed(_) => validate_new_name(to)?,
        }
        let mut names = old.fields.iter().map(|field| &field.name);
        if names.any(|name| name == to) || old.computed.iter().any(|one| one.name == to) {
            let error = format!("{collection} has a field '{to}' already");
            return Err(InputError::new(error).into());
        }
        self.check_not_retired(Some(c), to, Some(field))?;

        let mut after = self.catalog.clone();
        let new = &mut after.collections[c];
        let mut rules = Vec::new();
        match target {
            Target::Computed(i) => to.clone_into(&mut new.computed[i].name),
            Target::Stored(f) => {
                to.clone_into(&mut new.fields[f].name);
                for group in &mut new.together {
                    let before = group.to_string();
                    if let Some(name) = group.fields.iter_mut().find(|name| *name == field) {
                        to.clone_into(name);
                        rules.push(format!("{before} of {collection}"));
                    }
                }
            }
        }
        let is_first = after.retire(Some(c), field, to)?;
        self.save_names(
            after,
            Renamed {
                collection: collection.to_owned(),
                field: Some(field.to_owned()),
                to: to.to_owned(),
                rules,
                links: 0,
                is_first,
            },
        )
    }

    /// Gives a collection another name. All links to it and all saved rules keep their meaning. The
    /// rest is as in [`Writer::rename_field`].
    pub fn rename_collection(&mut self, collection: &str, to: &str) -> Result<Renamed> {
        self.refuse_role("rename a collection")?;
        let c = self.catalog.position(collection)?;
        check_other(collection, to)?;
        validate_new_name(to)?;
        if self.catalog.position(to).is_ok() {
            return Err(InputError::new(format!("collection '{to}' exists already")).into());
        }
        self.check_not_retired(None, to, Some(collection))?;

        let mut after = self.catalog.clone();
        to.clone_into(&mut after.collections[c].name);
        let links = self.catalog.links_to(collection);
        for &(from, f) in &links {
            after.collections[from].fields[f].ty = Type::Link(to.to_owned());
        }
        let is_first = after.retire(None, collection, to)?;
        let renamed = self.save_names(
            after,
            Renamed {
                collection: collection.to_owned(),
                field: None,
                to: to.to_owned(),
                rules: Vec::new(),
                links: links.len(),
                is_first,
            },
        )?;
        self.change.triggers.rename(collection, to);
        Ok(renamed)
    }

    /// Writes the new names into all rules, and then uses the new schema. `after` has the new names
    /// and the old texts.
    fn save_names(&mut self, after: Catalog, mut renamed: Renamed) -> Result<Renamed> {
        // An earlier change of this request must not hide behind the new names.
        self.check_places_of_roles()?;
        let after = self.with_new_rules(after, &mut renamed.rules)?;
        self.use_changed_schema()?;
        self.catalog = after;
        // Each role has the same places as before, see `rewritten`.
        self.checked_schema = Arc::new(self.catalog.clone());
        let Renamed { collection, field, to, .. } = &renamed;
        self.change.renamed.push(match field {
            Some(field) => format!("renamed {collection}.{field} to {collection}.{to}"),
            None => format!("renamed {collection} to {to}"),
        });
        self.change_schema();
        Ok(renamed)
    }

    /// Adds the name of each rule with a new text to `changed`.
    fn with_new_rules(&self, mut after: Catalog, changed: &mut Vec<String>) -> Result<Catalog> {
        let before = &self.catalog;
        // The other rules can use a computed field, and then they need its new expression.
        for (c, old) in before.collections.iter().enumerate() {
            for (i, one) in old.computed.iter().enumerate() {
                let rule = Rule {
                    text: &one.expression,
                    max: MAX_TEXT,
                    is_of_owner: false,
                    what: format!("the computed field '{}' of {}", one.name, old.name),
                };
                let kind = FormulaKind::Calculation;
                let new = self.rewritten(rule, &after, changed, |catalog, text| {
                    Resolved::formula(catalog, &catalog.collections[c], kind, text)
                })?;
                if let Some(new) = new {
                    after.collections[c].computed[i].expression = new;
                }
            }
        }
        for (c, old) in before.collections.iter().enumerate() {
            for (f, field) in old.fields.iter().enumerate() {
                let Some(text) = &field.default_expression else { continue };
                let rule = Rule {
                    text,
                    max: MAX_TEXT,
                    is_of_owner: false,
                    what: format!("the default of '{}' of {}", field.name, old.name),
                };
                let kind = FormulaKind::Calculation;
                let new = self.rewritten(rule, &after, changed, |catalog, text| {
                    Resolved::formula(catalog, &catalog.collections[c], kind, text)
                })?;
                if new.is_some() {
                    after.collections[c].fields[f].default_expression = new;
                }
            }
            for (i, one) in old.checks.iter().enumerate() {
                let rule = Rule {
                    text: &one.condition,
                    max: MAX_TEXT,
                    is_of_owner: false,
                    what: format!("the check '{}' of {}", one.condition, old.name),
                };
                let kind = FormulaKind::Check;
                let new = self.rewritten(rule, &after, changed, |catalog, text| {
                    Resolved::formula(catalog, &catalog.collections[c], kind, text)
                })?;
                if let Some(new) = new {
                    after.collections[c].checks[i].condition = new;
                }
            }
            for (i, one) in old.triggers.iter().enumerate() {
                let rule = Rule {
                    text: &one.rule,
                    max: MAX_RULE,
                    is_of_owner: true,
                    what: format!("the trigger '{}' of {}", one.name, old.name),
                };
                let new = self.rewritten(rule, &after, changed, |catalog, text| {
                    Resolved::trigger(catalog, &catalog.collections[c], text)
                })?;
                if let Some(new) = new {
                    after.collections[c].triggers[i].rule = new;
                }
            }
        }
        // The runs of an action belong to its name, so they stay.
        for (i, one) in before.schedules.iter().enumerate() {
            let what = format!("the scheduled action '{}'", one.name);
            let rule = Rule { text: &one.rule, max: MAX_RULE, is_of_owner: true, what };
            if let Some(new) = self.rewritten(rule, &after, changed, Resolved::schedule)? {
                after.schedules[i].rule = new;
            }
        }
        for (i, one) in before.roles.iter().enumerate() {
            let what = format!("the role '{}'", one.name);
            let rule = Rule { text: &one.rule, max: MAX_RULE, is_of_owner: true, what };
            if let Some(new) = self.rewritten(rule, &after, changed, Resolved::role)? {
                after.roles[i].rule = new;
            }
        }
        Ok(after)
    }

    /// The text of a rule with the names of `after`, or `None` when it stays the same. It fails when the
    /// new text would mean something else.
    fn rewritten(
        &self,
        rule: Rule<'_>,
        after: &Catalog,
        changed: &mut Vec<String>,
        read: impl Fn(&Catalog, &str) -> Input<Resolved>,
    ) -> Result<Option<String>> {
        // A request can rename many times, and each time reads all rules.
        self.change.work.step(rule.text.len())?;
        let is_owner = self.is_owner();
        let what = if is_owner { rule.what.as_str() } else { SOME_RULE };
        let refuse = |why: &str, hint: &str| -> Error {
            InputError::new(format!("the rename cannot change {what}: {why}")).hint(hint).into()
        };
        // The reason of an error can have the names in the rule.
        let wrong = |error: InputError| match is_owner {
            true => Error::from(error.in_rule(what)),
            false => refuse("it does not work with the new name", "the owner can see the rule"),
        };
        let old = read(&self.catalog, rule.text).map_err(wrong)?;
        let new = old.renamed(rule.text, after);
        let is_changed = new.as_ref().map_or(true, |new| new != rule.text);
        if is_changed && rule.is_of_owner && !is_owner {
            let error = format!("only the owner can do this rename, because it changes {what}");
            return Err(InputError::new(error).code(ErrorCode::OwnerOnly).into());
        }
        let new = new.map_err(wrong)?;
        if new.len() > rule.max {
            let why = format!("its text would have more than {} bytes", rule.max);
            return Err(refuse(&why, "use a shorter name, or make the rule shorter first"));
        }
        if !read(after, &new).is_ok_and(|new| old.is_same(&new)) {
            let hint = "the new name has another meaning in the rule. Use another name";
            return Err(refuse("it would mean something else", hint));
        }
        if !is_changed {
            return Ok(None);
        }
        changed.push(rule.what);
        Ok(Some(new))
    }
}

fn check_other(old: &str, new: &str) -> Input<()> {
    if old == new {
        let error = format!("the name is '{new}' already");
        return Err(InputError::new(error).code(ErrorCode::SameName));
    }
    Ok(())
}
