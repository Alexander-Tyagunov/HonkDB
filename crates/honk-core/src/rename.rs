//! Gives a field or a collection another name.
//!
//! Records and indexes use numbers and positions, so they stay as they are. The names are in the types
//! of links, in the unique groups and in the texts of the saved rules. This part writes each text again
//! and makes sure that it means the same as before. Otherwise nothing changes.

use crate::add_fields::SOME_RULE;
use crate::catalog::validate_new_name;
use crate::conditions::MAX_TEXT;
use crate::error::{ErrorCode, InputError};
use crate::memory::check_free;
use crate::query::{FormulaKind, Resolved};
use crate::triggers::MAX_RULE;
use crate::{Catalog, Error, Result, Type, Writer};

type Input<T> = std::result::Result<T, InputError>;

/// The most renames in one change. Each one reads all rules of the schema.
const MAX_RENAMES: usize = 100;

/// What [`Writer::rename_field`] or [`Writer::rename_collection`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Renamed {
    /// The collection of the field, or the old name of the collection.
    pub collection: String,
    /// The old name of the field, or `None` for a collection.
    pub field: Option<String>,
    /// The new name.
    pub to: String,
    /// The rules and the unique groups with a new text, for example `the trigger 'paid' of orders`. It
    /// is empty for a client that is not the owner.
    pub rules: Vec<String>,
    /// How many of them there are.
    pub rule_count: usize,
    /// The roles that do not work and keep their text, so a name in it can be the old one. It is empty
    /// for a client that is not the owner.
    pub roles_not_changed: Vec<String>,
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
        self.check_count()?;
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

        let mut renamed = Renamed::new(collection, Some(field), to);
        let mut after = self.catalog.clone();
        let new = &mut after.collections[c];
        match target {
            Target::Computed(i) => to.clone_into(&mut new.computed[i].name),
            Target::Stored(f) => {
                to.clone_into(&mut new.fields[f].name);
                for group in &mut new.together {
                    let before = group.to_string();
                    if let Some(name) = group.fields.iter_mut().find(|name| *name == field) {
                        to.clone_into(name);
                        self.note_rule(&mut renamed, format!("{before} of {collection}"))?;
                    }
                }
            }
        }
        renamed.is_first = after.retire(Some(c), field, Some(to), self.is_owner())?;
        self.save_names(after, renamed)
    }

    /// Gives a collection another name. All links to it and all saved rules keep their meaning. The
    /// rest is as in [`Writer::rename_field`].
    pub fn rename_collection(&mut self, collection: &str, to: &str) -> Result<Renamed> {
        self.refuse_role("rename a collection")?;
        self.check_count()?;
        let c = self.catalog.position(collection)?;
        if self.catalog.collections[c].memory && !self.is_owner() {
            let error = InputError::new("only the owner can rename the memory");
            return Err(error.code(ErrorCode::OwnerOnly).into());
        }
        check_other(collection, to)?;
        if !self.catalog.collections[c].memory {
            check_free(to)?;
        }
        validate_new_name(to)?;
        self.check_new_collection(to, Some(collection))?;

        let mut after = self.catalog.clone();
        to.clone_into(&mut after.collections[c].name);
        let links = self.catalog.links_to(collection);
        for &(from, f) in &links {
            after.collections[from].fields[f].ty = Type::Link(to.to_owned());
        }
        let mut renamed = Renamed::new(collection, None, to);
        renamed.links = links.len();
        renamed.is_first = after.retire(None, collection, Some(to), self.is_owner())?;
        let renamed = self.save_names(after, renamed)?;
        self.change.triggers.rename(collection, to);
        Ok(renamed)
    }

    fn check_count(&self) -> Input<()> {
        if self.change.renamed.len() < MAX_RENAMES {
            return Ok(());
        }
        Err(InputError::new(format!("one request can have at most {MAX_RENAMES} renames"))
            .code(ErrorCode::TooManyRenames)
            .hint("send the others in another request"))
    }

    /// Notes a rule with a new text. The texts stay in the memory until the end of the request.
    fn note_rule(&self, renamed: &mut Renamed, what: String) -> Result<()> {
        renamed.rule_count += 1;
        if self.is_owner() {
            self.hold(what.len() + size_of::<String>())?;
            renamed.rules.push(what);
        }
        Ok(())
    }

    /// Writes the new names into all rules, and then uses the new schema. `after` has the new names
    /// and the old texts.
    fn save_names(&mut self, after: Catalog, mut renamed: Renamed) -> Result<Renamed> {
        // An earlier change of this request must not hide behind the new names.
        self.check_places_of_roles()?;
        after.check_memory()?;
        let after = self.with_new_rules(after, &mut renamed)?;
        self.use_changed_schema()?;
        self.catalog = after;
        // Each role that worked has the same places as before, see `rewritten`. A new name can be the
        // one that another role needs.
        self.note_checked_schema()?;
        let Renamed { collection, field, to, .. } = &renamed;
        let line = match field {
            Some(field) => format!("renamed {collection}.{field} to {collection}.{to}"),
            None => format!("renamed {collection} to {to}"),
        };
        self.hold(line.len() + size_of::<Renamed>())?;
        self.change.renamed.push(line);
        self.change_schema();
        Ok(renamed)
    }

    /// Notes each rule with a new text in `changed`.
    fn with_new_rules(&self, mut after: Catalog, changed: &mut Renamed) -> Result<Catalog> {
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
            if !self.role_works(before, one)? {
                // Its names mean nothing, so its text stays. The owner must write this rule again, and
                // learns it here. With a name that the rule needs, it works again: then it is in
                // `roles_changed`.
                self.check_broken(&after)?;
                if self.is_owner() && !self.role_works(&after, one)? {
                    self.hold(one.name.len() + size_of::<String>())?;
                    changed.roles_not_changed.push(one.name.clone());
                }
                continue;
            }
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
        changed: &mut Renamed,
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
        self.note_rule(changed, rule.what)?;
        Ok(Some(new))
    }
}

impl Renamed {
    fn new(collection: &str, field: Option<&str>, to: &str) -> Self {
        Self {
            collection: collection.to_owned(),
            field: field.map(str::to_owned),
            to: to.to_owned(),
            rules: Vec::new(),
            rule_count: 0,
            roles_not_changed: Vec::new(),
            links: 0,
            is_first: false,
        }
    }
}

fn check_other(old: &str, new: &str) -> Input<()> {
    if old == new {
        let error = format!("the name is '{new}' already");
        return Err(InputError::new(error).code(ErrorCode::SameName));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::Database;
    use crate::test_dir::TestDir;

    /// Each operation refuses such a schema. This is for a fault in one of them.
    #[test]
    fn a_schema_that_nobody_could_open_is_never_saved() {
        let dir = TestDir::new("schema-refused");
        let db = Database::create(dir.join("db")).unwrap();
        db.change(|w| {
            w.create_collection("a", Vec::new())?;
            w.create_collection("b", Vec::new())
        })
        .unwrap();
        let result = db.change(|w| {
            w.catalog.collections[1].name = "a".into();
            w.change_schema();
            Ok(())
        });
        assert!(result.unwrap_err().to_string().contains("two collections are the same"));
        db.check().unwrap();
        assert!(db.read().unwrap().catalog().collection("b").is_ok());
    }
}
