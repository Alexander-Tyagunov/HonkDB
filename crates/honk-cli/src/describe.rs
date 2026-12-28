//! A short text form of the schema. People and agents read the same text.

use std::fmt::Arguments;

use honk_core::{Collection, Note, Protection, Snapshot, Timestamp, Zone};
use serde_json::Value as Json;

use crate::term::one_line;
use crate::{history, notes};

/// Adds one line. A line end in the text of a rule or an error does not start another one.
fn add(out: &mut String, text: Arguments<'_>) {
    out.push_str(&one_line(&text.to_string()));
    out.push('\n');
}

/// Writes one line for each collection and one line for each field. The pinned notes about a
/// collection come after it. Only the owner sees the roles with their rules, and why one of them does
/// not work.
pub fn text(snapshot: &Snapshot, is_owner: bool) -> honk_core::Result<String> {
    let mut out = String::new();
    let pinned = notes::of_schema(snapshot)?;
    let catalog = snapshot.catalog();
    let is_kept = |of: &&Collection| of.content == Some(Protection::Records);
    for collection in catalog.collections.iter().filter(|of| !of.memory && !is_kept(of)) {
        add_collection(&mut out, snapshot, collection)?;
        let about = |note: &&Note| note.about.as_ref() == Some(&collection.name);
        pinned.notes.iter().filter(about).for_each(|note| add_note(&mut out, note));
    }
    let content: Vec<&str> =
        catalog.collections.iter().filter(is_kept).map(|of| of.name.as_str()).collect();
    if !content.is_empty() {
        let names = content.join(", ");
        add(&mut out, format_args!("the content of a website ({names})"));
        out.push_str(
            "  only the operations for content change it. An agent uses the tool content\n",
        );
    }
    if let Some(memory) = snapshot.memory() {
        // A role does not know the name of the collection.
        if snapshot.catalog().collection(&memory.name).is_ok() {
            let count = snapshot.count(memory)?;
            add(
                &mut out,
                format_args!("{} ({count} notes, the memory of the database)", memory.name),
            );
        } else {
            add(&mut out, format_args!("the memory of the database, with notes"));
        }
        pinned
            .notes
            .iter()
            .filter(|note| note.about.is_none())
            .for_each(|note| add_note(&mut out, note));
        add_rest(&mut out, pinned.more);
    }
    for state in snapshot.schedules(Timestamp::now())? {
        add(&mut out, format_args!("{}", state.schedule));
        if let Some(last) = state.last {
            let result = state.error.map_or("done".into(), |error| format!("failed: {error}"));
            add(&mut out, format_args!("  last run: {last} {result}"));
        }
        if let Some(next) = state.next {
            add(&mut out, format_args!("  next run: {next}, only while honk serve runs"));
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
pub fn collection(snapshot: &Snapshot, name: &str) -> honk_core::Result<String> {
    let mut out = String::new();
    add_collection(&mut out, snapshot, snapshot.catalog().collection(name)?)?;
    let found = notes::of_collection(snapshot, name)?;
    found.notes.iter().for_each(|note| add_note(&mut out, note));
    add_rest(&mut out, found.more);
    Ok(out)
}

/// Writes a note of the owner with its writer, so that a reader knows whose words they are.
fn add_note(out: &mut String, note: &Note) {
    let day = note.updated.to_string();
    let day = day.get(..10).unwrap_or_default();
    let Note { topic, text, by, role, .. } = note;
    // In quotes, the end of the text is clear, so it cannot look like the next note.
    let text = Json::from(format!("{topic}: {text}"));
    add(out, format_args!("  note by {by} ({role}, {day}) {text}"));
}

fn add_rest(out: &mut String, more: usize) {
    if more > 0 {
        add(out, format_args!("  {more} more notes, which can be from others: use recall"));
    }
}

/// Writes only the names and the record counts, for a schema that is too long for an agent.
pub fn names(snapshot: &Snapshot) -> honk_core::Result<Vec<String>> {
    snapshot.catalog().collections.iter().map(|collection| title(snapshot, collection)).collect()
}

fn title(snapshot: &Snapshot, collection: &Collection) -> honk_core::Result<String> {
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
) -> honk_core::Result<()> {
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
