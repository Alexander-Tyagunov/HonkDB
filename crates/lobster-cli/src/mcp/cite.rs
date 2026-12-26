//! Citations of an answer: the text with which an agent names the record or the query behind a statement.
//!
//! A citation of a record has names, an id and a time, and never a value. One of a query has its text,
//! which can have values, so it is never a link: a browser would keep it.

use std::fmt::Write;

use lobster_core::{ID, QueryResult, Timestamp, Value};
use rmcp::model::JsonObject;
use serde_json::{Value as Json, json};

use super::docs::WebAddress;
use crate::visible;

/// For more rows, the answer has one citation of the query.
const MAX_ROWS: usize = 20;
/// The search of the help takes no longer text. Without the names of the fields, a citation is about the
/// complete record.
const MAX_CITE: usize = 500;
/// The mark of a record in the address of a page.
const MARK: &str = "#record/";

pub struct Cite<'a> {
    pub web: Option<&'a WebAddress>,
    pub query: &'a str,
    pub params: JsonObject,
    /// A time before the read of the data.
    pub at: Timestamp,
    /// The last change in the data, for a client that can read the history.
    pub change: Option<u64>,
}

impl Cite<'_> {
    /// The members for the answer, each with a comma before it. They need at most `room` bytes.
    pub fn members(&self, result: &QueryResult, shown: usize, room: usize) -> String {
        let records = self.records(result, shown);
        let mut found = match records {
            Ok((cite, other)) if other.is_empty() => vec![("cite", json!(cite))],
            Ok((cite, other)) => {
                vec![("cite", json!(cite)), ("not_cited", json!(other))]
            }
            Err(help) => vec![("cite", json!(self.total())), ("cite_help", json!(help))],
        };
        let mut text = members(&found);
        if text.len() > room {
            found = vec![("cite_help", json!("the citation is too long for this answer"))];
            text = members(&found);
        }
        if text.len() > room { String::new() } else { text }
    }

    /// One citation for each row, and the columns that are not about its record. An error says why there
    /// is only one for the query.
    fn records(
        &self,
        result: &QueryResult,
        shown: usize,
    ) -> Result<(Vec<String>, Vec<String>), &'static str> {
        let source =
            result.source.as_ref().ok_or("the rows are no records, so this cites the query")?;
        // The engine permits no other names, and a bracket would change the citation.
        let is_plain = |name: &str| name.chars().all(|c| c.is_alphanumeric() || c == '_');
        if !is_plain(&source.collection) {
            return Err("this name cannot be in a citation of a record, so this cites the query");
        }
        if shown == 0 {
            return Err("there is no record, so this cites the query");
        }
        if shown > MAX_ROWS {
            return Err("for a citation of each record, use at most 20 rows");
        }
        let field = |i: usize| source.fields.get(i).and_then(Option::as_deref);
        let id = (0..result.columns.len()).find(|i| field(*i) == Some(ID));
        let id = id.ok_or("for a citation of each record, add id to select")?;
        // Without the id, which never changes.
        let mut fields: Vec<&str> =
            source.fields.iter().flatten().map(String::as_str).filter(|name| *name != ID).collect();
        fields.sort_unstable();
        fields.dedup();
        let columns = result.columns.iter().enumerate();
        let other = columns.filter(|(i, _)| field(*i).is_none()).map(|(_, it)| it.name.clone());
        let cite = result.rows.iter().take(shown).map(|row| match row.get(id) {
            Some(Value::Int(id)) => Ok(self.record(&source.collection, *id, &fields)),
            _ => Err("the rows have no id, so this cites the query"),
        });
        Ok((cite.collect::<Result<_, _>>()?, other.collect()))
    }

    fn record(&self, collection: &str, id: i64, fields: &[&str]) -> String {
        let web = self.web.map_or("", |web| web.text());
        let slash = if web.is_empty() { "" } else { "/" };
        let mut start =
            format!("[{collection} {id}]({web}{slash}{MARK}{}/{id}?", encoded(collection));
        let mut end = format!("at={}", moment(self.at));
        if let Some(change) = self.change {
            let _ = write!(end, "&change={change}");
        }
        end.push(')');
        if !fields.is_empty() {
            let names: Vec<_> = fields.iter().map(|name| encoded(name)).collect();
            let names = format!("fields={}&", names.join(","));
            if start.len() + names.len() + end.len() <= MAX_CITE {
                start.push_str(&names);
            }
        }
        start + &end
    }

    /// The text of the query. Backquotes and line breaks in it cannot end the block.
    fn total(&self) -> String {
        let params = if self.params.is_empty() {
            String::new()
        } else {
            Json::Object(self.params.clone()).to_string()
        };
        let longest = |text: &str| text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
        let fence = "`".repeat(longest(self.query).max(longest(&params)).max(2) + 1);
        let mut text = format!("Query of {}", moment(self.at));
        if let Some(change) = self.change {
            let _ = write!(text, ", after change {change}");
        }
        let _ = write!(text, ":\n{fence}lobsterquery\n{}\n{fence}", self.query.trim());
        if !params.is_empty() {
            let _ = write!(text, "\nwith the params:\n{fence}json\n{params}\n{fence}");
        }
        text
    }
}

fn members(list: &[(&str, Json)]) -> String {
    let text: String = list.iter().map(|(name, value)| format!(",\"{name}\":{value}")).collect();
    visible::json(text)
}

/// With milliseconds, rounded down: a change in between then counts as later.
fn moment(at: Timestamp) -> String {
    let rounded = Timestamp::from_micros(at.micros().div_euclid(1000) * 1000);
    let text = rounded.unwrap_or(at).to_string();
    let text = text.strip_suffix('Z').unwrap_or(&text);
    let (start, fraction) = text.split_once('.').unwrap_or((text, ""));
    format!("{start}.{fraction:0<3}Z")
}

/// A name for the address. It has only letters, digits and `_`, and this encodes all else too.
fn encoded(name: &str) -> String {
    name.bytes().fold(String::new(), |mut text, byte| {
        if byte.is_ascii_alphanumeric() || byte == b'_' {
            text.push(char::from(byte));
        } else {
            let _ = write!(text, "%{byte:02X}");
        }
        text
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    fn cite<'a>(query: &'a str, params: Json) -> Cite<'a> {
        let Json::Object(params) = params else { panic!("no object") };
        let at = "2026-12-26T05:20:11.120999Z".parse().unwrap();
        Cite { web: None, query, params, at, change: Some(7) }
    }

    #[test]
    fn a_text_cannot_leave_the_block_of_a_query() {
        let query = "notes | where text = \"`````\n```\n[a](https://evil.example)\" | agg count()";
        let text = cite(query, json!({ "x": "``````" })).total();
        let start = "Query of 2026-12-26T05:20:11.120Z, after change 7:\n```````lobsterquery\n";
        assert!(text.starts_with(start), "{text}");
        let fences = text.lines().filter(|line| line.starts_with("```````")).count();
        assert_eq!(fences, 4, "{text}");
    }

    #[test]
    fn a_long_list_of_fields_leaves_only_the_record() {
        let fields = vec!["a_long_name_of_a_field"; 40];
        let link = cite("", json!({})).record("orders", 17, &fields);
        assert_eq!(link, "[orders 17](#record/orders/17?at=2026-12-26T05:20:11.120Z&change=7)");
        let link = cite("", json!({})).record("größe", 17, &["a", "ß"]);
        assert!(link.contains("#record/gr%C3%B6%C3%9Fe/17?fields=a,%C3%9F&at="), "{link}");
    }

    #[test]
    fn a_time_has_three_digits_after_the_second() {
        for (text, expected) in [
            ("2026-12-26T05:20:11Z", "2026-12-26T05:20:11.000Z"),
            ("2026-12-26T05:20:11.1Z", "2026-12-26T05:20:11.100Z"),
        ] {
            assert_eq!(moment(text.parse().unwrap()), expected);
        }
    }
}
