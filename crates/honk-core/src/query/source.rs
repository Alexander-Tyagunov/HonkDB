//! From which record and field a value of a result comes.

use std::collections::BTreeMap;

use super::ast::{ExprKind, Item, Query, Stage};
use super::bind::{Column, dotted};
use crate::Collection;

/// The records that a result shows. Each row is one record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    /// The collection.
    pub collection: String,
    /// For each column, the field that it shows, or `id`. `None` for a calculation, and for a field
    /// of a linked record.
    pub fields: Vec<Option<String>>,
}

/// Reads it from the query. A row of a group is no record, and one of an earlier time is not in the
/// database any more, so both give `None`.
pub(super) fn of(query: &Query, collection: &Collection, columns: &[Column]) -> Option<Source> {
    if query.as_of.is_some() {
        return None;
    }
    // The columns until now. Without `select`, each column is a field.
    let mut known: Option<BTreeMap<String, Option<String>>> = None;
    for stage in &query.stages {
        match stage {
            Stage::Where(_) | Stage::Sort(_) | Stage::Take(_) | Stage::Skip(_) => {}
            Stage::Aggregate { .. } => return None,
            Stage::Select(items) => {
                let next = items.iter().map(|item| column(item, known.as_ref()));
                known = Some(next.collect());
            }
        }
    }
    let field = |column: &Column| match &known {
        None => Some(column.name.clone()),
        Some(known) => known.get(&column.name).cloned().flatten(),
    };
    let fields = columns.iter().map(field).collect();
    Some(Source { collection: collection.name.clone(), fields })
}

/// The name of the column that an item makes, and its field.
fn column(
    item: &Item,
    known: Option<&BTreeMap<String, Option<String>>>,
) -> (String, Option<String>) {
    let ExprKind::Path(path) = &item.expr.kind else {
        // An expression without a name is an error before this.
        return (item.name.as_ref().map(|name| name.text.clone()).unwrap_or_default(), None);
    };
    let text = dotted(path);
    let field = match known {
        // The name of a field has no dot.
        None => (path.len() == 1).then(|| text.clone()),
        Some(known) => known.get(&text).cloned().flatten(),
    };
    (item.name.as_ref().map_or(text, |name| name.text.clone()), field)
}
