//! Conditions that each record of a collection must follow, such as `total >= 0`.

use std::fmt;
use std::sync::Arc;

use honk_store::{Direction, Feature};
use serde::{Deserialize, Serialize};

use crate::database::damaged_schema;
use crate::error::{ErrorCode, InputError};
use crate::pattern_rules::Held;
use crate::query::{Deadline, Formula, FormulaKind, Resolved};
use crate::record::Reader;
use crate::rule_time::RuleTime;
use crate::rules::{SHOWN, broken};
use crate::triggers::Ready;
use crate::writer::Writer;
use crate::{
    Catalog, Choices, Collection, Column, Field, Result, Type, Value, keys, write_json_text,
};

/// The most checks of a collection. Each write computes all of them.
const MAX_CHECKS: usize = 100;
/// The most bytes of an expression, and of a message.
pub(crate) const MAX_TEXT: usize = 1000;

/// A condition for each record of a collection.
///
/// It is HonkQuery, as after `where`, and uses only fields of the same record. It must be true:
/// a comparison with null is false, so `total >= 0` also refuses a record without a total.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    /// The condition, for example `total >= 0`.
    pub condition: String,
    /// The error for a person who writes a wrong record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// The text of a check in the schema: `check total >= 0 "the total cannot be negative"`.
impl fmt::Display for Check {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "check {}", self.condition)?;
        if let Some(message) = &self.message {
            let mut text = String::new();
            write_json_text(message, &mut text);
            write!(f, " {text}")?;
        }
        Ok(())
    }
}

/// The expressions of a collection, ready to compute.
pub(crate) struct Formulas {
    checks: Vec<Formula>,
    computed: Vec<(Formula, Column)>,
    /// The defaults that need the other fields of the record.
    pub(crate) defaults: Vec<(usize, Formula)>,
    pub(crate) triggers: Arc<ReadyTriggers>,
    held: Held,
}

/// They stay in memory while one of them runs, also when the other rules go away.
pub(crate) struct ReadyTriggers {
    pub(crate) all: Vec<Ready>,
    held: Held,
}

impl Formulas {
    pub(crate) fn has_patterns(&self) -> bool {
        !(self.held.is_empty() && self.triggers.held.is_empty())
    }
}

/// The schema has one line for each check and each computed field, and agents read it.
pub(crate) fn check_text(
    text: &str,
    what: impl Fn() -> String,
) -> std::result::Result<(), InputError> {
    if text.len() <= MAX_TEXT && !text.chars().any(char::is_control) {
        return Ok(());
    }
    Err(InputError::new(format!("the text of {} is wrong", what()))
        .hint(format!("use one line with at most {MAX_TEXT} bytes")))
}

impl Catalog {
    /// Checks the types in the conditions of a collection.
    pub(crate) fn conditions(
        &self,
        collection: &Collection,
    ) -> std::result::Result<Vec<Formula>, InputError> {
        let name = &collection.name;
        if collection.checks.len() > MAX_CHECKS {
            let error = format!("{name} can have at most {MAX_CHECKS} checks");
            return Err(InputError::new(error));
        }
        let one = |check: &Check| {
            let message = check.message.as_deref().unwrap_or_default();
            for text in [check.condition.as_str(), message] {
                check_text(text, || format!("a check of {name}"))?;
            }
            Formula::condition(self, collection, &check.condition).map_err(|error| {
                error.in_rule(format!("the check '{}' of {name}", check.condition))
            })
        };
        collection.checks.iter().map(one).collect()
    }
}

/// Returns `true` when each check and each computed field has the same value for the same record.
///
/// A formula uses the stored fields of its own record, their types, and the time zone, which is not a
/// part of a collection. A type has the choices, the currency and the target of a link. Formulas that
/// use another record do not exist, see `own_record` in `query/formula.rs`.
///
/// A name does not matter, but what it stands for does: a collection by its number, a field by its
/// position. When in doubt, the answer is `false`. The lists name each member that does not matter, so a
/// new one does not compile before somebody decides.
fn has_same_formulas(
    (before, old): (&Catalog, &Collection),
    (after, new): (&Catalog, &Collection),
) -> bool {
    let Collection {
        number,
        name: _,
        fields,
        checks,
        computed,
        // The groups and the triggers are only for writes.
        together: _,
        triggers: _,
        memory: _,
        // No formula can use an old name.
        retired: _,
        content: _,
    } = old;
    let mut pairs = fields.iter().zip(&new.fields);
    // New fields come after the old ones, and the same formulas cannot use them: an old formula names
    // only old fields.
    let has_same_fields = *number == new.number
        && fields.len() <= new.fields.len()
        && pairs.all(|(old, new)| is_same_field((before, old), (after, new)));
    if !has_same_fields || checks.len() != new.checks.len() || computed.len() != new.computed.len()
    {
        return false;
    }
    let has_same_names = fields.iter().zip(&new.fields).all(|(old, new)| old.name == new.name);
    if has_same_names && *checks == new.checks && *computed == new.computed {
        return true;
    }
    let is_same = |kind, a: &str, b: &str| {
        let a = Resolved::formula(before, old, kind, a);
        let b = Resolved::formula(after, new, kind, b);
        matches!((a, b), (Ok(a), Ok(b)) if a.is_same(&b))
    };
    // The name of a computed field is not a part of its value.
    checks.iter().zip(&new.checks).all(|(old, new)| {
        old.message == new.message && is_same(FormulaKind::Check, &old.condition, &new.condition)
    }) && computed
        .iter()
        .zip(&new.computed)
        .all(|(old, new)| is_same(FormulaKind::Calculation, &old.expression, &new.expression))
}

/// Returns `true` when both types have the same values with the same meaning. A link has the number of
/// its target here, because the name can change.
pub(crate) fn is_same_type(
    (before, old): (&Catalog, &Type),
    (after, new): (&Catalog, &Type),
) -> bool {
    let number = |catalog: &Catalog, name: &str| {
        catalog.collections.iter().find(|c| c.name == name).map(|c| c.number)
    };
    match (old, new) {
        (Type::Link(old), Type::Link(new)) => {
            let old = number(before, old);
            old.is_some() && old == number(after, new)
        }
        _ => old == new,
    }
}

fn is_same_field((before, old): (&Catalog, &Field), (after, new): (&Catalog, &Field)) -> bool {
    let Field {
        name: _,
        ty,
        auto,
        // An index has the same values, and these rules read the records themselves.
        indexed: _,
        required: _,
        unique: _,
        // Only for new records.
        default: _,
        default_expression: _,
    } = old;
    is_same_type((before, ty), (after, &new.ty)) && *auto == new.auto
}

/// Finds the first check that a record breaks.
pub(crate) fn broken_check<'c>(
    collection: &'c Collection,
    conditions: &[Formula],
    id: u64,
    values: &[Value<'_>],
    end: Deadline,
) -> Result<Option<&'c Check>> {
    for (check, condition) in collection.checks.iter().zip(conditions) {
        if !condition.is_true(id, values, end)? {
            return Ok(Some(check));
        }
    }
    Ok(None)
}

impl Writer<'_> {
    /// Replaces the checks of a collection. The commit fails when a record breaks one of them.
    pub fn set_checks(&mut self, collection: &str, checks: Vec<Check>) -> Result<()> {
        let c = self.catalog.position(collection)?;
        let new = Collection { checks, ..self.catalog.collections[c].clone() };
        new.check_patterns()?;
        self.in_time(|_| Ok(self.catalog.conditions(&new)?))?;
        if new == self.catalog.collections[c] {
            return Ok(());
        }
        self.catalog.collections[c] = new;
        self.change_schema();
        self.use_rules(c)
    }

    /// Makes the commit write the schema. Call it after each change of the catalog, and before the next
    /// write of a record.
    pub(crate) fn change_schema(&mut self) {
        self.schema_changed = true;
        self.must_check_all = true;
        self.note_schema();
        // A condition has the positions of fields and choices.
        self.formulas.clear();
        self.note_formulas();
    }

    /// Notes the collections where a check or a computed field can have another value now for the same
    /// record. It compares all that a formula can use, so a new kind of schema change needs nothing here.
    fn note_formulas(&mut self) {
        let last = Arc::make_mut(&mut self.last_schema);
        // A timestamp can have another day in another zone.
        let has_other_zone = last.zone != self.catalog.zone;
        if has_other_zone {
            last.zone.clone_from(&self.catalog.zone);
        }
        // All comparisons come before the first change of `last`, because a link names another collection.
        let before = &*last;
        for (c, new) in self.catalog.collections.iter().enumerate() {
            let old = before.collections.get(c);
            let is_same =
                old.is_some_and(|old| has_same_formulas((before, old), (&self.catalog, new)));
            if !is_same || has_other_zone {
                // It stays in the list, also when a later change takes this one back: the records
                // between them followed other checks.
                self.must_read.insert(c);
            }
        }
        last.collections.clone_from(&self.catalog.collections);
    }

    pub(crate) fn load_formulas(&mut self, c: usize) -> Result<()> {
        if !self.formulas.contains_key(&c) {
            let collection = &self.catalog.collections[c];
            let of_triggers = collection.patterns_of_triggers();
            let held = self.hold_patterns(collection.patterns_of_values())?;
            let held_by_triggers = self.hold_patterns(of_triggers)?;
            // A change can build the same rules many times, so this needs a limit too.
            let formulas = self.in_time(|_| {
                let collection = &self.catalog.collections[c];
                let all = self.catalog.triggers(collection)?;
                Ok(Formulas {
                    checks: self.catalog.conditions(collection)?,
                    computed: self.catalog.computed(collection)?,
                    defaults: self.catalog.default_formulas(collection)?,
                    triggers: Arc::new(ReadyTriggers { all, held: held_by_triggers }),
                    held,
                })
            })?;
            self.formulas.insert(c, formulas);
        }
        Ok(())
    }

    /// Makes sure that each query can compute the fields of the record.
    fn compute(&self, c: usize, id: u64, values: &[Value<'_>], end: Deadline) -> Result<()> {
        for (formula, column) in &self.formulas[&c].computed {
            formula.value(id, values, end).map_err(|error| {
                if RuleTime::is_over(&error) {
                    return error;
                }
                let (record, name) = (self.name_of(c, id), &column.name);
                InputError::new(format!("{record}, the computed field '{name}': {error}")).into()
            })?;
        }
        Ok(())
    }

    fn has_formulas(&self, c: usize) -> bool {
        let collection = &self.catalog.collections[c];
        !(collection.checks.is_empty() && collection.computed.is_empty())
    }

    /// Makes sure that a new or changed record follows the checks.
    pub(crate) fn check_conditions(
        &mut self,
        c: usize,
        id: u64,
        values: &[Value<'_>],
    ) -> Result<()> {
        if !self.has_formulas(c) {
            return Ok(());
        }
        self.load_formulas(c)?;
        let collection = &self.catalog.collections[c];
        let broken = self.in_time(|end| {
            self.compute(c, id, values, end)?;
            broken_check(collection, &self.formulas[&c].checks, id, values, end)
        })?;
        let Some(check) = broken else {
            return Ok(());
        };
        let message = match &check.message {
            Some(message) => format!("{message} (the check '{}')", check.condition),
            None => format!("the record breaks the check '{}'", check.condition),
        };
        let error =
            InputError::new(format!("{}: {message}", collection.name)).code(ErrorCode::CheckFailed);
        let has_empty = values.iter().any(Value::is_null);
        let hint = "if the field can be empty, the check needs: field = null or ...";
        Err(if has_empty { error.hint(hint) } else { error }.into())
    }

    /// After a change of the schema, looks at all formulas, and reads the records of the collections
    /// where one can have another value now. A new order of choices, for example, can change the
    /// result of a check.
    pub(crate) fn check_all_conditions(&mut self) -> Result<()> {
        if !std::mem::take(&mut self.must_check_all) {
            return Ok(());
        }
        // First, because each pattern needs time to build.
        self.catalog.check_patterns()?;
        let must_read = std::mem::take(&mut self.must_read);
        self.compile_all().map_err(|error| self.hide_rule(error))?;
        for c in must_read {
            // A formula uses only fields of its own record.
            if !self.has_formulas(c) {
                continue;
            }
            // The patterns of another collection can have taken their place.
            self.load_formulas(c)?;
            self.in_time(|end| self.check_records(c, end))?;
        }
        Ok(())
    }

    /// Checks the names and the types in all rules of the schema. [`Writer::check_places_of_roles`] looks
    /// at the roles.
    fn compile_all(&mut self) -> Result<()> {
        self.in_time(|_| Ok(self.catalog.plans().map(drop)?))?;
        for c in 0..self.catalog.collections.len() {
            // A field can have another type now.
            self.in_time(|_| {
                self.catalog.default_formulas(&self.catalog.collections[c])?;
                self.catalog.triggers(&self.catalog.collections[c])?;
                Ok(())
            })?;
            if self.has_formulas(c) {
                self.load_formulas(c)?;
            }
        }
        Ok(())
    }

    /// Fails when a record of the collection breaks a check, or when a computed field has no value.
    fn check_records(&self, c: usize, end: Deadline) -> Result<()> {
        let conditions = &self.formulas[&c].checks;
        let collection = &self.catalog.collections[c];
        let records = self.txn.tree(&collection.records_tree())?;
        let mut range = records.range(&[], None, Direction::Forward)?;
        let (mut count, mut ids, mut first) = (0, Vec::new(), None);
        for i in 0_u64.. {
            let Some(entry) = range.next_entry()? else { break };
            if i.is_multiple_of(256) {
                end.look()?;
            }
            let id = keys::id_of(entry.key()).ok_or_else(damaged_schema)?;
            let bytes = entry.value()?;
            self.change.work.step(bytes.len())?;
            let mut reader = Reader::new(&bytes, 0);
            let fields = collection.fields.iter();
            let values = fields.map(|field| Choices::decode(reader.value()?, &field.ty));
            let values = values.collect::<Result<Vec<_>>>()?;
            self.compute(c, id, &values, end)?;
            if let Some(check) = broken_check(collection, conditions, id, &values, end)? {
                count += 1;
                first = first.or(Some(check));
                if ids.len() < SHOWN {
                    ids.push(id);
                }
            }
        }
        if let Some(check) = first {
            let what = format!("of {} break the check '{}'", collection.name, check.condition);
            broken(count, &ids, &what)?;
        }
        Ok(())
    }

    /// Makes older programs refuse the file, because they would not follow the checks.
    pub(crate) fn use_checks(&mut self, c: usize) -> Result<()> {
        if !self.catalog.collections[c].checks.is_empty() {
            self.txn.use_feature(Feature::Checks)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Computed;

    /// Each difference that a formula could see needs a look at all records, also one that no function
    /// of the writer can make today.
    #[test]
    fn only_the_same_formulas_and_fields_need_no_new_look() {
        let fields = vec![Field::new("a", Type::Decimal), Field::new("b", Type::Decimal)];
        let check = Check { condition: "a > 0".into(), message: None };
        let twice = Computed { name: "twice".into(), expression: "a * 2".into() };
        let old = Collection {
            fields,
            checks: vec![check.clone()],
            computed: vec![twice.clone()],
            ..Collection::empty()
        };
        let before = Catalog { collections: vec![old.clone()], ..Catalog::default() };
        let with = |change: &dyn Fn(&mut Collection)| {
            let mut new = old.clone();
            change(&mut new);
            let after = Catalog { collections: vec![new.clone()], ..Catalog::default() };
            has_same_formulas((&before, &old), (&after, &new))
        };
        assert!(with(&|_| ()));
        // The formulas are the same, so they cannot use a field that came later.
        assert!(with(&|c| c.fields.push(Field::new("c", Type::Decimal))));
        assert!(!with(&|c| c.fields.insert(0, Field::new("c", Type::Decimal))));
        // Another name for the same place, also in the formulas.
        assert!(with(&|c| c.name = "other".into()));
        assert!(with(&|c| c.fields[1].name = "c".into()));
        assert!(with(&|c| c.computed[0].name = "double".into()));
        assert!(with(&|c| {
            c.fields[0].name = "c".into();
            c.checks[0].condition = "c > 0".into();
            c.computed[0].expression = "c * 2".into();
        }));
        type Other<'a> = (&'a str, &'a dyn Fn(&mut Collection));
        let others: [Other<'_>; 13] = [
            ("order", &|c| c.fields.reverse()),
            ("one less", &|c| c.fields.truncate(1)),
            ("the formulas have the old name", &|c| c.fields[0].name = "c".into()),
            ("the names of two fields", &|c| {
                c.fields[0].name = "b".into();
                c.fields[1].name = "a".into();
            }),
            ("other field in a check", &|c| c.checks[0].condition = "b > 0".into()),
            ("other value in a computed field", &|c| c.computed[0].expression = "a * 3".into()),
            ("other type", &|c| c.fields[1].ty = Type::Float),
            ("currency", &|c| c.fields[1].ty = "money EUR".parse().expect("a type")),
            ("choices", &|c| c.fields[1].ty = "choice [x, y]".parse().expect("a type")),
            ("link", &|c| c.fields[1].ty = Type::Link("others".into())),
            ("numbers", &|c| c.fields[1].auto = Some("A-{0000}".into())),
            ("check", &|c| c.checks.push(check.clone())),
            ("computed", &|c| c.computed.push(twice.clone())),
        ];
        for (name, change) in others {
            assert!(!with(change), "{name}");
        }
        assert!(with(&|c| c.fields[0].indexed = true));
        assert!(with(&|c| c.fields[0].required = true));
    }
}
