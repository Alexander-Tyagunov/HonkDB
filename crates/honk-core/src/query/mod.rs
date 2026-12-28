//! HonkQuery: a pipe language with a type checker.
//!
//! Text goes through these steps: [`lexer`], [`parser`], [`bind`] (names and
//! types), [`plan`] (index selection) and [`exec`]. The language is in
//! `docs/honkquery.md`.

mod action;
mod ast;
mod bind;
mod budget;
mod count;
mod every;
mod exec;
mod expr;
mod formula;
mod functions;
mod grant;
mod group;
mod lexer;
mod linked;
mod names;
mod params;
mod parser;
mod past;
mod plan;
mod positions;
mod row_formula;
mod source;
mod types;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

pub use action::is_for_all;
pub(crate) use action::{Action, On, Rule, Write, actions, rule};
pub use bind::Column;
pub(crate) use budget::Deadline;
pub(crate) use every::{Plan, plan};
pub use exec::RowSink;
pub(crate) use formula::Formula;
pub(crate) use grant::grants;
pub(crate) use lexer::count_patterns;
pub use lexer::words;
pub(crate) use lexer::{Token, tokenize};
pub(crate) use names::{FormulaKind, Place, Resolved};
pub use params::Params;
pub use parser::{param_names, stages};
pub use row_formula::{RowFormula, RowRunner};
pub use source::Source;

use crate::database::Snapshot;
use crate::{InputError, Result, Value, Zone, write_json_text};

/// Limits for one query.
#[derive(Clone, Debug)]
pub struct QueryOptions {
    /// The result has at most this number of rows.
    pub max_rows: usize,
    /// The query fails when its rows and groups need approximately more bytes than this.
    pub max_memory: usize,
    /// The query fails after this time. The default is no limit, so a program that takes queries or
    /// patterns from others must set one.
    pub timeout: Option<Duration>,
    /// The start of that time, when some work before the query is a part of it.
    pub started: Option<Instant>,
    /// Whether `as of` works. It shows values that are not in the database any more.
    pub can_read_history: bool,
    /// The time zone of this query. Without it, the query uses the zone of the database.
    pub zone: Option<Zone>,
    /// The values for the names with a `$`. Put text from a person here and not in the query.
    pub params: Params,
    /// The query stops soon after this is `true`.
    pub cancel: Option<Arc<AtomicBool>>,
}

impl Default for QueryOptions {
    /// No limit for the rows or the time, 1 GiB of memory, all of the history, and the zone of the
    /// database.
    fn default() -> Self {
        Self {
            max_rows: usize::MAX,
            max_memory: 1 << 30,
            timeout: None,
            started: None,
            can_read_history: true,
            zone: None,
            params: Params::default(),
            cancel: None,
        }
    }
}

impl QueryOptions {
    /// Fails when `cancel` is `true` or the time since `started` is over. It is for a program that does
    /// other work beside its queries, with the same limits.
    pub fn look(&self) -> Result<()> {
        budget::Budget::new(self).look()
    }
}

/// The rows of a query, with the column types and the work that was done.
#[derive(Clone, Debug)]
pub struct QueryResult {
    /// The columns, in order.
    pub columns: Vec<Column>,
    /// The rows. Each row has one value for each column.
    pub rows: Vec<Vec<Value<'static>>>,
    /// What the query did.
    pub stats: Stats,
    /// Numbers that are the same as long as the schema and all collections that the query reads are
    /// the same, until the end of the program. They tell how much others write, so they are not for
    /// a client. `None` for a client with a role and for earlier data.
    pub versions: Option<Vec<u64>>,
    /// The records that the rows show. `None` for groups and for earlier data.
    pub source: Option<Source>,
}

/// What a query did. An agent can use this to write a faster query.
#[derive(Clone, Debug, Default)]
pub struct Stats {
    /// How the query read the collection, for example `index orders.total`.
    pub plan: String,
    /// The number of rows that the query read, also from linked collections. A count that uses
    /// only the pages of an index reads no rows.
    pub scanned: u64,
    /// `true` when `max_rows` removed rows from the result.
    pub truncated: bool,
    /// The time from the text to the last row.
    pub elapsed: Duration,
    /// `true` for a client with a role. Then the plan, the number of rows that the query read and the
    /// time are empty, because they depend on records that the client cannot see.
    pub is_hidden: bool,
}

/// Runs a query. With a `sink`, the result has no rows, because the sink got them.
pub(crate) fn run(
    snapshot: &Snapshot,
    text: &str,
    options: &QueryOptions,
    mut sink: Option<&mut dyn RowSink>,
) -> Result<QueryResult> {
    let start = Instant::now();
    // The time to read the query and to build its patterns counts too.
    let budget = budget::Budget::new(options);
    let query = parser::parse(text, &options.params)?;
    let zone = options.zone.map_or_else(|| snapshot.catalog().zone(), Ok)?;
    let limits = snapshot.limits.as_ref();
    if query.as_of.is_some() && !options.can_read_history {
        return Err(InputError::new("this client cannot read earlier data")
            .code(crate::ErrorCode::NotAllowed)
            .hint("as of needs a token with the role write")
            .into());
    }
    if query.as_of.is_some() {
        snapshot.refuse_role()?;
    }
    let mut bound = bind::bind(snapshot.catalog(), &query, zone)?;
    if let Some(sink) = &mut sink {
        sink.columns(&bound.columns)?;
    }
    if let Some(condition) = limits.and_then(|limits| limits.condition(bound.source)) {
        // It is the first filter, so no other expression sees a record that it refuses.
        bound.stages.insert(0, bind::Stage::Filter(condition.filter(zone)));
    }
    let mut work = budget::Work::new(budget.clone());
    let mut patterns = bound.pattern_memory();
    if let Some(limits) = limits {
        let others = bound.linked.iter().chain(bound.reverse.iter().map(|(c, _)| c));
        let conditions = others.filter_map(|c| limits.condition(c));
        patterns += conditions.map(Formula::pattern_memory).sum::<usize>();
    }
    if patterns > 0 {
        work.budget.take_patterns(patterns)?;
        work.budget.look()?;
    }
    let trees =
        bound.linked.iter().map(|c| Ok((*c, snapshot.records(c)?))).collect::<Result<_>>()?;
    let reverse = bound.reverse.iter().map(|(c, field)| snapshot.tree(&c.index_tree(*field)));
    let mut links = expr::Links::new(trees, reverse.collect::<Result<_>>()?, zone);
    if let Some(limits) = limits {
        let from = bound.reverse.iter().map(|(c, _)| Ok((*c, snapshot.records(c)?)));
        links.limits = Some((limits, from.collect::<Result<_>>()?));
    }
    *links.budget.get_mut() = budget;
    if let Some(moment) = &bound.moment {
        links.past = Some(past::Past::read(snapshot, &bound, moment, &mut work.budget)?);
    }
    let (access, plan) = plan::plan(snapshot, &mut bound, &links, &mut work)?;
    let max_rows = options.max_rows;
    // A shorter life for the reference, so it can end with `work`.
    let sink = sink.map(|sink| sink as &mut dyn RowSink);
    let output = exec::execute(snapshot, &bound, &access, &links, &mut work, max_rows, sink)?;
    let (rows, truncated) = (output.rows, output.truncated);
    let stats = if limits.is_some() {
        // A client can still measure the time itself, so this makes such a measurement less exact,
        // and not impossible.
        Stats { truncated, is_hidden: true, ..Stats::default() }
    } else {
        let elapsed = start.elapsed();
        Stats { plan, scanned: work.scanned, truncated, elapsed, is_hidden: false }
    };
    let is_complete = limits.is_none() && bound.moment.is_none();
    let versions = is_complete.then(|| {
        let reached = bound.linked.iter().chain(bound.reverse.iter().map(|(c, _)| c));
        let all = reached.map(|c| c.number).chain([bound.source.number]).collect();
        snapshot.versions_of(&all)
    });
    Ok(QueryResult { columns: bound.columns, rows, stats, versions, source: bound.shows })
}

impl QueryResult {
    /// Writes compact JSON. The column names occur once, so an agent reads fewer tokens.
    pub fn into_json(self) -> String {
        self.into_json_within(usize::MAX).unwrap_or_default()
    }

    /// Writes the same JSON, or returns `None` when it is longer than about `max` bytes. The
    /// memory of each row is free after the row is in the text.
    pub fn into_json_within(self, max: usize) -> Option<String> {
        self.write(max, false)
    }

    /// The same with [`Value::write_exact_json`].
    pub fn into_exact_json_within(self, max: usize) -> Option<String> {
        self.write(max, true)
    }

    fn write(self, max: usize, exact: bool) -> Option<String> {
        let mut out = String::from("{");
        write_columns(&self.columns, &mut out);
        out.push_str(",\"rows\":[");
        let rows = self.rows.len();
        for (i, row) in self.rows.into_iter().enumerate() {
            out.push_str(if i > 0 { ",[" } else { "[" });
            for (i, (value, column)) in row.iter().zip(&self.columns).enumerate() {
                if i > 0 {
                    out.push(',');
                }
                if exact {
                    value.write_exact_json(&column.ty, &mut out);
                } else {
                    value.write_json(&mut out);
                }
                if out.len() > max {
                    return None;
                }
            }
            out.push(']');
        }
        out.push_str("],\"stats\":");
        self.stats.write_json(rows as u64, &mut out);
        out.push('}');
        Some(out)
    }
}

impl Stats {
    /// Writes the object `stats` of a result with this number of rows.
    pub fn write_json(&self, rows: u64, out: &mut String) {
        out.push('{');
        if !self.is_hidden {
            out.push_str("\"plan\":");
            write_json_text(&self.plan, out);
            out.push(',');
        }
        out.push_str(&format!("\"rows\":{rows},\"truncated\":{}", self.truncated));
        if !self.is_hidden {
            let (scanned, time) = (self.scanned, self.elapsed.as_micros());
            out.push_str(&format!(",\"scanned\":{scanned},\"elapsed_us\":{time}"));
        }
        out.push('}');
    }
}

/// Writes `"columns":["id"],"types":["int"]`, the names and the types of columns.
pub fn write_columns(columns: &[Column], out: &mut String) {
    out.push_str("\"columns\":[");
    list(out, columns, |out, column| write_json_text(&column.name, out));
    out.push_str("],\"types\":[");
    list(out, columns, |out, column| write_json_text(&column.ty.short_name(), out));
    out.push(']');
}

/// Writes items with a comma between them.
fn list<T>(out: &mut String, items: &[T], mut write: impl FnMut(&mut String, &T)) {
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        write(out, item);
    }
}
