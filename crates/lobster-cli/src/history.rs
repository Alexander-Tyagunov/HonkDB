//! The history as JSON.

use std::collections::HashSet;

use lobster_core::{
    ChangeInfo, FullRecord, History, InputError, Snapshot, State, Value, write_json_text,
};
use serde::Deserialize;
use serde_json::Value as Json;

/// The most lines or records in one answer.
const MAX_LINES: usize = 1000;
pub const DEFAULT_LINES: usize = 50;
const MAX_BYTES: usize = 256 << 10;

/// How an answer shows records.
#[derive(Clone, Copy)]
pub struct Form {
    /// After this many bytes, an answer gets no more records.
    pub max: usize,
    /// Integers, decimals and ids are texts, see `Value::write_exact_json`.
    pub is_exact: bool,
}

impl Default for Form {
    fn default() -> Self {
        Self { max: MAX_BYTES, is_exact: false }
    }
}

impl Form {
    pub fn id(self, id: u64) -> Json {
        if self.is_exact { id.to_string().into() } else { id.into() }
    }

    pub fn value(self, value: &Value<'_>) -> String {
        let mut out = String::new();
        if self.is_exact {
            value.write_exact_json(&mut out);
        } else {
            value.write_json(&mut out);
        }
        out
    }
}

/// Which part of the history to show. Without a field, it is the log of the last changes.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// With `id`: the changes of one record.
    pub collection: Option<String>,
    pub id: Option<u64>,
    /// The records of this change.
    pub change: Option<u64>,
    /// Only changes before this one.
    pub before: Option<u64>,
    pub limit: Option<usize>,
}

impl Request {
    /// Returns the answer as JSON, with the newest change first.
    pub fn answer(&self, snapshot: &Snapshot) -> lobster_core::Result<String> {
        self.answer_as(snapshot, Form::default())
    }

    pub fn answer_as(&self, snapshot: &Snapshot, form: Form) -> lobster_core::Result<String> {
        let limit = self.limit.unwrap_or(DEFAULT_LINES).min(MAX_LINES);
        let mut lines = Lines::within(form.max);
        match (&self.collection, self.id, self.change, self.before) {
            (None, None, None, before) => {
                for change in snapshot.changes(before, limit)? {
                    lines.add(format!("{{{}}}", info(&change)), limit);
                }
                Ok(lines.answer("changes"))
            }
            (None, None, Some(number), None) => {
                let change = snapshot.change(number)?;
                for record in snapshot.changed_records(number, limit)? {
                    let (before, after) = (record.before, record.after);
                    let line = difference(&record.collection, record.id, before, after, form);
                    lines.add(line, limit);
                }
                lines.more += change.records.saturating_sub(lines.count());
                Ok(format!("{{{},{}", info(&change), &lines.answer("states")[1..]))
            }
            (Some(collection), Some(id), None, None) => {
                for record in snapshot.record_history(collection, id, limit)? {
                    let (before, after) = sides(record.before, record.after, form);
                    let info = info(&record.change);
                    lines.add(format!(r#"{{{info},"before":{before},"after":{after}}}"#), limit);
                }
                Ok(lines.answer("changes"))
            }
            _ => Err(InputError::new("give a change, or a collection and an id, or none of them")
                .hint("before is only for the log of all changes")
                .into()),
        }
    }
}

/// Parts of an answer up to a limit.
pub struct Lines {
    lines: Vec<String>,
    bytes: usize,
    max: usize,
    more: u64,
}

impl Lines {
    pub fn within(max: usize) -> Self {
        Self { lines: Vec::new(), bytes: 0, max: max.min(MAX_BYTES), more: 0 }
    }

    pub fn add(&mut self, line: String, limit: usize) {
        if self.more > 0 || self.lines.len() == limit || self.bytes + line.len() > self.max {
            self.more += 1;
            return;
        }
        self.bytes += line.len();
        self.lines.push(line);
    }

    pub fn count(&self) -> u64 {
        self.lines.len() as u64 + self.more
    }

    /// An object with the list, and the number of the parts that are not in it.
    pub fn answer(self, name: &str) -> String {
        format!(r#"{{"{name}":[{}],"more":{}}}"#, self.lines.join(","), self.more)
    }
}

/// The members of a JSON object with the log line of a change.
fn info(change: &ChangeInfo) -> String {
    let mut out = format!(r#""change":{},"at":"{}""#, change.number, change.at);
    for (name, text) in [("by", &change.by), ("reason", &change.reason)] {
        if let Some(text) = text {
            out.push_str(&format!(r#","{name}":{}"#, quoted(text)));
        }
    }
    if let Some(number) = change.undoes {
        out.push_str(&format!(r#","undoes":{number}"#));
    }
    out.push_str(&format!(r#","records":{}"#, change.records));
    if change.schema {
        out.push_str(r#","schema":true"#);
    }
    out
}

/// A record before and after a change, as JSON. A changed record has only the fields that differ.
pub fn difference(collection: &str, id: u64, before: State, after: State, form: Form) -> String {
    let (before, after) = sides(before, after, form);
    let (collection, id) = (quoted(collection), form.id(id));
    format!(r#"{{"collection":{collection},"id":{id},"before":{before},"after":{after}}}"#)
}

fn sides(before: State, after: State, form: Form) -> (String, String) {
    match (before, after) {
        (State::Record(before), State::Record(after)) => {
            let (mut before, mut after) = (as_json(before, form), as_json(after, form));
            let old: HashSet<_> = before.iter().cloned().collect();
            let new: HashSet<_> = after.iter().cloned().collect();
            before.retain(|field| !new.contains(field));
            after.retain(|field| !old.contains(field));
            (object(&before), object(&after))
        }
        (before, after) => (side(before, form), side(after, form)),
    }
}

fn side(state: State, form: Form) -> String {
    match state {
        State::Absent => "null".to_owned(),
        State::Record(fields) => object(&as_json(fields, form)),
        State::Purged => r#""purged""#.to_owned(),
    }
}

/// The name and the JSON text of each value. A decimal as a JSON number type could lose digits.
fn as_json(record: FullRecord, form: Form) -> Vec<(String, String)> {
    record.into_iter().map(|(name, value)| (name, form.value(&value))).collect()
}

fn object(fields: &[(String, String)]) -> String {
    let fields: Vec<_> =
        fields.iter().map(|(name, value)| format!("{}:{value}", quoted(name))).collect();
    format!("{{{}}}", fields.join(","))
}

fn quoted(text: &str) -> String {
    let mut out = String::new();
    write_json_text(text, &mut out);
    out
}

/// One line for people and agents.
pub fn setting(history: Option<History>) -> String {
    match history {
        None => "the database keeps no history".to_owned(),
        Some(History { days: None }) => "the database keeps its history forever".to_owned(),
        Some(History { days: Some(days) }) => {
            format!("the database keeps its history for {days} days")
        }
    }
}
