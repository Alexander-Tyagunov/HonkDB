//! Fields with a fixed list of values.
//!
//! A record has the number of its choice, and the schema has the names. Thus a new name changes no
//! record. The order of the list is the order in a sort, and it does not depend on the numbers.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt;
use std::str::FromStr;
use std::sync::Arc;

use lobster_store::{Direction, Error as StoreError, Feature};
use serde_json::Value as Json;

use crate::database::damaged_schema;
use crate::error::{ErrorCode, InputError, cut};
use crate::record::{self, Reader};
use crate::writer::{Writer, check_values};
use crate::{Field, Result, Type, Value, keys};

/// The most choices of a field.
const MAX_CHOICES: usize = 1000;

/// The most bytes in a name.
const MAX_NAME: usize = 100;

/// These characters have a meaning in the text of a list, so a name with one of them has quotes.
const SPECIAL: [char; 5] = [',', '"', '[', ']', '#'];

/// The number of unknown texts in an error.
const SHOWN: usize = 10;

/// A new list changes this many records at a time, so a large collection needs little memory.
const MAX_PART: usize = if cfg!(test) { 30 } else { 1 << 16 };

/// The choices of a field, in their order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choices(Arc<[Choice]>);

#[derive(Clone, Debug, PartialEq, Eq)]
struct Choice {
    /// The number in the records. It never changes.
    number: u32,
    name: String,
}

type Input<T> = std::result::Result<T, InputError>;

impl Choices {
    /// Makes a list of names. The order of the names is their order in a sort.
    pub fn new<N: Into<String>>(names: impl IntoIterator<Item = N>) -> Input<Self> {
        let numbers = 1..;
        let choice = |(name, number): (N, u32)| Choice { number, name: name.into() };
        Self::checked(names.into_iter().zip(numbers).map(choice).collect())
    }

    fn checked(list: Vec<Choice>) -> Input<Self> {
        if list.is_empty() || list.len() > MAX_CHOICES {
            let error = format!("a list of choices has 1 to {MAX_CHOICES} names");
            return Err(InputError::new(error).hint("for example: choice [draft, sent, paid]"));
        }
        let (mut names, mut numbers) = (HashSet::new(), HashSet::new());
        for Choice { number, name } in &list {
            let is_valid = !name.is_empty()
                && name.len() <= MAX_NAME
                && name.trim() == name
                && !name.contains(char::is_control);
            if !is_valid {
                let error = format!("{:?} is not a valid name for a choice", cut(name));
                return Err(InputError::new(error).hint(format!(
                    "use 1 to {MAX_NAME} bytes, without a space at the start or the end"
                )));
            }
            if !names.insert(name) || !numbers.insert(number) {
                return Err(InputError::new(format!("the choice '{name}' is there twice")));
            }
        }
        Ok(Self(list.into()))
    }

    /// The names, in their order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|choice| choice.name.as_str())
    }

    pub(crate) fn position(&self, name: &str) -> Option<usize> {
        self.0.iter().position(|choice| choice.name == name)
    }

    pub(crate) fn at(&self, position: usize) -> Value<'_> {
        Value::Choice(position as u16, Cow::Borrowed(&self.0[position].name))
    }

    /// Finds a choice by its name.
    pub(crate) fn find(&self, name: &str) -> Input<Value<'_>> {
        let position = self.position(name);
        position.map(|i| self.at(i)).ok_or_else(|| {
            let error = InputError::unknown("choice", name, self.names());
            error.code(ErrorCode::InvalidValue).public("a value is not in the list of choices")
        })
    }

    /// Finds a choice by its number in a record.
    fn numbered(&self, number: i64) -> Option<Value<'_>> {
        let is_it = |choice: &Choice| i64::from(choice.number) == number;
        // Most lists have the numbers 1, 2, 3, ...
        let guess = usize::try_from(number).ok()?.checked_sub(1)?;
        let position = match self.0.get(guess) {
            Some(choice) if is_it(choice) => guess,
            _ => self.0.iter().position(is_it)?,
        };
        Some(self.at(position))
    }

    pub(crate) fn has(&self, position: u16, name: &str) -> bool {
        self.0.get(usize::from(position)).is_some_and(|choice| choice.name == name)
    }

    /// Changes the value of a record to the value for its field.
    pub(crate) fn decode<'a>(value: Value<'a>, ty: &'a Type) -> Result<Value<'a>> {
        match (ty, value) {
            (Type::Choice(choices), Value::Int(number)) => {
                Ok(choices.numbered(number).ok_or_else(|| {
                    StoreError::Corrupt(format!("a record has the unknown choice {number}"))
                })?)
            }
            (_, value) => Ok(value),
        }
    }

    /// The value in a record. The value must fit the field.
    pub(crate) fn encode<'a>(value: &'a Value<'a>, ty: &Type) -> Value<'a> {
        match (ty, value) {
            (Type::Choice(choices), Value::Choice(position, _)) => {
                let choice = choices.0.get(usize::from(*position));
                choice.map_or(Value::Null, |choice| Value::Int(choice.number.into()))
            }
            (_, value) => value.borrow(),
        }
    }

    /// The text for the schema in the file. It has a number after a name when this is not the
    /// position in the list: `choice [draft, sent#3]`.
    pub(crate) fn stored(&self) -> String {
        self.text(true)
    }

    fn text(&self, with_numbers: bool) -> String {
        let mut out = String::from("choice [");
        for (i, choice) in self.0.iter().enumerate() {
            out.push_str(if i > 0 { ", " } else { "" });
            out.push_str(&quoted(&choice.name));
            if with_numbers && choice.number as usize != i + 1 {
                out.push_str(&format!("#{}", choice.number));
            }
        }
        out.push(']');
        out
    }

    /// Makes a new list. A name keeps its number, also when `replace` gives it a new name.
    fn changed(&self, names: &[String], replace: &Replace) -> Input<Self> {
        let mut used = HashSet::new();
        let mut last = self.0.iter().map(|choice| choice.number).max().unwrap_or(0);
        let mut list = Vec::with_capacity(names.len());
        for name in names {
            let renamed = |old: &&Choice| {
                self.position(name).is_none()
                    && replace.get(&old.name).is_some_and(|new| new.as_ref() == Some(name))
            };
            let old = self.0.iter().find(|old| old.name == *name);
            let old = old.or_else(|| self.0.iter().find(renamed));
            let number = match old {
                Some(old) if used.insert(old.number) => old.number,
                _ => {
                    last =
                        last.checked_add(1).ok_or_else(|| InputError::new("too many choices"))?;
                    last
                }
            };
            list.push(Choice { number, name: name.clone() });
        }
        Self::checked(list)
    }
}

/// The name as it is in a list, with quotes if it needs them.
pub(crate) fn quoted(name: &str) -> Cow<'_, str> {
    if name.contains(SPECIAL) { Json::from(name).to_string().into() } else { name.into() }
}

impl fmt::Display for Choices {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text(false))
    }
}

/// Reads the text between `choice` and the end: `[draft, "a, b", sent#3]`.
impl FromStr for Choices {
    type Err = InputError;

    fn from_str(text: &str) -> Input<Self> {
        let wrong = || {
            InputError::new(format!("'{}' is not a list of choices", cut(text)))
                .hint("for example: choice [draft, sent, paid]")
        };
        let inner = text.trim().strip_prefix('[').and_then(|text| text.strip_suffix(']'));
        let mut rest = inner.ok_or_else(wrong)?.trim();
        let mut list: Vec<Choice> = Vec::new();
        loop {
            let (name, after) = if rest.starts_with('"') {
                let mut json = serde_json::Deserializer::from_str(rest).into_iter::<String>();
                let name = json.next().and_then(std::result::Result::ok).ok_or_else(wrong)?;
                (name, &rest[json.byte_offset()..])
            } else {
                let end = rest.find(SPECIAL).unwrap_or(rest.len());
                (rest[..end].trim().to_owned(), &rest[end..])
            };
            let (number, after) = match after.strip_prefix('#') {
                Some(after) => {
                    let end = after.find(',').unwrap_or(after.len());
                    let number = after[..end].trim().parse().ok().filter(|n| *n > 0);
                    (number.ok_or_else(wrong)?, &after[end..])
                }
                None => (list.len() as u32 + 1, after),
            };
            list.push(Choice { number, name });
            let after = after.trim_start();
            if after.is_empty() {
                return Self::checked(list);
            }
            rest = after.strip_prefix(',').ok_or_else(wrong)?.trim_start();
        }
    }
}

/// For an earlier choice or text: its new choice, or `None` for no value.
pub type Replace = BTreeMap<String, Option<String>>;

impl Writer<'_> {
    /// Changes the list of a field, or gives a list to a text field.
    ///
    /// The records keep their values. `replace` gives a choice a new name, or another choice of the
    /// list, or no value. It is an error when a record has a value that is not in the list and not
    /// in `replace`, and then nothing changes.
    pub fn set_choices(
        &mut self,
        collection: &str,
        field: &str,
        names: &[String],
        replace: &Replace,
    ) -> Result<()> {
        let c = self.catalog.position(collection)?;
        let f = self.catalog.collections[c].field(field)?;
        let old = self.catalog.collections[c].fields[f].clone();
        let choices = match &old.ty {
            Type::Choice(choices) => choices.changed(names, replace)?,
            Type::String => Choices::new(names)?,
            other => {
                return Err(InputError::new(format!("'{field}' is a {other}"))
                    .hint("only a string or a choice field can get a list of choices")
                    .into());
            }
        };
        check_replace(&choices, replace)?;
        let default = match &old.default {
            Some(Json::String(name)) => new_name(name, replace).map(Json::from),
            other => other.clone(),
        };
        let new = Field { ty: Type::Choice(choices.clone()), default, ..old.clone() };
        new.check_rules()?;
        if new == old {
            return Ok(());
        }

        let new_list = NewList { old: old.ty, choices, replace };
        self.find_unknown(c, f, &new_list)?;
        if old.indexed {
            // The keys of a text and the keys of a choice must not be in one tree together.
            self.clear_index(c, f)?;
        }
        if self.catalog.history.is_some() {
            // The history needs the earlier list, so this comes before the new one.
            let mut next = Some(0);
            while let Some(start) = next {
                let (records, rest) = self.read_choices(c, f, &new_list, start)?;
                for record in records.iter().filter(|record| record.has_new_name) {
                    let before = self.load(c, record.id)?;
                    self.keep(c, record.id, Some(&before), false)?;
                    self.check_memory()?;
                }
                next = rest;
            }
        }
        self.catalog.collections[c].fields[f] = new;
        self.change_schema();
        self.txn.use_feature(Feature::Choices)?;
        let mut next = Some(0);
        while let Some(start) = next {
            // The records from `start` on have the numbers of the earlier list.
            let (records, rest) = self.read_choices(c, f, &new_list, start)?;
            for record in &records {
                let position = record.position;
                let value = position.map_or(Value::Null, |i| new_list.choices.at(i));
                self.change_field(c, f, record.id, &value)?;
            }
            next = rest;
        }
        if old.indexed {
            self.build_index(c, f)?;
        }
        self.build_groups_with(c, f)
    }

    /// Fails when a record has a value that is not in the new list.
    fn find_unknown(&self, c: usize, f: usize, list: &NewList<'_>) -> Result<()> {
        let collection = &self.catalog.collections[c];
        let tree = self.txn.tree(&collection.records_tree())?;
        let mut range = tree.range(&[], None, Direction::Forward)?;
        let (mut unknown, mut count) = (BTreeSet::new(), 0u64);
        while let Some(entry) = range.next_entry()? {
            let bytes = entry.value()?;
            self.change.work.step(bytes.len())?;
            let value = Choices::decode(Reader::new(&bytes, 0).nth(f)?, &list.old)?;
            let name = name_of(&value).and_then(|name| new_name(name, list.replace));
            if name.is_some_and(|name| list.choices.position(&name).is_none()) {
                count += 1;
                if unknown.len() < SHOWN {
                    unknown.insert(format!("{:?}", cut(&value.to_string())));
                }
            }
        }
        if count == 0 {
            return Ok(());
        }
        let unknown = unknown.into_iter().collect::<Vec<_>>().join(", ");
        let (from, name) = (&collection.name, &collection.fields[f].name);
        Err(InputError::new(format!(
            "{count} records of {from} have a '{name}' that is not in the list: {unknown}"
        ))
        .public(format!("{count} records of {from} have a '{name}' that is not in the list"))
        .hint("add these to the list, or give a replacement for each one")
        .into())
    }

    /// Finds the new value of the field in some records, from the id `start` on. Also returns the start
    /// of the next part.
    fn read_choices(
        &self,
        c: usize,
        f: usize,
        list: &NewList<'_>,
        start: u64,
    ) -> Result<(Vec<Changed>, Option<u64>)> {
        let tree = self.txn.tree(&self.catalog.collections[c].records_tree())?;
        let mut range = tree.range(&keys::record(start), None, Direction::Forward)?;
        let mut records = Vec::new();
        while let Some(entry) = range.next_entry()? {
            let id = keys::id_of(entry.key()).ok_or_else(damaged_schema)?;
            let bytes = entry.value()?;
            self.change.work.step(bytes.len())?;
            let value = Choices::decode(Reader::new(&bytes, 0).nth(f)?, &list.old)?;
            let old = name_of(&value);
            let new = old.and_then(|name| new_name(name, list.replace));
            let has_new_name = new.as_deref().unwrap_or_default() != old.unwrap_or_default();
            let position = new.and_then(|name| list.choices.position(&name));
            records.push(Changed { id, position, has_new_name });
            if records.len() == MAX_PART {
                return Ok((records, id.checked_add(1)));
            }
        }
        Ok((records, None))
    }

    /// Writes one field of a record and does not change the index.
    fn change_field(&mut self, c: usize, f: usize, id: u64, value: &Value<'_>) -> Result<()> {
        let collection = &self.catalog.collections[c];
        let tree = collection.records_tree();
        let old = self.txn.tree(&tree)?.get(&keys::record(id))?.ok_or_else(damaged_schema)?;
        self.change.work.step(old.len())?;
        let mut reader = Reader::new(&old, 0);
        let mut values = Vec::with_capacity(collection.fields.len());
        for (i, field) in collection.fields.iter().enumerate() {
            let stored = reader.value()?;
            values.push(if i == f { value.borrow() } else { Choices::decode(stored, &field.ty)? });
        }
        check_values(collection, &values)?;
        let new = record::encode(&collection.fields, &values);
        if new[..] != old[..] {
            self.txn.put(&tree, &keys::record(id), &new)?;
        }
        self.check_memory()
    }
}

/// The change from the earlier type of a field to a new list.
struct NewList<'r> {
    old: Type,
    choices: Choices,
    replace: &'r Replace,
}

/// A record with its new position in the list.
struct Changed {
    id: u64,
    position: Option<usize>,
    has_new_name: bool,
}

/// The new name of a choice or a text, or `None` for no value.
fn new_name(name: &str, replace: &Replace) -> Option<String> {
    replace.get(name).cloned().unwrap_or_else(|| Some(name.to_owned()))
}

fn name_of<'v>(value: &'v Value<'_>) -> Option<&'v str> {
    match value {
        Value::Str(name) | Value::Choice(_, name) => Some(name),
        _ => None,
    }
}

fn check_replace(choices: &Choices, replace: &Replace) -> Input<()> {
    for (old, new) in replace {
        if choices.position(old).is_some() {
            return Err(InputError::new(format!(
                "'{old}' is in the list and also has a replacement"
            ))
            .hint("remove it from one of the two"));
        }
        if let Some(new) = new {
            choices.find(new)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_of_a_list_survives_a_round_trip() {
        let texts = [
            ("[a]", "choice [a]"),
            ("[ to do ,in progress ]", "choice [to do, in progress]"),
            (r#"["a, b", "say \"hi\"", c]"#, r#"choice ["a, b", "say \"hi\"", c]"#),
            (r##"["x#1"#7, y]"##, r#"choice ["x#1", y]"#),
        ];
        for (text, shown) in texts {
            let choices: Choices = text.parse().unwrap();
            assert_eq!(choices.to_string(), shown);
            let stored = choices.stored();
            assert_eq!(
                stored.strip_prefix("choice ").unwrap().parse::<Choices>().unwrap(),
                choices
            );
        }
        for text in [
            "",
            "[]",
            "[a",
            "[a,]",
            "[a, a]",
            "[a#0]",
            "[a#x]",
            "[a#1, b#1]",
            "[\"a]",
            "[a b\"c\"]",
        ] {
            assert!(text.parse::<Choices>().is_err(), "{text}");
        }
    }

    #[test]
    fn a_name_keeps_its_number() {
        let list = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        let old = Choices::new(["a", "b", "c"]).unwrap();
        let replace = Replace::from([("b".to_owned(), Some("x".to_owned()))]);
        let new = old.changed(&list(&["c", "x", "new", "a"]), &replace).unwrap();
        assert_eq!(new.stored(), "choice [c#3, x, new#4, a#1]");
        // `b` becomes the known choice `a`, so its number is free, but nobody uses it again.
        let replace = Replace::from([("b".to_owned(), Some("a".to_owned()))]);
        assert_eq!(old.changed(&list(&["a", "d"]), &replace).unwrap().stored(), "choice [a, d#4]");
    }
}
