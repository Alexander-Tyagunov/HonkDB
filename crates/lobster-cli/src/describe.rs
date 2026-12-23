//! A short text form of the schema. People and agents read the same text.

use std::fmt::Write;

use lobster_core::{Snapshot, Zone};

use crate::history;

/// Writes one line for each collection and one line for each field.
pub fn text(snapshot: &Snapshot) -> lobster_core::Result<String> {
    let mut out = String::new();
    for collection in &snapshot.catalog().collections {
        let count = snapshot.count(collection)?;
        let _ = writeln!(out, "{} ({count} records)\n  id: int", collection.name);
        for field in &collection.fields {
            let _ = writeln!(out, "  {field}");
        }
        let computed = snapshot.catalog().computed_columns(collection)?;
        for (field, column) in collection.computed.iter().zip(computed) {
            let _ = writeln!(out, "  {}: {} := {}", field.name, column.ty, field.expression);
        }
        for group in &collection.together {
            let _ = writeln!(out, "  {group}");
        }
        for check in &collection.checks {
            let _ = writeln!(out, "  {check}");
        }
        for trigger in &collection.triggers {
            let _ = writeln!(out, "  {trigger}");
        }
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
