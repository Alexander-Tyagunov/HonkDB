//! What an import cannot do for a person with a role of the database.
//!
//! The database server refuses these changes. So the preview says it before anything is sent, and
//! what the person can do. The check later finds each case exactly, see
//! [`lobster_import::Existing::let_server_give_ids`].

use std::collections::{HashMap, HashSet};

use lobster_core::{Catalog, ID, Zone};
use lobster_import::{Plan, Recipe, Tab, TabRecipe, Target, cell_text};
use serde::Serialize;

/// One thing that the person must know.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Limit {
    text: String,
    /// The import can go on without this column.
    column: Option<String>,
    /// The import cannot start before this is changed.
    stops: bool,
}

const WHO: &str = "or ask a person whose account has the role write to import the file";

/// The limits by the name of the tab in the recipe.
pub fn find(recipe: &Recipe, tabs: &[Tab], catalog: &Catalog) -> HashMap<String, Vec<Limit>> {
    let zone = catalog.zone().unwrap_or(Zone::UTC);
    // A table with an error shows this error, and has no other limits yet.
    let tables = recipe.tabs.iter().filter_map(|of| Some((of, of.table(tabs, zone).ok()?)));
    let tables: Vec<_> =
        tables.map(|(of, table)| (of, Plan::new(&table, &of.into, catalog), table)).collect();
    // The values that a link of another row can have, for each collection and field.
    let keys = |to: &str, by: &str| {
        let mut keys = HashSet::new();
        for (_, plan, table) in tables.iter().filter(|(of, ..)| of.into == to) {
            let is_key = |target: &Target| matches!(target, Target::Field(f) if f.name == by);
            let Some(at) = plan.targets.iter().position(is_key) else { continue };
            keys.extend(
                table.rows.iter().filter(|row| !row[at].is_null()).map(|row| cell_text(&row[at])),
            );
        }
        keys
    };
    let limits = tables.iter().map(|(of, plan, table)| {
        let mut limits = of_goal(of, catalog);
        if plan.targets.contains(&Target::Id) && of.update_by.as_deref() != Some(ID) {
            limits.push(Limit {
                text: format!(
                    "Your account cannot choose the ids of new records. Leave out the column id, \
                     and the records get new ones, {WHO}."
                ),
                column: Some(ID.into()),
                stops: true,
            });
        }
        for link in &of.links {
            let (Some(by), Ok(at)) = (&link.by, table.column(&link.column)) else { continue };
            let keys = keys(&link.to, by);
            let count = table.rows.iter().filter(|row| keys.contains(&cell_text(&row[at]))).count();
            if count > 0 {
                let column = &link.column;
                limits.push(Limit {
                    text: format!(
                        "In {count} of the rows, {column} links to a record of this file. Your \
                         account can link only to records that are in the database already. When \
                         one of them is new, the check stops, and nothing is saved. Leave out the \
                         column {column}, {WHO}."
                    ),
                    column: Some(column.clone()),
                    stops: false,
                });
            }
        }
        (of.tab.clone(), limits)
    });
    limits.collect()
}

/// The limits for the collection.
fn of_goal(of: &TabRecipe, catalog: &Catalog) -> Vec<Limit> {
    let into = &of.into;
    if catalog.collection(into).is_err() {
        let text = format!(
            "Your account cannot make the collection {into}. Choose one that is there, {WHO}."
        );
        return vec![Limit { text, column: None, stops: true }];
    }
    if of.indexes.is_empty() {
        return Vec::new();
    }
    let text = "Your account cannot make filters faster, so this part of the steps is left out. \
                The records are the same."
        .to_owned();
    vec![Limit { text, column: None, stops: false }]
}
