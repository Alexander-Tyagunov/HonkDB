//! A short text form of the schema. People and agents read the same text.

use std::fmt::Write;

use lobster_core::{Snapshot, Type};

/// Writes one line for each collection and one line for each field.
pub fn text(snapshot: &Snapshot) -> lobster_core::Result<String> {
    let mut out = String::new();
    for collection in &snapshot.catalog().collections {
        let count = snapshot.count(collection)?;
        let _ = writeln!(out, "{} ({count} records)\n  id: int", collection.name);
        for field in &collection.fields {
            // A link always has an index, so only the other indexes are news.
            let indexed = field.indexed && !matches!(field.ty, Type::Link(_));
            let index = if indexed { ", indexed" } else { "" };
            let _ = writeln!(out, "  {}: {}{index}", field.name, field.ty);
        }
    }
    if out.is_empty() {
        out.push_str("the database has no collections\n");
    }
    Ok(out)
}
