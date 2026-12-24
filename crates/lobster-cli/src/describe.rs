//! A short text form of the schema. People and agents read the same text.

use std::fmt::Write;

use lobster_core::{Collection, Snapshot, Timestamp, Zone};

use crate::history;
use crate::visible::line;

/// Writes one line for each collection and one line for each field.
///
/// Names and rules come from the people who write the schema. None of them can make a line of its
/// own that looks like another part of the schema.
pub fn text(snapshot: &Snapshot) -> lobster_core::Result<String> {
    let mut out = String::new();
    for collection in &snapshot.catalog().collections {
        add_collection(&mut out, snapshot, collection)?;
    }
    for state in snapshot.schedules(Timestamp::now())? {
        let _ = writeln!(out, "{}", line(&state.schedule.to_string()));
        if let Some(last) = state.last {
            let result = state.error.map_or("done".into(), |error| format!("failed: {error}"));
            let _ = writeln!(out, "  last run: {last} {}", line(&result));
        }
        if let Some(next) = state.next {
            let _ = writeln!(out, "  next run: {next}, only while lobster serve runs");
        }
    }
    for role in &snapshot.catalog().roles {
        let _ = writeln!(out, "{}", line(&role.to_string()));
    }
    if out.is_empty() {
        out.push_str("the database has no collections\n");
    }
    let zone = snapshot.catalog().zone()?;
    let _ = writeln!(out, "time zone: {} (rules {})", zone.name(), Zone::rules_version());
    if let Some(days) = snapshot.catalog().history {
        let _ = writeln!(out, "{}", history::setting(Some(days)));
    }
    Ok(out)
}

/// Writes one collection.
pub fn collection(snapshot: &Snapshot, name: &str) -> lobster_core::Result<String> {
    let mut out = String::new();
    add_collection(&mut out, snapshot, snapshot.catalog().collection(name)?)?;
    Ok(out)
}

/// Writes only the names and the record counts, for a schema that is too long for an agent.
pub fn names(snapshot: &Snapshot) -> lobster_core::Result<Vec<String>> {
    snapshot.catalog().collections.iter().map(|collection| title(snapshot, collection)).collect()
}

fn title(snapshot: &Snapshot, collection: &Collection) -> lobster_core::Result<String> {
    let count = if snapshot.sees_all(collection) {
        format!("{} records", snapshot.count(collection)?)
    } else {
        "only the records that your role shows".to_owned()
    };
    Ok(format!("{} ({count})", line(&collection.name)))
}

fn add_collection(
    out: &mut String,
    snapshot: &Snapshot,
    collection: &Collection,
) -> lobster_core::Result<()> {
    let _ = writeln!(out, "{}\n  id: int", title(snapshot, collection)?);
    let mut add = |text: String| {
        let _ = writeln!(out, "  {}", line(&text));
    };
    for field in &collection.fields {
        add(field.to_string());
    }
    let computed = snapshot.catalog().computed_columns(collection)?;
    for (field, column) in collection.computed.iter().zip(computed) {
        add(format!("{}: {} := {}", field.name, column.ty, field.expression));
    }
    for group in &collection.together {
        add(group.to_string());
    }
    for check in &collection.checks {
        add(check.to_string());
    }
    for trigger in &collection.triggers {
        add(trigger.to_string());
    }
    Ok(())
}
