//! What an agent cites: a record, or the query of a total. A person pastes it.
//!
//! A citation has names, an id and a time, and no value. Anyone can write one, so nothing here runs a
//! query from a citation: only a person does that, after a look at it.

use std::fmt::Write;

use eframe::egui::{Context, Event, RichText, Ui};
use honk_core::{Catalog, Error, QueryOptions, Timestamp, Value, is_invisible};

use crate::data::{Database, Snapshot};
use crate::grid;
use crate::task::{Task, finished};
use crate::theme::palette;
use crate::ui::card;

const MARK: &str = "#record/";
/// The most bytes of the address in a citation.
const LONGEST: usize = 512;
const LARGEST_ID: u64 = i64::MAX as u64 - 1;

/// For a wrong citation, and for a collection that does not exist.
pub const NO_RECORD: &str = "This is no citation of a record in this database.";

/// The citation of a record, such as
/// `[orders 17](#record/orders/17?fields=total&at=2026-12-26T05:20:11.123Z&change=12)`.
#[derive(Clone, Debug, PartialEq)]
pub struct Citation {
    pub collection: String,
    pub id: u64,
    /// `None` cites the complete record.
    fields: Option<Vec<String>>,
    at: Timestamp,
    change: Option<u64>,
}

impl Citation {
    /// Returns `true` when a text looks like the citation of a record. It can still be a wrong one.
    pub fn is_in(text: &str) -> bool {
        text.contains(MARK)
    }

    /// The citation in a pasted text, when its collection is in this database.
    pub fn find(text: &str, catalog: &Catalog) -> Option<Self> {
        let text = &text[text.find(MARK)?..];
        let end = text.find(|c: char| c.is_whitespace() || "()[]".contains(c));
        let citation = Self::read(&text[..end.unwrap_or(text.len())])?;
        catalog.collection(&citation.collection).ok()?;
        Some(citation)
    }

    fn read(address: &str) -> Option<Self> {
        if address.len() > LONGEST {
            return None;
        }
        let (place, rest) = address.strip_prefix(MARK)?.split_once('?')?;
        let (collection, id) = place.split_once('/')?;
        let (mut fields, mut at, mut change) = (None, None, None);
        for part in rest.split('&') {
            let (key, value) = part.split_once('=')?;
            let is_new = match key {
                "fields" => {
                    let names = value.split(',').map(decoded).collect::<Option<Vec<_>>>()?;
                    fields.replace(names).is_none()
                }
                "at" => at.replace(moment(value)?).is_none(),
                "change" => change.replace(number(value)?).is_none(),
                _ => false,
            };
            if !is_new {
                return None;
            }
        }
        let id = number(id).filter(|id| (1..=LARGEST_ID).contains(id))?;
        Some(Self { collection: decoded(collection)?, id, fields, at: at?, change })
    }
}

/// Digits only: `parse` also takes a plus sign.
fn number(text: &str) -> Option<u64> {
    text.bytes().all(|b| b.is_ascii_digit()).then(|| text.parse().ok())?
}

/// The one form of a time in a citation: UTC with milliseconds.
fn moment(text: &str) -> Option<Timestamp> {
    let form = "0000-00-00T00:00:00.000Z";
    let fits = |(c, form): (u8, u8)| if form == b'0' { c.is_ascii_digit() } else { c == form };
    let is_right = text.len() == form.len() && text.bytes().zip(form.bytes()).all(fits);
    is_right.then(|| text.parse().ok())?
}

/// The text of a part of an address.
fn decoded(text: &str) -> Option<String> {
    let mut parts = text.split('%');
    let mut bytes = parts.next()?.as_bytes().to_vec();
    for part in parts {
        let (code, rest) = part.split_at_checked(2)?;
        if !code.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        bytes.push(u8::from_str_radix(code, 16).ok()?);
        bytes.extend(rest.bytes());
    }
    String::from_utf8(bytes).ok().filter(|text| !text.is_empty())
}

/// The query of a total, and its params as JSON.
#[derive(Clone, Debug, PartialEq)]
pub struct CitedQuery {
    pub text: String,
    pub params: Option<String>,
}

impl CitedQuery {
    /// Reads the citation of a query. The marks around the query are longer than each row of
    /// backquotes in it, so the first such mark is its end.
    pub fn read(text: &str) -> Option<Self> {
        let text = text.replace("\r\n", "\n");
        let (first, rest) = text.trim().split_once('\n')?;
        if !first.starts_with("Query of ") || !first.ends_with(':') {
            return None;
        }
        let after = rest.trim_start_matches('`');
        let fence = &rest[..rest.len() - after.len()];
        if fence.len() < 3 {
            return None;
        }
        let end = format!("\n{fence}");
        let (query, rest) = after.strip_prefix("honkquery\n")?.split_once(&end)?;
        let params = if rest.is_empty() {
            None
        } else {
            let start = format!("\nwith the params:\n{fence}json\n");
            Some(rest.strip_prefix(&start)?.strip_suffix(&end)?.to_owned())
        };
        Some(Self { text: query.to_owned(), params })
    }

    /// Takes a pasted citation of a query from the input, before a text field gets it. A field with
    /// one line would lose the line breaks, and then a comment has no end.
    pub fn pasted(ctx: &Context) -> Option<Self> {
        ctx.input_mut(|i| {
            let read = |event: &Event| match event {
                Event::Paste(text) => Self::read(text),
                _ => None,
            };
            let (at, query) =
                i.events.iter().enumerate().find_map(|(at, event)| Some((at, read(event)?)))?;
            i.events.remove(at);
            Some(query)
        })
    }
}

fn is_hidden(c: char) -> bool {
    is_invisible(c) || (c.is_control() && !"\n\t".contains(c))
}

/// Takes the characters out that nobody can see. Returns `true` when there were some.
pub fn remove_hidden(text: &mut String) -> bool {
    let has_hidden = text.contains(is_hidden);
    if has_hidden {
        text.retain(|c| !is_hidden(c));
    }
    has_hidden
}

/// The text of another person or program, with codes for the characters that nobody can see.
pub fn plain(text: &str) -> String {
    with_codes(text).unwrap_or_else(|| text.to_owned())
}

/// The same for one line. No part of the text is missing.
pub fn plain_line(text: &str) -> String {
    plain(text).replace(['\n', '\t'], " ")
}

/// The text with codes for the characters that nobody can see. `None` when there are none.
pub fn with_codes(text: &str) -> Option<String> {
    if !text.contains(is_hidden) {
        return None;
    }
    let mut out = String::with_capacity(text.len() + 64);
    for c in text.chars() {
        if is_hidden(c) {
            let _ = write!(out, "\\u{{{:x}}}", u32::from(c));
        } else {
            out.push(c);
        }
    }
    Some(out)
}

/// The fields now and at the time of the citation.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Answer {
    Same,
    Changed,
    /// For example, the history begins later, or the database keeps none.
    Unknown,
}

/// The citation of the record in the panel, and if the record changed since then.
pub struct Cited {
    citation: Citation,
    answer: Option<Answer>,
    comparing: Option<Task<Option<Answer>>>,
    /// The last change of the database at the start of the comparison.
    seen: Option<u64>,
}

impl Cited {
    pub fn new(citation: Citation) -> Self {
        Self { citation, answer: None, comparing: None, seen: None }
    }

    /// Returns `true` for a field that the citation names.
    pub fn has(&self, field: &str) -> bool {
        self.citation.fields.iter().flatten().any(|name| name == field)
    }

    #[cfg(test)]
    pub fn is_ready(&self) -> bool {
        self.comparing.is_none()
    }

    /// Says what was cited, and compares again after each change of the database. `collection` is the
    /// name of now.
    pub fn show(&mut self, ui: &mut Ui, db: &Database, snapshot: &Snapshot, collection: &str) {
        let last = snapshot.last_change();
        if self.comparing.is_none() && (self.answer.is_none() || self.seen != last) {
            self.seen = last;
            let (db, citation) = (db.clone(), self.citation.clone());
            let collection = collection.to_owned();
            self.comparing = Some(Task::start(ui.ctx(), move || {
                Some(compare(&db, &collection, &citation).unwrap_or(Answer::Unknown))
            }));
        }
        if let Some(answer) = finished(&mut self.comparing) {
            self.answer = Some(answer.unwrap_or(Answer::Unknown));
        }
        let p = palette(ui);
        let known = names(snapshot.catalog(), collection);
        let cited: Vec<&str> =
            known.iter().map(String::as_str).filter(|name| self.has(name)).collect();
        let what = if cited.is_empty() {
            "The record was cited.".to_owned()
        } else {
            format!("These fields were cited: {}.", cited.join(", "))
        };
        let at = grid::text(&Value::Timestamp(self.citation.at), grid::zone(snapshot));
        let (text, color) = match self.answer {
            None => ("Comparing with that time", p.muted),
            Some(Answer::Same) => ("They have the same values now.", p.ink),
            Some(Answer::Changed) => ("They changed since then.", p.cooked),
            Some(Answer::Unknown) => {
                ("The history does not say if they changed since then.", p.muted)
            }
        };
        card(ui, |ui| {
            ui.label(format!("{what} The answer is from {at}."));
            ui.label(RichText::new(text).color(color));
        });
    }
}

/// The fields of a collection, without the id.
fn names(catalog: &Catalog, collection: &str) -> Vec<String> {
    let Ok(schema) = catalog.collection(collection) else { return Vec::new() };
    let computed = catalog.computed_columns(schema).unwrap_or_default();
    let stored = schema.fields.iter().map(|field| field.name.clone());
    stored.chain(computed.into_iter().map(|column| column.name)).collect()
}

/// Each name in the queries comes from the schema, and the time and the numbers are written again.
///
/// The panel shows the time, and anyone can write a citation. So the number of the change must give the
/// same answer as the time, and a time that is still to come gives none.
fn compare(db: &Database, collection: &str, citation: &Citation) -> Result<Answer, Error> {
    if citation.at > Timestamp::now() {
        return Ok(Answer::Unknown);
    }
    let snapshot = db.read()?;
    let known = names(snapshot.catalog(), collection);
    let names: Vec<&str> = match &citation.fields {
        Some(fields) if !fields.iter().all(|name| known.contains(name)) => {
            return Ok(Answer::Unknown);
        }
        Some(fields) => fields.iter().map(String::as_str).collect(),
        None => known.iter().map(String::as_str).collect(),
    };
    let collection = &snapshot.catalog().collection(collection)?.name;
    let options = QueryOptions::default();
    let read = |source: &str| {
        let query = format!("{source} | where id = {} | select {}", citation.id, names.join(", "));
        snapshot.query(&query, &options)
    };
    let now = read(collection)?;
    let compare = |when: String| {
        let then = read(&format!("{collection} as of {when}"))?;
        Ok::<_, Error>(match (then.rows.as_slice(), now.rows.as_slice()) {
            ([then], [now]) if then == now => Answer::Same,
            ([_], [_]) => Answer::Changed,
            _ => Answer::Unknown,
        })
    };
    let answer = compare(format!("\"{}\"", citation.at))?;
    match citation.change {
        Some(change) if compare(format!("change {change}"))? != answer => Ok(Answer::Unknown),
        _ => Ok(answer),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    const AT: &str = "at=2026-12-26T05:20:11.120Z";

    #[test]
    fn only_the_one_form_of_a_citation_is_read() {
        let citation =
            Citation::read(&format!("#record/gr%C3%B6%C3%9Fe/17?fields=a,%C3%9F&{AT}&change=7"));
        let citation = citation.unwrap();
        assert_eq!((citation.collection.as_str(), citation.id), ("größe", 17));
        assert_eq!(citation.fields.unwrap(), ["a", "ß"]);
        assert_eq!(citation.change, Some(7));
        assert_eq!(citation.at.to_string(), "2026-12-26T05:20:11.12Z");
        for wrong in [
            "#record/orders/17".to_owned(),
            "#record/orders/17?fields=a".to_owned(),
            format!("#record/orders/0?{AT}"),
            format!("#record/orders/+17?{AT}"),
            format!("#record/orders/9223372036854775807?{AT}"),
            format!("#record/orders/17/18?{AT}"),
            format!("#record/orders/17?{AT}&{AT}"),
            format!("#record/orders/17?{AT}&run=1"),
            format!("#record/orders/17?{AT}&change=-1"),
            format!("#record/orders/17?{AT}&change="),
            format!("#record/%zz/17?{AT}"),
            format!("#record/%ff/17?{AT}"),
            format!("#record//17?{AT}"),
            format!("#record/orders/17?{AT}&fields={}", "a".repeat(LONGEST)),
            "#record/orders/17?at=2026-12-26T05:20:11Z".to_owned(),
            "#record/orders/17?at=2026-13-26T05:20:11.120Z".to_owned(),
            "#record/orders/17?at=2026-12-26T05:20:11.120+".to_owned(),
        ] {
            assert_eq!(Citation::read(&wrong), None, "{wrong}");
        }
    }

    #[test]
    fn the_query_of_a_citation_ends_at_its_own_mark() {
        let query = "notes # a ``` b\n| where text = \"```\n```json\" | agg n = count()";
        let text = format!("Query of X, after change 7:\n````honkquery\n{query}\n````");
        let found = CitedQuery::read(&text.replace('\n', "\r\n")).unwrap();
        assert_eq!(found, CitedQuery { text: query.to_owned(), params: None });
        let found = CitedQuery::read(&format!("{text}\nwith the params:\n````json\n{{}}\n````\n"));
        assert_eq!(found.unwrap().params.unwrap(), "{}");
        for wrong in [
            query.to_owned(),
            format!("{text}\nand more"),
            text.replace("Query of", "The query of"),
            text.replace("honkquery", "sql"),
            text.trim_end_matches('`').to_owned(),
        ] {
            assert_eq!(CitedQuery::read(&wrong), None, "{wrong}");
        }
    }

    #[test]
    fn signs_that_nobody_can_see_get_their_codes() {
        assert_eq!(with_codes("orders\n\t| take 1 ✈\u{fe0f}"), None);
        assert_eq!(plain_line("a\u{202e}b\nc"), "a\\u{202e}b c");
        let mut text = "a\u{202e}b\n\u{e0041}✈\u{fe0f}".to_owned();
        assert!(remove_hidden(&mut text) && !remove_hidden(&mut text));
        assert_eq!(text, "ab\n✈\u{fe0f}");
        let shown = with_codes("a\u{202e}b\u{1b}c").unwrap();
        assert_eq!(shown, r"a\u{202e}b\u{1b}c");
    }
}
