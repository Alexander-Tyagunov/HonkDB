//! The history as JSON.

use std::collections::HashSet;

use lobster_core::{ChangeInfo, History, InputError, Result, Snapshot, State};
use serde::{Deserialize, Serialize};

use super::values::{self, Encoder, Form, quoted};

/// The most lines or records in one answer.
const MAX_LINES: usize = 1000;
pub const DEFAULT_LINES: usize = 50;

/// Which part of the history to show. Without a field, it is the log of the last changes.
#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// With `id`: the changes of one record.
    pub collection: Option<String>,
    #[serde(default, deserialize_with = "values::id::optional")]
    pub id: Option<u64>,
    /// The records of this change.
    pub change: Option<u64>,
    /// Only changes before this one.
    pub before: Option<u64>,
    pub limit: Option<usize>,
}

impl Request {
    /// Returns the answer for the owner as JSON, with the newest change first.
    pub fn answer(&self, snapshot: &Snapshot) -> Result<String> {
        self.answer_as(snapshot, Form::default(), true)
    }

    /// The same in another form. Only the owner sees the old names in the lines about renames.
    pub fn answer_as(&self, snapshot: &Snapshot, form: Form, is_owner: bool) -> Result<String> {
        let info = |change: &ChangeInfo| info(change, is_owner);
        if self.limit == Some(0) {
            return Err(InputError::new("limit must be 1 or more").into());
        }
        let limit = self.limit.unwrap_or(DEFAULT_LINES).min(MAX_LINES);
        let mut lines = Lines::within(form.max);
        let mut encoder = Encoder::new(snapshot.catalog(), form);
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
                    let line = difference(
                        &mut encoder,
                        &record.collection,
                        Some(record.id),
                        before,
                        after,
                    )?;
                    lines.add(line, limit);
                }
                lines.more += change.records.saturating_sub(lines.count());
                let types = encoder.types();
                let info = info(&change);
                Ok(format!("{{{info},{types}{}", &lines.answer("states")[1..]))
            }
            (Some(collection), Some(id), None, None) => {
                for record in snapshot.record_history(collection, id, limit)? {
                    let (before, after) =
                        sides(&mut encoder, collection, record.before, record.after)?;
                    let info = info(&record.change);
                    lines.add(format!(r#"{{{info},"before":{before},"after":{after}}}"#), limit);
                }
                Ok(format!("{{{}{}", encoder.types(), &lines.answer("changes")[1..]))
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
    /// `max` is the number of bytes.
    pub fn within(max: usize) -> Self {
        Self { lines: Vec::new(), bytes: 0, max, more: 0 }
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
fn info(change: &ChangeInfo, is_owner: bool) -> String {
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
    if is_owner && !change.renamed.is_empty() {
        out.push_str(&format!(r#","renamed":{}"#, serde_json::json!(change.renamed)));
    }
    out
}

/// A record before and after a change, as JSON. A changed record has only the fields that differ.
pub fn difference(
    encoder: &mut Encoder<'_>,
    collection: &str,
    id: Option<u64>,
    before: State,
    after: State,
) -> Result<String> {
    let (before, after) = sides(encoder, collection, before, after)?;
    let id = id.map(|id| format!(r#""id":{},"#, encoder.form.id(id))).unwrap_or_default();
    let collection = quoted(collection);
    Ok(format!(r#"{{"collection":{collection},{id}"before":{before},"after":{after}}}"#))
}

fn sides(
    encoder: &mut Encoder<'_>,
    collection: &str,
    before: State,
    after: State,
) -> Result<(String, String)> {
    let (before, after) = match (before, after) {
        (State::Record(before), State::Record(after)) => {
            let mut before = encoder.values(collection, before)?;
            let mut after = encoder.values(collection, after)?;
            let old: HashSet<_> = before.iter().cloned().collect();
            let new: HashSet<_> = after.iter().cloned().collect();
            before.retain(|field| !new.contains(field));
            after.retain(|field| !old.contains(field));
            (encoder.object(collection, &before), encoder.object(collection, &after))
        }
        (before, after) => (side(encoder, collection, before)?, side(encoder, collection, after)?),
    };
    Ok((before, after))
}

fn side(encoder: &mut Encoder<'_>, collection: &str, state: State) -> Result<String> {
    Ok(match state {
        State::Absent => "null".to_owned(),
        State::Record(fields) => {
            let fields = encoder.values(collection, fields)?;
            encoder.object(collection, &fields)
        }
        State::Purged => r#""purged""#.to_owned(),
    })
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
