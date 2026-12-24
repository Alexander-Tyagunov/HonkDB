//! A short text form of the schema. People and agents read the same text.

use std::fmt::Arguments;

use lobster_core::{Snapshot, Timestamp, Zone};

use crate::history;
use crate::term::one_line;

/// Adds one line. A line end in the text of a rule or an error does not start another one.
fn add(out: &mut String, text: Arguments<'_>) {
    out.push_str(&one_line(&text.to_string()));
    out.push('\n');
}

/// Writes one line for each collection and one line for each field.
pub fn text(snapshot: &Snapshot) -> lobster_core::Result<String> {
    let mut out = String::new();
    for collection in &snapshot.catalog().collections {
        let count = if snapshot.sees_all(collection) {
            format!("{} records", snapshot.count(collection)?)
        } else {
            "only the records that your role shows".to_owned()
        };
        add(&mut out, format_args!("{} ({count})", collection.name));
        out.push_str(
            "  id: int
",
        );
        for field in &collection.fields {
            add(&mut out, format_args!("  {field}"));
        }
        let computed = snapshot.catalog().computed_columns(collection)?;
        for (field, column) in collection.computed.iter().zip(computed) {
            add(&mut out, format_args!("  {}: {} := {}", field.name, column.ty, field.expression));
        }
        for group in &collection.together {
            add(&mut out, format_args!("  {group}"));
        }
        for check in &collection.checks {
            add(&mut out, format_args!("  {check}"));
        }
        for trigger in &collection.triggers {
            add(&mut out, format_args!("  {trigger}"));
        }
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
    for role in &snapshot.catalog().roles {
        add(&mut out, format_args!("{role}"));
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
