//! LobsterQuery: a pipe language with a type checker.
//!
//! Text goes through these steps: [`lexer`], [`parser`], [`bind`] (names and
//! types), [`plan`] (index selection) and [`exec`]. The language is in
//! `docs/lobsterquery.md`.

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
mod parser;
mod past;
mod plan;
mod positions;
mod row_formula;
mod types;

use std::time::{Duration, Instant};

pub(crate) use action::{Action, On, Rule, Write, rule};
pub use bind::Column;
pub(crate) use every::{Plan, plan};
pub(crate) use formula::Formula;
pub(crate) use grant::grants;
pub use parser::stages;
pub use row_formula::{RowFormula, RowRunner};

use crate::database::Snapshot;
use crate::{InputError, Result, Type, Value, Zone, write_json_text};

/// Limits for one query.
#[derive(Clone, Copy, Debug)]
pub struct QueryOptions {
    /// The result has at most this number of rows.
    pub max_rows: usize,
    /// The query fails when its rows and groups need approximately more bytes than this.
    pub max_memory: usize,
    /// The query fails after this time.
    pub timeout: Option<Duration>,
    /// Whether `as of` works. It shows values that are not in the database any more.
    pub can_read_history: bool,
    /// The time zone of this query. Without it, the query uses the zone of the database.
    pub zone: Option<Zone>,
}

impl Default for QueryOptions {
    /// No limit for the rows or the time, 1 GiB of memory, all of the history, and the zone of the
    /// database.
    fn default() -> Self {
        Self {
            max_rows: usize::MAX,
            max_memory: 1 << 30,
            timeout: None,
            can_read_history: true,
            zone: None,
        }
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
}

/// What a query did. An agent can use this to write a faster query.
#[derive(Clone, Debug)]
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
}

pub(crate) fn run(snapshot: &Snapshot, text: &str, options: &QueryOptions) -> Result<QueryResult> {
    let start = Instant::now();
    let query = parser::parse(text)?;
    let zone = options.zone.map_or_else(|| snapshot.catalog().zone(), Ok)?;
    let limits = snapshot.limits.as_ref();
    if query.as_of.is_some() && !options.can_read_history {
        return Err(InputError::new("this client cannot read earlier data")
            .hint("as of needs a token with the role write")
            .into());
    }
    if query.as_of.is_some() {
        snapshot.refuse_role()?;
    }
    let mut bound = bind::bind(snapshot.catalog(), &query, zone)?;
    if let Some(condition) = limits.and_then(|limits| limits.condition(bound.source)) {
        // It is the first filter, so no other expression sees a record that it refuses.
        bound.stages.insert(0, bind::Stage::Filter(condition.filter(zone)));
    }
    let trees =
        bound.linked.iter().map(|c| Ok((*c, snapshot.records(c)?))).collect::<Result<_>>()?;
    let reverse = bound.reverse.iter().map(|(c, field)| snapshot.tree(&c.index_tree(*field)));
    let mut links = expr::Links::new(trees, reverse.collect::<Result<_>>()?, zone);
    if let Some(limits) = limits {
        let from = bound.reverse.iter().map(|(c, _)| Ok((*c, snapshot.records(c)?)));
        links.limits = Some((limits, from.collect::<Result<_>>()?));
        *links.budget.get_mut() = budget::Budget::new(options);
    }
    let mut work = budget::Work::new(options);
    if let Some(moment) = &bound.moment {
        links.past = Some(past::Past::read(snapshot, &bound, moment, &mut work.budget)?);
    }
    let (access, plan) = plan::plan(snapshot, &mut bound, &links, &mut work)?;
    let max_rows = options.max_rows;
    let output = exec::execute(snapshot, &bound, &access, &links, &mut work, max_rows)?;
    let (rows, truncated) = (output.rows, output.truncated);
    let mut stats = Stats { plan, scanned: work.scanned, truncated, elapsed: start.elapsed() };
    let reverse = bound.reverse.iter().map(|(collection, _)| *collection);
    let mut used = bound.linked.iter().copied().chain(reverse).chain([bound.source]);
    if !used.all(|collection| snapshot.sees_all(collection)) {
        // They would tell how many records the client cannot see.
        stats.plan = "hidden, because the role shows only some records".to_owned();
        stats.scanned = 0;
    }
    Ok(QueryResult { columns: bound.columns, rows, stats })
}

impl QueryResult {
    /// Writes compact JSON. The column names occur once, so an agent reads fewer tokens.
    pub fn into_json(self) -> String {
        self.into_json_within(usize::MAX).unwrap_or_default()
    }

    /// Writes the same JSON, or returns `None` when it is longer than about `max` bytes. The
    /// memory of each row is free after the row is in the text.
    pub fn into_json_within(self, max: usize) -> Option<String> {
        let mut out = String::from("{\"columns\":[");
        list(&mut out, &self.columns, |out, column| write_json_text(&column.name, out));
        out.push_str("],\"types\":[");
        list(&mut out, &self.columns, |out, column| match &column.ty {
            // `describe` has the list, which can be long.
            Type::Choice(_) => out.push_str("\"choice\""),
            ty => write_json_text(&ty.to_string(), out),
        });
        out.push_str("],\"rows\":[");
        let rows = self.rows.len();
        for (i, row) in self.rows.into_iter().enumerate() {
            out.push_str(if i > 0 { ",[" } else { "[" });
            for (i, value) in row.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                value.write_json(&mut out);
                if out.len() > max {
                    return None;
                }
            }
            out.push(']');
        }
        out.push_str("],\"stats\":{\"plan\":");
        write_json_text(&self.stats.plan, &mut out);
        out.push_str(&format!(
            ",\"rows\":{},\"scanned\":{},\"truncated\":{},\"elapsed_us\":{}}}}}",
            rows,
            self.stats.scanned,
            self.stats.truncated,
            self.stats.elapsed.as_micros()
        ));
        Some(out)
    }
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
