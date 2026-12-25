//! The rules of a field: required, unique and its default value.

use std::fmt;

use lobster_store::{Direction, Feature};
use serde_json::Value as Json;

use crate::choice::quoted;
use crate::database::damaged_schema;
use crate::error::{ErrorCode, InputError};
use crate::fill::key_cost;
use crate::record::Reader;
use crate::writer::Writer;
use crate::{Collection, Field, Result, Timestamp, Type, Value, Zone, keys};

/// The number of ids in an error about records that break a rule.
pub(crate) const SHOWN: usize = 10;

/// One transaction can have this number of values that are temporarily in two records.
const MAX_DOUBTS: usize = 1 << 16;

/// What a field asks of each record, and the value that it gives to a new one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rules {
    /// See [`Field::required`].
    pub required: bool,
    /// See [`Field::unique`].
    pub unique: bool,
    /// See [`Field::default_value`].
    pub default: Option<Json>,
    /// See [`Field::default_expression`].
    pub default_expression: Option<String>,
}

impl Rules {
    /// Reads the text that a person writes for a default: a value, or an expression after `=`, as
    /// in a spreadsheet. An empty text removes the default.
    pub fn read_default(&mut self, text: &str, ty: &Type) {
        let text = text.trim();
        (self.default, self.default_expression) = (None, None);
        if let Some(expression) = text.strip_prefix('=') {
            self.default_expression = Some(expression.trim().to_owned());
        } else if !text.is_empty() {
            let is_json =
                matches!(ty, Type::Int | Type::Float | Type::Bool | Type::Json | Type::Link(_));
            // A text that is not a value of the type gives an error when the rules are saved.
            let value = serde_json::from_str(text).ok().filter(|_| is_json);
            self.default = Some(value.unwrap_or_else(|| text.into()));
        }
    }
}

impl Field {
    /// The text of the default, as [`Rules::read_default`] reads it.
    pub fn default_text(&self) -> Option<String> {
        match (&self.default_expression, &self.default) {
            (Some(expression), _) => Some(format!("= {expression}")),
            (None, Some(Json::String(text))) => Some(text.clone()),
            (None, value) => value.as_ref().map(Json::to_string),
        }
    }

    /// The rules of this field.
    pub fn rules(&self) -> Rules {
        Rules {
            required: self.required,
            unique: self.unique,
            default: self.default.clone(),
            default_expression: self.default_expression.clone(),
        }
    }

    /// Refuses records without a value for this field.
    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    /// Refuses two records with the same value. The field also gets an index. Records without a
    /// value do not conflict.
    pub fn unique(mut self) -> Self {
        self.unique = true;
        self.indexed = true;
        self
    }

    /// Sets the value for new records that do not have this field. For a date, the text `today()`
    /// means the current day, and for a timestamp `now()` means the current time.
    pub fn default_value(mut self, value: impl Into<Json>) -> Self {
        self.default = Some(value.into());
        self
    }

    /// Calculates the value for new records that do not have this field, for example `issued + 14`.
    ///
    /// The expression is LobsterQuery. It uses only stored fields of the same record, and these
    /// cannot have such a default or automatic numbers themselves.
    pub fn default_expression(mut self, expression: impl Into<String>) -> Self {
        self.default_expression = Some(expression.into());
        self
    }

    pub(crate) fn has_rules(&self) -> bool {
        self.required || self.unique || self.default.is_some() || self.auto.is_some()
    }

    /// Returns `true` when each new record must give a value for this field.
    pub(crate) fn needs_value(&self) -> bool {
        let has_own = self.default.is_some() || self.default_expression.is_some();
        self.required && !has_own && self.auto.is_none()
    }

    /// The value that a new record gets when it does not have this field. It is null when an
    /// expression calculates the value, see [`Writer::calculate_defaults`].
    pub fn default_now(&self, zone: Zone) -> std::result::Result<Value<'_>, InputError> {
        match (&self.default, &self.ty) {
            (None, _) => Ok(Value::Null),
            (Some(Json::String(text)), Type::Date) if text == "today()" => {
                Ok(Value::Date(zone.today()))
            }
            (Some(Json::String(text)), Type::Timestamp) if text == "now()" => {
                Ok(Value::Timestamp(Timestamp::now()))
            }
            (Some(json), ty) => Value::from_json(json, ty, zone),
        }
    }

    pub(crate) fn check_rules(&self) -> std::result::Result<(), InputError> {
        let name = &self.name;
        if self.unique && !self.indexed {
            return Err(InputError::new(format!("the unique field '{name}' has no index")));
        }
        self.check_auto()?;
        if self.ty == Type::File && (self.default.is_some() || self.default_expression.is_some()) {
            return Err(InputError::new(format!("the file field '{name}' cannot have a default")));
        }
        if self.default.is_some() && self.default_expression.is_some() {
            return Err(InputError::new(format!("'{name}' has two defaults"))
                .hint("use a value or an expression"));
        }
        if self.default.is_none() {
            return Ok(());
        }
        if self.unique {
            return Err(InputError::new(format!(
                "the unique field '{name}' cannot have a default"
            ))
            .hint("the second record with the default value would always fail"));
        }
        let value = self
            .default_now(Zone::UTC)
            .map_err(|error| error.context(format!("the default of '{name}'")))?;
        if value.is_null() || !value.fits(&self.ty) {
            return Err(InputError::new(format!("the default of '{name}' is not a {}", self.ty)));
        }
        Ok(())
    }
}

impl Collection {
    /// The values of a new record without any field.
    pub fn defaults(&self, zone: Zone) -> Result<Vec<Value<'_>>> {
        self.fields.iter().map(|field| Ok(field.default_now(zone)?)).collect()
    }
}

/// The text of a field in the schema: `status: string = "draft", indexed, required`.
impl fmt::Display for Field {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.auto {
            Some(template) => write!(f, "{}: auto \"{template}\"", self.name)?,
            None => write!(f, "{}: {}", self.name, self.ty)?,
        }
        match (&self.default, &self.ty) {
            (Some(Json::String(call)), Type::Date | Type::Timestamp) if call.ends_with(')') => {
                write!(f, " = {call}")?;
            }
            (Some(Json::String(name)), Type::Choice(_)) => write!(f, " = {}", quoted(name))?,
            (Some(value), _) => write!(f, " = {value}")?,
            (None, _) => {}
        }
        if let Some(expression) = &self.default_expression {
            write!(f, " = {expression}")?;
        }
        // A link and a unique field always have an index.
        if self.indexed && !self.unique && !matches!(self.ty, Type::Link(_)) {
            f.write_str(", indexed")?;
        }
        if self.unique {
            f.write_str(", unique")?;
        }
        if self.required {
            f.write_str(", required")?;
        }
        Ok(())
    }
}

impl Writer<'_> {
    /// Replaces the rules of a field. When records break a new rule, the error gives their number
    /// and the first ids, and nothing changes.
    pub fn set_rules(&mut self, collection: &str, field: &str, rules: Rules) -> Result<()> {
        let Rules { required, unique, default, default_expression } = rules;
        let c = self.catalog.position(collection)?;
        let f = self.catalog.collections[c].field(field)?;
        let old = &self.catalog.collections[c].fields[f];
        let indexed = old.indexed || unique;
        // A null in JSON means that there is no default.
        let default = default.filter(|value| !value.is_null());
        if let Some(default) = &default {
            self.check_exact(&old.ty, default)?;
        }
        let new = Field { required, unique, default, default_expression, indexed, ..old.clone() };
        crate::catalog::check_indexable(&new)?;
        new.check_rules()?;
        if new == *old {
            return Ok(());
        }
        let mut target = self.catalog.collections[c].clone();
        target.fields[f] = new.clone();
        target.check_patterns()?;
        self.in_time(|_| Ok(self.catalog.default_formulas(&target)?))?;
        let (adds_required, adds_unique) = (required && !old.required, unique && !old.unique);
        if new.needs_value() && !old.needs_value() {
            self.change.now_required.insert((c, f));
        }
        if adds_required {
            self.find_empty(c, f)?;
        }
        if adds_unique {
            self.create_index(collection, field)?;
            self.write_index(c, f)?;
            self.find_repeated(c, f)?;
        }
        self.catalog.collections[c].fields[f] = new;
        self.change_schema();
        self.use_rules(c)
    }

    /// Makes older programs refuse the file, because they would not follow the rules.
    pub(crate) fn use_rules(&mut self, c: usize) -> Result<()> {
        let fields = &self.catalog.collections[c].fields;
        if fields.iter().any(|field| matches!(field.ty, Type::Choice(_))) {
            self.txn.use_feature(Feature::Choices)?;
        }
        if fields.iter().any(|field| matches!(field.ty, Type::Money(_))) {
            self.txn.use_feature(Feature::Money)?;
        }
        if fields.iter().any(Field::has_rules) {
            self.txn.use_feature(Feature::Rules)?;
        }
        if fields.iter().any(|field| field.default_expression.is_some()) {
            // Older programs would leave the fields empty.
            self.txn.use_feature(Feature::DefaultExpressions)?;
        }
        if self.catalog.collections[c].has_files() {
            self.txn.use_feature(Feature::Files)?;
        }
        if fields.iter().any(|field| field.ty == Type::Appointment) {
            self.txn.use_feature(Feature::Appointments)?;
        }
        self.use_checks(c)
    }

    /// Fails when a record has no value for the field.
    fn find_empty(&self, c: usize, f: usize) -> Result<()> {
        let collection = &self.catalog.collections[c];
        let records = self.txn.tree(&collection.records_tree())?;
        let mut range = records.range(&[], None, Direction::Forward)?;
        let (mut count, mut ids) = (0, Vec::new());
        while let Some(entry) = range.next_entry()? {
            let bytes = entry.value()?;
            self.change.work.step(bytes.len())?;
            if Reader::new(&bytes, 0).nth(f)?.is_null() {
                count += 1;
                if ids.len() < SHOWN {
                    ids.push(keys::id_of(entry.key()).ok_or_else(damaged_schema)?);
                }
            }
        }
        let name = &collection.fields[f].name;
        broken(count, &ids, &format!("of {} have no '{name}'", collection.name))
    }

    /// Fails when two records have the same value in the index of the field.
    pub(crate) fn find_repeated(&self, c: usize, f: usize) -> Result<()> {
        let collection = &self.catalog.collections[c];
        let index = self.txn.tree(&collection.index_tree(f))?;
        let mut range = index.range(&keys::after_nulls(), None, Direction::Forward)?;
        let (mut count, mut ids, mut last) = (0, Vec::new(), Vec::new());
        while let Some(entry) = range.next_entry()? {
            self.change.work.step(entry.key().len())?;
            let (value, id) = entry.key().split_last_chunk::<8>().ok_or_else(damaged_schema)?;
            if value == last {
                count += 1;
                if ids.len() < SHOWN {
                    ids.push(u64::from_be_bytes(*id));
                }
            }
            last.clear();
            last.extend_from_slice(value);
        }
        let name = collection.names_in(f);
        broken(count, &ids, &format!("of {} repeat the '{name}' of another one", collection.name))
    }

    /// Looks for new values that are in two records after a write to the index of a unique field.
    /// A later change in the transaction can still correct this, so it is not an error yet.
    pub(crate) fn note_repeated(
        &mut self,
        c: usize,
        f: usize,
        changes: &[(Vec<u8>, bool)],
    ) -> Result<()> {
        for (entry, _) in changes.iter().filter(|(_, add)| *add) {
            self.change.work.tick()?;
            let (value, _) = entry.split_last_chunk::<8>().ok_or_else(damaged_schema)?;
            if self.two_with(c, f, value)?.is_some() && self.doubts.insert((c, f, value.to_vec())) {
                self.change.work.hold(key_cost(value));
            }
        }
        if self.doubts.len() > MAX_DOUBTS {
            return self.check_unique();
        }
        Ok(())
    }

    /// Fails when a unique value is in two records.
    pub(crate) fn check_unique(&mut self) -> Result<()> {
        let waiting: Vec<_> = self.index_changes.keys().copied().collect();
        for (c, f) in waiting {
            if self.catalog.collections[c].is_unique(f) {
                self.write_index(c, f)?;
            }
        }
        for (c, f, value) in std::mem::take(&mut self.doubts) {
            self.change.work.release(key_cost(&value));
            self.change.work.tick()?;
            let collection = &self.catalog.collections[c];
            // A later change can remove the rule.
            if !collection.is_unique(f) {
                continue;
            }
            if let Some((first, second)) = self.two_with(c, f, &value)? {
                let (from, field) = (&collection.name, collection.names_in(f));
                if self.is_hidden(c, first)? || self.is_hidden(c, second)? {
                    let error = if self.catalog().collection(from).is_ok() {
                        format!("another record has the same '{field}'")
                    } else {
                        // A trigger wrote it.
                        "another record has a value that only one can have".to_owned()
                    };
                    return Err(InputError::new(error).code(ErrorCode::NotUnique).into());
                }
                let value = collection.values_in(f, &self.load(c, first)?)?;
                let (both, other) = if self.is_added(c, first) {
                    (format!("two new records of {from}"), "the other one".to_owned())
                } else {
                    let first = self.name_of(c, first);
                    (format!("{first} and {}", self.name_of(c, second)), first)
                };
                return Err(InputError::new(format!("{both} have the same '{field}': {value}"))
                    .public(format!("{both} have the same '{field}'"))
                    .code(ErrorCode::NotUnique)
                    .hint(format!("only one record can have it: change this one or {other}"))
                    .into());
            }
        }
        Ok(())
    }

    /// The ids of two records with a value. Null is not a value.
    fn two_with(&self, c: usize, f: usize, value: &[u8]) -> Result<Option<(u64, u64)>> {
        if value < keys::after_nulls().as_slice() {
            return Ok(None);
        }
        let end = keys::successor(value.to_vec());
        let index = self.txn.tree(&self.catalog.collections[c].index_tree(f))?;
        let mut range = index.range(value, end.as_deref(), Direction::Forward)?;
        let first = range.next_entry()?.and_then(|entry| keys::id_of(entry.key()));
        let second = range.next_entry()?.and_then(|entry| keys::id_of(entry.key()));
        Ok(first.zip(second))
    }
}

/// Makes sure that a record has a value in each required field.
pub(crate) fn check_required(collection: &Collection, values: &[Value<'_>]) -> Result<()> {
    let mut pairs = collection.fields.iter().zip(values);
    match pairs.find(|(field, value)| field.required && value.is_null()) {
        Some((field, _)) => {
            let (field, name) = (&field.name, &collection.name);
            Err(InputError::new(format!("the field '{field}' of {name} is required"))
                .code(ErrorCode::Required)
                .hint(format!("give '{field}' a value that is not null"))
                .into())
        }
        None => Ok(()),
    }
}

pub(crate) fn broken(count: u64, ids: &[u64], what: &str) -> Result<()> {
    if count == 0 {
        return Ok(());
    }
    let ids: Vec<String> = ids.iter().map(u64::to_string).collect();
    let more = if count > ids.len() as u64 { ", ..." } else { "" };
    Err(InputError::new(format!("{count} records {what}: {}{more}", ids.join(", ")))
        .hint("correct these records first, then set the rule again")
        .into())
}
