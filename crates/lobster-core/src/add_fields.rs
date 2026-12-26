//! Adds fields to a collection that exists.
//!
//! A record can have fewer values than the schema has fields, and the missing ones are null. So a new
//! field changes no record, unless the caller gives a value for the records that are there: the fill.

use lobster_store::Direction;
use serde_json::{Map, Value as Json};

use crate::catalog::check_indexable;
use crate::database::damaged_schema;
use crate::error::{ErrorCode, InputError, cut};
use crate::record;
use crate::rule_time::RuleTime;
use crate::writer::check_index_text;
use crate::{Catalog, Collection, Error, Field, Result, Type, Value, Writer, keys};

/// A fill changes this many records at a time, so a large collection needs little memory.
const MAX_PART: usize = if cfg!(test) { 30 } else { 1 << 16 };

/// What [`Writer::add_fields`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddedFields {
    /// The collection with the new fields.
    pub collection: String,
    /// For each new field: its name, and the number of records that got a value from the fill.
    pub fields: Vec<(String, u64)>,
    /// The new links that make `has()` need the name of a link from now on.
    pub second_links: Vec<SecondLink>,
}

/// A link to a collection that had one link from this collection before. A query with
/// `has(orders)` worked until now, and from now on it must select one of the links.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecondLink {
    /// The collection with both links.
    pub collection: String,
    /// The new link.
    pub field: String,
    /// The collection that both links go to.
    pub target: String,
    /// The condition with the same result as the short one before, such as `has(orders.customer)`.
    pub instead: String,
}

impl Writer<'_> {
    /// Adds fields at the end of a collection.
    ///
    /// The records that are there get null, also when a field has a default: this is only for new
    /// records. With `fill`, they get the value of the field in this object. It has the same forms as
    /// a default. No trigger starts, and the history keeps the records as they were.
    ///
    /// After an error, the transaction cannot be saved when a part of the records changed already.
    pub fn add_fields(
        &mut self,
        collection: &str,
        fields: Vec<Field>,
        fill: &Map<String, Json>,
    ) -> Result<AddedFields> {
        self.refuse_role("add a field")?;
        let c = self.catalog.position(collection)?;
        let before = self.catalog.collections[c].fields.len();
        let (new, second_links) = self.with_fields(c, fields)?;
        let records = self.txn.tree(&new.records_tree())?.len();
        let values = self.fill_values(&new, &new.fields[before..], fill, records)?;
        check_empty(&new, &new.fields[before..], fill, records)?;

        let names = new.fields[before..].iter().map(|field| field.name.clone());
        let filled = |name: String| {
            let count = if fill.contains_key(&name) { records } else { 0 };
            (name, count)
        };
        let fields = names.map(filled).collect();
        let written = self.write_fields(c, new, &values, !fill.is_empty() && records > 0);
        if let Err(error) = written {
            // Some records can have the new values, and others not.
            self.change.work.stop();
            return Err(match error {
                Error::Input(error)
                    if error.code == ErrorCode::WriteTooLarge && !fill.is_empty() =>
                {
                    let hint = "add the field without fill and without required, give the records \
                                their values in more than one request, then use set_rules with \
                                required";
                    error.hint(hint).into()
                }
                other => other,
            });
        }
        Ok(AddedFields { collection: collection.to_owned(), fields, second_links })
    }

    /// The collection with the new fields, when all names, types and rules are correct.
    fn with_fields(
        &self,
        c: usize,
        mut fields: Vec<Field>,
    ) -> Result<(Collection, Vec<SecondLink>)> {
        let mut new = self.catalog.collections[c].clone();
        if fields.is_empty() {
            return Err(InputError::new("there is no field to add").into());
        }
        for field in &mut fields {
            let name = &field.name;
            let is_computed = new.computed.iter().any(|computed| computed.name == *name);
            if is_computed || new.fields.iter().any(|old| old.name == *name) {
                let kind = if is_computed { "computed field" } else { "field" };
                let error = format!("{} has a {kind} '{}' already", new.name, cut(name));
                return Err(InputError::new(error).into());
            }
            self.check_not_retired(Some(c), name, None)?;
            if let Some(default) = &field.default {
                let exact = self.check_exact(&field.ty, default);
                exact.map_err(|error| error.context(format!("field '{}'", cut(name))))?;
            }
            field.make_new()?;
            check_indexable(field)?;
        }
        let mut second_links = Vec::new();
        for field in fields {
            if let Type::Link(target) = &field.ty {
                self.catalog.collection(target)?;
                let known = self.catalog.collections[c].fields.len();
                second_links.extend(second_link(&new, known, &field, target));
            }
            new.fields.push(field);
        }
        new.validate()?;
        new.check_patterns()?;
        self.in_time(|_| Ok(self.catalog.default_formulas(&new)?))?;
        Ok((new, second_links))
    }

    /// The value of the fill for each new field, or null.
    fn fill_values(
        &self,
        collection: &Collection,
        fields: &[Field],
        fill: &Map<String, Json>,
        records: u64,
    ) -> Result<Vec<Value<'static>>> {
        if let Some(name) = fill.keys().find(|name| fields.iter().all(|field| field.name != **name))
        {
            let known = fields.iter().map(|field| field.name.as_str());
            return Err(InputError::unknown("new field in fill", name, known).into());
        }
        let zone = self.catalog.zone()?;
        let mut values = Vec::with_capacity(fields.len());
        for field in fields {
            let Some(json) = fill.get(&field.name) else {
                values.push(Value::Null);
                continue;
            };
            let name = &field.name;
            let refuse = |why: String, hint: &str| {
                let error = InputError::new(format!("fill cannot have '{name}': {why}"));
                Err(error.code(ErrorCode::InvalidValue).hint(hint).into())
            };
            if json.is_null() {
                return refuse("the value is null".to_owned(), "without it, the records have null");
            }
            if field.auto.is_some() {
                let hint = "the records that are there stay without a number";
                return refuse("the field has automatic numbers".to_owned(), hint);
            }
            if matches!(field.ty, Type::File | Type::Json) {
                let hint = "add the field without it, then update the records";
                return refuse(format!("the field is a {}", field.ty), hint);
            }
            if field.unique && records > 1 {
                let why =
                    format!("the field is unique, and {} has {records} records", collection.name);
                return refuse(why, "add the field without it, then give each record its value");
            }
            let wrong = |error: InputError| error.context(format!("fill for '{name}'"));
            self.check_exact(&field.ty, json).map_err(wrong)?;
            let source = Field { default: Some(json.clone()), ..field.clone() };
            let value = source.default_now(zone).map_err(wrong)?;
            if value.is_null() || !value.fits(&field.ty) {
                return refuse(
                    format!("the value is not a {}", field.ty),
                    "use the type of the field",
                );
            }
            if field.indexed {
                check_index_text(name, &value)?;
            }
            values.push(value.into_owned());
        }
        Ok(values)
    }

    /// Changes the schema, and then the records and the indexes. `values` has one value for each new
    /// field.
    fn write_fields(
        &mut self,
        c: usize,
        new: Collection,
        values: &[Value<'static>],
        has_fill: bool,
    ) -> Result<()> {
        let before = self.catalog.collections[c].fields.len();
        if has_fill && self.catalog.history.is_some() {
            // The states have the fields from before, see `Collection::is_before_fields`.
            self.for_each_id(c, |writer, id| {
                let old = writer.load(c, id)?;
                writer.keep(c, id, Some(&old), false)
            })?;
        }
        for (f, field) in new.fields.iter().enumerate().skip(before) {
            if field.needs_value() {
                self.change.now_required.insert((c, f));
            }
        }
        self.catalog.collections[c] = new;
        self.change.adds_fields = true;
        self.change_schema();
        self.use_rules(c)?;
        if has_fill {
            let tail = record::encode(&self.catalog.collections[c].fields[before..], values);
            self.for_each_id(c, |writer, id| writer.append(c, id, before, &tail))?;
        }
        if self.txn.tree(&self.catalog.collections[c].records_tree())?.is_empty() {
            return Ok(());
        }
        // A record with more values than fields would give one of them to a new field.
        let most = if has_fill { before + values.len() } else { before };
        for (f, value) in values.iter().enumerate().map(|(i, value)| (before + i, value)) {
            let field = &self.catalog.collections[c].fields[f];
            if !field.indexed {
                continue;
            }
            if let (Type::Link(target), Value::Int(to)) = (&field.ty, value) {
                // The end of the change looks for the target, so a later change can still add it.
                let target = self.catalog.position(target)?;
                self.note_link(target, *to as u64);
            }
            self.fill_index(c, f, |collection, id, bytes| {
                if record::has_more_values(bytes, most)? {
                    return Err(too_many_values(collection, id));
                }
                Ok(Some(keys::index(value, id)))
            })?;
        }
        Ok(())
    }

    /// Adds the stored values of the new fields to a record that has at most `fields` values.
    fn append(&mut self, c: usize, id: u64, fields: usize, tail: &[u8]) -> Result<()> {
        let collection = &self.catalog.collections[c];
        let tree = collection.records_tree();
        let old = self.txn.tree(&tree)?.get(&keys::record(id))?.ok_or_else(damaged_schema)?;
        if record::has_more_values(&old, fields)? {
            return Err(too_many_values(collection, id));
        }
        let new = record::append(&old, fields, tail)?;
        self.change.work.step(old.len() + new.len())?;
        self.txn.put(&tree, &keys::record(id), &new)?;
        Ok(())
    }

    /// Calls a function with the id of each record. It can change this record.
    fn for_each_id(
        &mut self,
        c: usize,
        mut run: impl FnMut(&mut Self, u64) -> Result<()>,
    ) -> Result<()> {
        let mut next = Some(0);
        while let Some(start) = next {
            let (ids, rest) = self.read_ids(c, start)?;
            for id in ids {
                self.change.work.step(0)?;
                run(self, id)?;
                self.check_memory()?;
            }
            next = rest;
        }
        Ok(())
    }

    /// Some ids from `start` on, and the start of the next part.
    fn read_ids(&self, c: usize, start: u64) -> Result<(Vec<u64>, Option<u64>)> {
        let tree = self.txn.tree(&self.catalog.collections[c].records_tree())?;
        let mut range = tree.range(&keys::record(start), None, Direction::Forward)?;
        let mut ids = Vec::new();
        while let Some(entry) = range.next_entry()? {
            let id = keys::id_of(entry.key()).ok_or_else(damaged_schema)?;
            ids.push(id);
            if ids.len() == MAX_PART {
                return Ok((ids, id.checked_add(1)));
            }
        }
        Ok((ids, None))
    }

    /// Refuses a field that is required now when a trigger or a scheduled action adds records without
    /// it: each of its runs would fail. A rule can change in the same transaction, so this looks at the
    /// end. It is not a part of the check of a file, because an old file can have such a rule.
    pub(crate) fn check_required_inserts(&self) -> Result<()> {
        for &(c, f) in &self.change.now_required {
            let collection = &self.catalog.collections[c];
            let field = &collection.fields[f];
            // A later change can have given it a default.
            if !field.needs_value() {
                continue;
            }
            // The rules can have patterns, which need time to build.
            let found = self
                .in_time(|_| Ok(self.catalog.inserts_without(&collection.name, &field.name)?));
            if let Some(rule) = found.map_err(|error| self.hide_rule(error))? {
                let rule = if self.is_owner() { rule } else { SOME_RULE.to_owned() };
                let (name, field) = (&collection.name, &field.name);
                let error =
                    format!("{rule} adds records to {name} without '{field}', which is required");
                return Err(InputError::new(error)
                    .hint(format!("give '{field}' a default, or change the rule first"))
                    .into());
            }
        }
        Ok(())
    }

    pub(crate) fn is_owner(&self) -> bool {
        self.change.guarded.is_none()
    }

    /// The error for a saved rule that does not work any more. Only the owner sees which one it is.
    pub(crate) fn hide_rule(&self, error: Error) -> Error {
        if self.is_owner() || !self.change.adds_fields || !matches!(error, Error::Input(_)) {
            return error;
        }
        // It names no rule, and the rules can be good.
        if RuleTime::is_over(&error) {
            return error;
        }
        let hint = "a query with has() can need the name of a link now. The owner can see the rule";
        InputError::new(format!("{SOME_RULE} does not work with the new fields")).hint(hint).into()
    }
}

/// Stands for the name of a rule in an error for a client that is not the owner.
pub(crate) const SOME_RULE: &str = "a saved rule";

impl Catalog {
    /// Finds a trigger or a scheduled action that adds records to a collection and gives no value to a
    /// field.
    fn inserts_without(
        &self,
        collection: &str,
        field: &str,
    ) -> std::result::Result<Option<String>, InputError> {
        for source in &self.collections {
            for (trigger, ready) in source.triggers.iter().zip(self.triggers(source)?) {
                if ready.inserts_without(collection, field) {
                    return Ok(Some(format!("the trigger '{}' of {}", trigger.name, source.name)));
                }
            }
        }
        for (schedule, plan) in self.schedules.iter().zip(self.plans()?) {
            if plan.actions.iter().any(|action| action.inserts_without(collection, field)) {
                return Ok(Some(format!("the scheduled action '{}'", schedule.name)));
            }
        }
        Ok(None)
    }
}

/// Fails when the records that are there would have no value in a required field.
fn check_empty(
    collection: &Collection,
    fields: &[Field],
    fill: &Map<String, Json>,
    records: u64,
) -> Result<()> {
    let is_empty = |field: &&Field| field.required && !fill.contains_key(&field.name);
    let Some(field) = fields.iter().find(is_empty).filter(|_| records > 0) else { return Ok(()) };
    let name = &field.name;
    let can_fill = field.auto.is_none()
        && !matches!(field.ty, Type::File | Type::Json)
        && !(field.unique && records > 1);
    let hint = if can_fill {
        format!("give these records a value with fill, such as {{\"{name}\": ...}}")
    } else {
        "add the field without required, give each record its value, then use set_rules with required"
            .to_owned()
    };
    let error = format!("'{name}' is required, and {} has {records} records", collection.name);
    Err(InputError::new(error).code(ErrorCode::Required).hint(hint).into())
}

/// The new link when `collection` has exactly one other link to the target, and this one is among its
/// first `known` fields. The others are new too, so no query can use them yet.
fn second_link(
    collection: &Collection,
    known: usize,
    field: &Field,
    target: &str,
) -> Option<SecondLink> {
    let is_link = |old: &&Field| matches!(&old.ty, Type::Link(to) if to == target);
    let first = collection.fields[..known].iter().find(is_link)?;
    if collection.fields.iter().filter(is_link).count() > 1 {
        return None;
    }
    Some(SecondLink {
        collection: collection.name.clone(),
        field: field.name.clone(),
        target: target.to_owned(),
        instead: format!("has({}.{})", collection.name, first.name),
    })
}

fn too_many_values(collection: &Collection, id: u64) -> Error {
    let name = &collection.name;
    InputError::new(format!("the record {id} of {name} has more values than {name} has fields"))
        .hint("the file is damaged: lobster check shows all problems")
        .into()
}

#[cfg(test)]
mod tests;
