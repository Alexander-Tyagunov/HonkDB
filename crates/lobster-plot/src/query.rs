//! The queries of a plot. All names come from the schema, and all numbers from this crate.

use lobster_core::{Column, InputError, QueryResult, stages};

use crate::linked::Names;
use crate::shape::Known;
use crate::{Bucket, DEFAULT_POINTS, Fields, Kind, Plot, Result, Source, check};

/// The columns of an answer.
pub(crate) const X: &str = "x";
pub(crate) const SPLIT: &str = "s";
pub(crate) const VALUE: &str = "n";
/// The number of records behind [`VALUE`].
pub(crate) const COUNT: &str = "k";
/// The names of the linked records in [`X`] and [`SPLIT`]. Each one is just before its id, so the
/// answer has the order of the names.
pub(crate) const X_NAME: &str = "xn";
pub(crate) const SPLIT_NAME: &str = "sn";

/// Checks that an answer has exactly these columns in this order. The rows are read by place, so a
/// column more or in another place would show the values of another field.
pub(crate) fn check_columns(answer: &[Column], expected: &[&str]) -> Result<()> {
    if answer.iter().map(|column| column.name.as_str()).eq(expected.iter().copied()) {
        return Ok(());
    }
    Err(InputError::new("the answer has other columns than the plot"))
}

/// A query with the columns of a source and no rows, for a program that does not know them yet.
pub fn columns_query(from: &Source) -> Result<String> {
    Ok(format!("{}| take 0", source(from)?))
}

/// The query to run before the one of the plot, or `None` when the plot does not need it.
///
/// A histogram needs the range of its numbers, and a scatter plot tells the number of all points. With
/// groups of dates, the first and the last day tell whether the groups at the ends are complete.
pub fn first_query(plot: &Plot, fields: &Fields<'_>) -> Result<Option<String>> {
    check(plot, fields)?;
    let source = source(&plot.source)?;
    let x = plot.x.as_deref().unwrap_or_default();
    // `Known::read` checks the names of these columns.
    Ok(match &plot.kind {
        Kind::Scatter { y } => {
            Some(format!("{source}| where {x} != null and {y} != null | agg n = count()"))
        }
        Kind::Histogram => {
            Some(format!("{source}| agg n = count(), k = count({x}), a = min({x}), b = max({x})"))
        }
        _ if plot.bucket.is_some() => {
            Some(format!("{source}| agg a = min(date({x})), b = max(date({x}))"))
        }
        _ => None,
    })
}

/// The query of a plot. `first` is the answer to [`first_query`].
///
/// Run it with `max_rows` of [`crate::MAX_ROWS`]. The parameters of a [`Source::Query`] are the
/// only ones.
pub fn query(plot: &Plot, fields: &Fields<'_>, first: Option<&QueryResult>) -> Result<String> {
    write(plot, fields, first, "")
}

/// The same query, which also counts the records with a value, for
/// [`crate::shape_of_large_groups`]. A scatter plot has no groups, so its query stays the same.
pub fn counted_query(
    plot: &Plot,
    fields: &Fields<'_>,
    first: Option<&QueryResult>,
) -> Result<String> {
    let field = plot.measure.field().unwrap_or_default();
    write(plot, fields, first, &format!(", {COUNT} = count({field})"))
}

/// `count` is one more column of each group.
fn write(
    plot: &Plot,
    fields: &Fields<'_>,
    first: Option<&QueryResult>,
    count: &str,
) -> Result<String> {
    check(plot, fields)?;
    let source = source(&plot.source)?;
    let x = plot.x.as_deref().unwrap_or_default();
    let value = plot.measure.expression();
    Ok(match &plot.kind {
        Kind::Number => format!("{source}| agg {VALUE} = {value}{count}"),
        Kind::Scatter { y } => {
            let points = plot.limit.unwrap_or(DEFAULT_POINTS);
            format!(
                "{source}| where {x} != null and {y} != null \
                 | select {X} = {x}, {VALUE} = {y} | take {points}"
            )
        }
        Kind::Histogram => {
            let group = match Known::read(plot, fields, first)?.bins {
                Some(bins) => bins.expression(x),
                // There are no numbers, so the answer has no rows.
                None => x.to_owned(),
            };
            format!(
                "{source}| where {x} != null | group {X} = {group} | agg {VALUE} = {value}{count}"
            )
        }
        _ => {
            let x = plot.bucket.map_or_else(|| x.to_owned(), |bucket| in_bucket(bucket, x));
            let name = |column: &str, names: Option<Names>| {
                names.map(|names| format!("{column} = {}, ", names.path)).unwrap_or_default()
            };
            let [x_name, split_name] = Names::of(plot, fields)?;
            let x_name = name(X_NAME, x_name);
            let split = plot
                .split
                .as_ref()
                .map(|split| format!(", {}{SPLIT} = {split}", name(SPLIT_NAME, split_name)));
            let split = split.unwrap_or_default();
            format!("{source}| group {x_name}{X} = {x}{split} | agg {VALUE} = {value}{count}")
        }
    })
}

fn in_bucket(bucket: Bucket, path: &str) -> String {
    format!("{}({path})", bucket.function())
}

/// The text before the stages of the plot. A line break ends a comment, which could hide them.
fn source(source: &Source) -> Result<String> {
    let text = match source {
        // The caller found the name in the schema, see `Fields::check_collection`.
        Source::Collection(name) => return Ok(format!("{name} ")),
        Source::Query(text) => text,
    };
    let end = stages(text)?.last().map_or(0, |stage| stage.end);
    let text = text[..end].trim_end_matches(';').trim();
    if text.is_empty() {
        return Err(InputError::new("the query is empty").hint("start with a collection: orders"));
    }
    Ok(format!("{text}\n"))
}
