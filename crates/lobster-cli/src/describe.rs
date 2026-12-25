//! A short text form of the schema. People and agents read the same text.

use std::fmt::Arguments;

use lobster_core::{Collection, Snapshot, Timestamp, Zone};

use crate::history;
use crate::term::one_line;

/// Adds one line. A line end in the text of a rule or an error does not start another one.
fn add(out: &mut String, text: Arguments<'_>) {
    out.push_str(&one_line(&text.to_string()));
    out.push('\n');
}

/// Writes one line for each collection and one line for each field. Only the owner sees the roles with
/// their rules, and why one of them does not work.
pub fn text(snapshot: &Snapshot, is_owner: bool) -> lobster_core::Result<String> {
    let mut out = String::new();
    for collection in &snapshot.catalog().collections {
        add_collection(&mut out, snapshot, collection)?;
    }
    for state in snapshot.schedules(Timestamp::now())? {
        add(&mut out, format_args!("{}", state.schedule));
        if let Some(last) = state.last {
            let result = state.error.map_or("done".into(), |error| format!("failed: {error}"));
            add(&mut out, format_args!("  last run: {last} {result}"));
        }
        if let Some(next) = state.next {
            add(&mut out, format_args!("  next run: {next}, only while lobster serve runs"));
        }
    }
    if is_owner {
        let broken = snapshot.catalog().broken_roles();
        for role in &snapshot.catalog().roles {
            add(&mut out, format_args!("{role}"));
            if let Some(broken) = broken.iter().find(|broken| broken.name == role.name) {
                add(&mut out, format_args!("  does not work: {}", broken.reason));
            }
        }
    }
    if out.is_empty() {
        out.push_str("the database has no collections\n");
    }
    let zone = snapshot.catalog().zone()?;
    add(&mut out, format_args!("time zone: {} (rules {})", zone.name(), Zone::rules_version()));
    if let Some(days) = snapshot.catalog().history {
        add(&mut out, format_args!("{}", history::setting(Some(days))));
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
    Ok(one_line(&format!("{} ({count})", collection.name)))
}

fn add_collection(
    out: &mut String,
    snapshot: &Snapshot,
    collection: &Collection,
) -> lobster_core::Result<()> {
    add(out, format_args!("{}", title(snapshot, collection)?));
    out.push_str("  id: int\n");
    for field in &collection.fields {
        add(out, format_args!("  {field}"));
    }
    let computed = snapshot.catalog().computed_columns(collection)?;
    for (field, column) in collection.computed.iter().zip(computed) {
        add(out, format_args!("  {}: {} := {}", field.name, column.ty, field.expression));
    }
    for group in &collection.together {
        add(out, format_args!("  {group}"));
    }
    for check in &collection.checks {
        add(out, format_args!("  {check}"));
    }
    for trigger in &collection.triggers {
        add(out, format_args!("  {trigger}"));
    }
    Ok(())
}
