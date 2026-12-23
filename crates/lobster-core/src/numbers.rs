//! Automatic numbers without gaps, for example for invoices: `INV-2026-0001`.
//!
//! The counter is a part of the transaction that adds the record. Thus a write that fails leaves no
//! gap. A record keeps its number: nobody can write or change it, or delete the record.

use std::collections::BTreeMap;

use lobster_store::Direction;

use crate::database::{SCHEMA_TREE, Snapshot, damaged_schema, decode_u64};
use crate::error::InputError;
use crate::record::Reader;
use crate::writer::Writer;
use crate::{Collection, Date, Field, Result, Type, Value, keys};

const MAX_TEMPLATE: usize = 100;
const MAX_DIGITS: usize = 12;

const EXAMPLE: &str = "for example: INV-{year}-{0000}";

type Input<T> = std::result::Result<T, InputError>;

/// The parts of a template such as `INV-{year}-{0000}`.
pub(crate) struct Template<'t>(Vec<Part<'t>>);

enum Part<'t> {
    Text(&'t str),
    Year,
    Month,
    /// The number, with zeros at the start up to this length.
    Number(usize),
}

impl<'t> Template<'t> {
    pub(crate) fn new(text: &'t str) -> Input<Self> {
        let wrong = |why: &str| {
            Err(InputError::new(format!("'{text}' is not a template for numbers: {why}"))
                .hint(EXAMPLE))
        };
        if text.len() > MAX_TEMPLATE || text.contains(char::is_control) || text.trim() != text {
            return wrong("it is too long, or has a space at the start or the end");
        }
        let mut parts = Vec::new();
        let mut rest = text;
        while !rest.is_empty() {
            let end = rest.find(['{', '}']).unwrap_or(rest.len());
            if end > 0 {
                parts.push(Part::Text(&rest[..end]));
                rest = &rest[end..];
                continue;
            }
            let Some((name, after)) = rest.strip_prefix('{').and_then(|r| r.split_once('}')) else {
                return wrong("a { or } has no partner");
            };
            parts.push(match name {
                "year" => Part::Year,
                "month" => Part::Month,
                zeros if !zeros.is_empty() && zeros.bytes().all(|b| b == b'0') => {
                    Part::Number(zeros.len())
                }
                _ => return wrong("it can have {year}, {month} and zeros such as {0000}"),
            });
            rest = after;
        }
        let count = |is: fn(&Part<'_>) -> bool| parts.iter().filter(|part| is(part)).count();
        let years = count(|part| matches!(part, Part::Year));
        let months = count(|part| matches!(part, Part::Month));
        let Some(number) = parts.iter().position(|part| matches!(part, Part::Number(_))) else {
            return wrong("it needs zeros such as {0000} for the number");
        };
        if count(|part| matches!(part, Part::Number(1..=MAX_DIGITS))) != 1
            || years > 1
            || months > 1
        {
            return wrong("each part can be there only once, with at most 12 zeros");
        }
        if months > years {
            return wrong("with {month} it also needs {year}, or the numbers repeat each year");
        }
        // The end of the number must be clear, or two records could get the same text.
        let is_clear = match parts.get(number + 1) {
            None => true,
            Some(Part::Text(text)) => !text.starts_with(|c: char| c.is_ascii_digit()),
            Some(_) => false,
        };
        if !is_clear {
            return wrong("after the number there must be a character that is not a digit");
        }
        Ok(Self(parts))
    }

    /// The part of the date that is in the text. The numbers start again with each period.
    fn period(&self, date: Date) -> String {
        let (year, month, _) = date.parts();
        let has_month = self.0.iter().any(|part| matches!(part, Part::Month));
        match self.0.iter().any(|part| matches!(part, Part::Year)) {
            true if has_month => format!("{year:04}-{month:02}"),
            true => format!("{year:04}"),
            false => String::new(),
        }
    }

    fn text(&self, period: &str, number: u64) -> String {
        let (year, month) = period.split_once('-').unwrap_or((period, ""));
        let part = |part: &Part<'_>| match part {
            Part::Text(text) => (*text).to_owned(),
            Part::Year => year.to_owned(),
            Part::Month => month.to_owned(),
            Part::Number(digits) => format!("{number:0digits$}"),
        };
        self.0.iter().map(part).collect()
    }

    /// Finds the period and the number in a text. Other texts give `None`.
    pub(crate) fn read(&self, text: &str) -> Option<(String, u64)> {
        let (mut year, mut month, mut number) = ("", "", 0);
        let mut rest = text;
        for part in &self.0 {
            let length = match part {
                Part::Text(text) => {
                    rest = rest.strip_prefix(text)?;
                    continue;
                }
                Part::Year => 4,
                Part::Month => 2,
                Part::Number(_) => rest.bytes().take_while(u8::is_ascii_digit).count(),
            };
            let (digits, after) = rest.split_at_checked(length)?;
            if !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            match part {
                Part::Year => year = digits,
                Part::Month => month = digits,
                _ => number = digits.parse().ok()?,
            }
            rest = after;
        }
        let period = if month.is_empty() { year.to_owned() } else { format!("{year}-{month}") };
        (number > 0 && self.text(&period, number) == text).then_some((period, number))
    }
}

impl Field {
    /// Gives each new record the next number, see [`Writer::set_numbers`]. The field is unique.
    pub fn auto(mut self, template: impl Into<String>) -> Self {
        self.auto = Some(template.into());
        self.unique()
    }

    pub(crate) fn check_auto(&self) -> Input<()> {
        let Some(template) = &self.auto else { return Ok(()) };
        Template::new(template)?;
        let name = &self.name;
        if self.ty != Type::String {
            return Err(InputError::new(format!("'{name}' is a {}", self.ty))
                .hint("only a string field can have automatic numbers"));
        }
        if !self.unique || self.default.is_some() {
            return Err(InputError::new(format!(
                "'{name}' has automatic numbers, so it is unique and has no default"
            )));
        }
        Ok(())
    }
}

/// The last numbers that a transaction gave: for a collection, a field and a period.
pub(crate) type Numbers = BTreeMap<(usize, usize, String), u64>;

fn counters(collection: &Collection, field: usize) -> String {
    format!("number/{}/{field}/", collection.number)
}

impl Writer<'_> {
    /// Gives each new record the next number for this text field, for example with the template
    /// `INV-{year}-{0000}`. The numbers start again when the year or the month in the text changes.
    /// `None` stops the numbers and keeps the texts.
    ///
    /// The records keep their texts. The next number comes after the highest one that is in the
    /// records with the same template.
    pub fn set_numbers(
        &mut self,
        collection: &str,
        field: &str,
        template: Option<&str>,
    ) -> Result<()> {
        let c = self.catalog.position(collection)?;
        let f = self.catalog.collections[c].field(field)?;
        let old = self.catalog.collections[c].fields[f].clone();
        let auto = template.map(str::to_owned);
        if auto == old.auto {
            return Ok(());
        }
        let unique = old.unique || auto.is_some();
        let new = Field { auto, unique, indexed: old.indexed || unique, ..old };
        new.check_rules()?;
        if unique && !old.unique {
            self.create_index(collection, field)?;
            self.write_index(c, f)?;
            self.find_repeated(c, f)?;
        }
        self.forget_numbers(c, f)?;
        if let Some(template) = template {
            for (period, last) in self.highest_numbers(c, f, &Template::new(template)?)? {
                self.numbers.insert((c, f, period), last);
            }
        }
        self.catalog.collections[c].fields[f] = new;
        self.change_schema();
        self.use_rules(c)
    }

    /// The automatic numbers of a record: the names of the fields and the texts.
    pub fn numbers_of(&self, collection: &str, id: u64) -> Result<Vec<(String, String)>> {
        let c = self.catalog.position(collection)?;
        let fields = &self.catalog.collections[c].fields;
        if fields.iter().all(|field| field.auto.is_none()) {
            return Ok(Vec::new());
        }
        let values = self.load(c, id)?;
        let numbers =
            fields.iter().zip(values).filter(|(f, value)| f.auto.is_some() && !value.is_null());
        Ok(numbers.map(|(field, value)| (field.name.clone(), value.to_string())).collect())
    }

    fn forget_numbers(&mut self, c: usize, f: usize) -> Result<()> {
        self.numbers.retain(|(c2, f2, _), _| (*c2, *f2) != (c, f));
        let start = counters(&self.catalog.collections[c], f).into_bytes();
        let end = keys::successor(start.clone());
        let mut old = Vec::new();
        let tree = self.txn.tree(SCHEMA_TREE)?;
        let mut range = tree.range(&start, end.as_deref(), Direction::Forward)?;
        while let Some(entry) = range.next_entry()? {
            old.push(entry.key().to_vec());
        }
        for key in old {
            self.txn.delete(SCHEMA_TREE, &key)?;
        }
        Ok(())
    }

    fn highest_numbers(
        &self,
        c: usize,
        f: usize,
        template: &Template<'_>,
    ) -> Result<BTreeMap<String, u64>> {
        let mut highest = BTreeMap::new();
        let records = self.txn.tree(&self.catalog.collections[c].records_tree())?;
        let mut range = records.range(&[], None, Direction::Forward)?;
        while let Some(entry) = range.next_entry()? {
            let bytes = entry.value()?;
            if let Value::Str(text) = Reader::new(&bytes, 0).nth(f)?
                && let Some((period, number)) = template.read(&text)
            {
                let last = highest.entry(period).or_insert(0);
                *last = number.max(*last);
            }
        }
        Ok(highest)
    }

    /// Finds the numbers for a new record. They count only after [`Writer::use_numbers`], so a
    /// record that is not valid takes none.
    pub(crate) fn next_numbers(
        &self,
        c: usize,
        values: &mut [Value<'_>],
    ) -> Result<Vec<(usize, String, u64)>> {
        let collection = &self.catalog.collections[c];
        let mut used = Vec::new();
        for (f, (field, value)) in collection.fields.iter().zip(values).enumerate() {
            let Some(template) = &field.auto else { continue };
            if !value.is_null() {
                return Err(InputError::new(format!(
                    "'{}' gets its number automatically",
                    field.name
                ))
                .hint("write the record without this field")
                .into());
            }
            let template = Template::new(template)?;
            let period = template.period(self.catalog.zone()?.today());
            let last = match self.numbers.get(&(c, f, period.clone())) {
                Some(last) => *last,
                None => {
                    let key = counters(collection, f) + &period;
                    let stored = self.txn.tree(SCHEMA_TREE)?.get(key.as_bytes())?;
                    stored.map_or(Ok(0), |bytes| decode_u64(&bytes))?
                }
            };
            let number = last.checked_add(1).ok_or_else(damaged_schema)?;
            *value = Value::Str(template.text(&period, number).into());
            used.push((f, period, number));
        }
        Ok(used)
    }

    pub(crate) fn use_numbers(&mut self, c: usize, used: Vec<(usize, String, u64)>) {
        self.numbers.extend(used.into_iter().map(|(f, period, number)| ((c, f, period), number)));
    }

    /// Writes the counters into the transaction.
    pub(crate) fn save_numbers(&mut self) -> Result<()> {
        for ((c, f, period), last) in std::mem::take(&mut self.numbers) {
            let key = counters(&self.catalog.collections[c], f) + &period;
            self.txn.put(SCHEMA_TREE, key.as_bytes(), &last.to_le_bytes())?;
        }
        Ok(())
    }
}

/// Fails when a change writes to an automatic number.
pub(crate) fn check_update(fields: &[Field], old: &[Value<'_>], new: &[Value<'_>]) -> Input<()> {
    for (field, (old, new)) in fields.iter().zip(old.iter().zip(new)) {
        if field.auto.is_some() && old != new {
            return Err(InputError::new(format!("the number in '{}' cannot change", field.name)));
        }
    }
    Ok(())
}

/// Fails for a record with an automatic number: without it, the numbers would have a gap.
pub(crate) fn check_delete(collection: &Collection, id: u64, values: &[Value<'_>]) -> Input<()> {
    let has_number =
        |(field, value): &(&Field, &Value<'_>)| field.auto.is_some() && !value.is_null();
    let Some((_, number)) = collection.fields.iter().zip(values).find(has_number) else {
        return Ok(());
    };
    let name = &collection.name;
    Err(InputError::new(format!("{name} {id} has the number {number}, so it cannot be deleted"))
        .hint("the numbers would have a gap: mark the record instead, for example with a status 'void'"))
}

/// Checks that no record has a number that the counter did not reach yet.
pub(crate) fn check_numbers(
    snapshot: &Snapshot,
    collection: &Collection,
    values: &[Value<'_>],
    last: &mut Numbers,
) -> Result<bool> {
    for (f, (field, value)) in collection.fields.iter().zip(values).enumerate() {
        let (Some(template), Value::Str(text)) = (&field.auto, value) else { continue };
        let Some((period, number)) = Template::new(template)?.read(text) else { continue };
        let key = counters(collection, f) + &period;
        let last = match last.entry((0, f, period)) {
            std::collections::btree_map::Entry::Occupied(entry) => *entry.get(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                let stored = snapshot.tree(SCHEMA_TREE)?.get(key.as_bytes())?;
                *entry.insert(stored.map_or(Ok(0), |bytes| decode_u64(&bytes))?)
            }
        };
        if number > last {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_gives_its_period_and_number_back() {
        let date = Date::from_days(20_789).unwrap();
        assert_eq!(date.parts(), (2026, 12, 2));
        for (template, text, period) in [
            ("INV-{year}-{0000}", "INV-2026-0042", "2026"),
            ("{year}{month}{000}", "202612042", "2026-12"),
            ("R{0}/{month}.{year}", "R42/12.2026", "2026-12"),
            ("é{00000}é", "é00042é", ""),
        ] {
            let template = Template::new(template).unwrap();
            assert_eq!(template.period(date), period);
            assert_eq!(template.text(period, 42), text);
            assert_eq!(template.read(text), Some((period.to_owned(), 42)));
            let long = template.text(period, 1_234_567);
            assert_eq!(template.read(&long), Some((period.to_owned(), 1_234_567)));
        }
        let template = Template::new("INV-{year}-{0000}").unwrap();
        for text in
            ["", "INV-2026-", "INV-2026-042", "INV-2026-00042", "INV-2026-0000", "INV-é26-0001"]
        {
            assert_eq!(template.read(text), None, "{text}");
        }
    }

    #[test]
    fn a_template_that_could_repeat_a_text_is_an_error() {
        for text in [
            "",
            "INV",
            "INV-{year}",
            "{0000",
            "0}",
            "{day}{0}",
            "{0}{0}",
            "{0}5",
            "{0}{year}",
            "{month}-{0}",
            "{year}{year}{0}",
            "{0000000000000}",
            " {0}",
        ] {
            assert!(Template::new(text).is_err(), "{text}");
        }
    }
}
