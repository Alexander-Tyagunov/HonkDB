//! Conditions that each record of a collection must follow, such as `total >= 0`.

use std::fmt;
use std::sync::Arc;

use lobster_store::{Direction, Feature};
use serde::{Deserialize, Serialize};

use crate::database::damaged_schema;
use crate::error::{ErrorCode, InputError};
use crate::pattern_rules::Held;
use crate::query::{Deadline, Formula};
use crate::record::Reader;
use crate::rule_time::RuleTime;
use crate::rules::{SHOWN, broken};
use crate::triggers::Ready;
use crate::writer::Writer;
use crate::{Catalog, Choices, Collection, Column, Result, Value, keys, write_json_text};

/// The most checks of a collection. Each write computes all of them.
const MAX_CHECKS: usize = 100;
/// The most bytes of an expression, and of a message.
const MAX_TEXT: usize = 1000;

/// A condition for each record of a collection.
///
/// It is LobsterQuery, as after `where`, and uses only fields of the same record. It must be true:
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

    /// Makes the commit write the schema.
    pub(crate) fn change_schema(&mut self) {
        self.schema_changed = true;
        self.must_check_all = true;
        self.note_schema();
        // A condition has the positions of fields and choices.
        self.formulas.clear();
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

    /// After a change of the schema, reads all records of the collections with checks or computed
    /// fields. A new order of choices, for example, can change the result of a check.
    pub(crate) fn check_all_conditions(&mut self) -> Result<()> {
        if !std::mem::take(&mut self.must_check_all) {
            return Ok(());
        }
        // First, because each pattern needs time to build.
        self.catalog.check_patterns()?;
        self.in_time(|end| {
            self.catalog.plans()?;
            Ok(self.catalog.check_roles(end)?)
        })?;
        for c in 0..self.catalog.collections.len() {
            // A field can have another type now.
            self.in_time(|_| {
                self.catalog.default_formulas(&self.catalog.collections[c])?;
                self.catalog.triggers(&self.catalog.collections[c])?;
                Ok(())
            })?;
            if !self.has_formulas(c) {
                continue;
            }
            self.load_formulas(c)?;
            self.in_time(|end| self.check_records(c, end))?;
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
