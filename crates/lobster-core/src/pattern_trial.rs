//! A dry run of a pattern on the values of a field, before somebody makes a rule from it.

use std::time::Instant;

use crate::error::InputError;
use crate::query::Deadline;
use crate::{Fit, Params, Pattern, QueryOptions, Result, Snapshot, Type, Value};

/// The most bytes of a value in the result.
const MAX_SHOWN: usize = 200;

/// How the values of a field fit a pattern. A client with a role gets only what it can see.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatternTrial {
    /// The number of values that fit.
    pub fits: u64,
    /// The number of values that do not fit.
    pub breaks: u64,
    /// The number of records without a value.
    pub empty: u64,
    /// The first records whose value does not fit.
    pub examples: Vec<PatternBreak>,
}

/// A value that does not fit a pattern.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatternBreak {
    /// The id of the record.
    pub id: u64,
    /// The start of the value.
    pub value: String,
    /// `true` when `value` is only a part.
    pub is_cut: bool,
    /// Where the complete value stops to fit.
    pub fit: Fit,
}

impl Pattern {
    /// The condition of a check for this pattern: `code = null or code matches "[A-Z]+"`. A
    /// required field needs no part for null.
    pub fn condition(&self, field: &str, is_required: bool) -> String {
        let quote =
            if self.text().contains('"') && !self.text().contains('\'') { '\'' } else { '"' };
        let mut quoted = String::from(quote);
        let mut chars = self.text().chars();
        while let Some(c) = chars.next() {
            if c == quote {
                quoted.push('\\');
            }
            quoted.push(c);
            // The character after a backslash belongs to it, also when it is the quote.
            if c == '\\' {
                quoted.extend(chars.next());
            }
        }
        quoted.push(quote);
        let empty = if is_required { String::new() } else { format!("{field} = null or ") };
        format!("{empty}{field} matches {quoted}")
    }
}

impl Snapshot {
    /// Tries a pattern on all values of a field and changes nothing. The result has at most
    /// `examples` values that do not fit. The limits in `options` are for all of its work.
    pub fn try_pattern(
        &self,
        collection: &str,
        field: &str,
        pattern: &Pattern,
        examples: usize,
        options: &QueryOptions,
    ) -> Result<PatternTrial> {
        let start = Instant::now();
        let source = self.catalog().collection(collection)?;
        let ty = &source.fields[source.field(field)?].ty;
        if !matches!(ty, Type::String | Type::Choice(_)) {
            let error = format!("a pattern needs a field with text, and '{field}' is a {ty}");
            return Err(InputError::new(error).into());
        }
        let run = |query: &str, max_rows: usize| {
            let json = serde_json::Map::from_iter([("p".to_owned(), pattern.text().into())]);
            let params = Params::from_json(&json, self.catalog().zone()?)?;
            let timeout = options.timeout.map(|limit| limit.saturating_sub(start.elapsed()));
            self.query(query, &QueryOptions { params, timeout, max_rows, ..options.clone() })
        };
        let mut trial = PatternTrial { fits: 0, breaks: 0, empty: 0, examples: Vec::new() };
        let counts = format!(
            "{collection} | group is_empty = {field} = null, fits = {field} matches $p | agg count()"
        );
        for row in run(&counts, usize::MAX)?.rows {
            let [Value::Bool(is_empty), Value::Bool(fits), Value::Int(count)] = row[..] else {
                continue;
            };
            let place = match (is_empty, fits) {
                (true, _) => &mut trial.empty,
                (false, true) => &mut trial.fits,
                (false, false) => &mut trial.breaks,
            };
            *place += count as u64;
        }
        if trial.breaks == 0 || examples == 0 {
            return Ok(trial);
        }
        let query = format!(
            "{collection} | where {field} != null and not {field} matches $p | select id, {field}"
        );
        let rows = run(&format!("{query} | take {examples}"), examples)?.rows;
        let end = Deadline::within(options.timeout.map(|t| t.saturating_sub(start.elapsed())));
        for row in rows {
            let [Value::Int(id), Value::Str(value) | Value::Choice(_, value)] = &row[..] else {
                continue;
            };
            end.look()?;
            let fit = pattern.test(value)?;
            let len = (0..=MAX_SHOWN.min(value.len())).rev().find(|at| value.is_char_boundary(*at));
            let shown = &value[..len.unwrap_or(0)];
            trial.examples.push(PatternBreak {
                id: *id as u64,
                value: shown.to_owned(),
                is_cut: shown.len() < value.len(),
                fit,
            });
        }
        Ok(trial)
    }
}
