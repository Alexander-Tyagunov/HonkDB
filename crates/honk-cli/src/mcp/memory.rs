//! The tools for the memory: `recall`, `remember` and `forget`.
//!
//! The agent decides what two notes about the same thing mean, because it knows the conversation and
//! the engine does not. So `remember` never replaces a note without its version, and shows the note
//! that is there and the ones with a similar topic.

use honk_core::{Database, Error, ErrorCode, Note, Recalled, Snapshot};
use rmcp::model::JsonObject;
use serde_json::{Value as Json, json};

use super::answer::{MAX_ANSWER, short};
use super::{FORM, Failure, parse};
use crate::changes::{Author, Changes};
use crate::serve::limits::Meanings;
use crate::{error_json, notes, values, visible};

/// How many notes with a similar topic an agent sees after it saves one.
const MAX_SIMILAR: usize = 3;
/// The characters of each of them.
const MAX_START: usize = 200;

/// Finds notes. The answer always fits.
pub fn recall(view: &Snapshot, args: JsonObject) -> Result<String, Failure> {
    let mut found = parse::<notes::Request>(args)?.find(view)?;
    loop {
        let answer = visible::json(shorter(&notes::answer(&found, FORM)));
        if answer.len() <= MAX_ANSWER || found.notes.pop().is_none() {
            return Ok(answer);
        }
        found.more += 1;
    }
}

/// Leaves out what an agent does not need to use a note. It pays for each part of a text.
fn shorter(answer: &str) -> String {
    let mut answer: Json = serde_json::from_str(answer).unwrap_or_default();
    for note in answer["notes"].as_array_mut().into_iter().flatten() {
        if let Some(note) = note.as_object_mut() {
            note.remove("created");
        }
        if let Json::String(updated) = &mut note["updated"] {
            // The day tells if a note can be too old.
            updated.truncate("2026-12-31".len());
        }
    }
    answer.to_string()
}

/// What the agent sends to `remember` and `forget`, as the change of a write.
pub fn change(op: &str, mut args: JsonObject) -> Result<Changes, Failure> {
    let reason = args.remove("reason");
    args.insert("op".to_owned(), op.into());
    let mut changes = JsonObject::new();
    changes.insert("changes".to_owned(), json!([args]));
    if let Some(reason) = reason {
        changes.insert("reason".to_owned(), reason);
    }
    parse(changes)
}

/// Gives the new notes their vectors, when the client has a place for this work.
pub fn add_vectors(
    changes: &mut Changes,
    db: &Database,
    author: &Author,
    meanings: &Meanings,
) -> Result<(), Failure> {
    if changes.needs_vectors(db, author)? {
        let is_busy = "the server is busy with other notes, and nothing was saved: try again";
        let _place = meanings.wait().ok_or_else(|| Failure::tool(is_busy))?;
        changes.add_vectors(author)?;
    }
    Ok(())
}

/// Saves the note of `args`.
pub fn remember(
    db: &Database,
    author: &Author,
    args: &JsonObject,
    meanings: &Meanings,
) -> Result<String, Failure> {
    let mut changes = change("remember", args.clone())?;
    add_vectors(&mut changes, db, author, meanings)?;
    let text = |name: &str| args.get(name).and_then(Json::as_str).map(str::to_owned);
    let near = |request: notes::Request| -> honk_core::Result<Recalled> {
        let record = args.get("record").and_then(values::id::of);
        let request =
            notes::Request { about: text("about"), record, space: text("space"), ..request };
        request.find(&db.read_as(author.access.as_ref())?)
    };
    let saved = match changes.save_as(db, author.clone(), FORM) {
        Ok(saved) => saved,
        Err(Error::Input(error))
            if matches!(error.code, ErrorCode::NoteExists | ErrorCode::RecordChanged) =>
        {
            // The topic alone also finds the notes about other collections, and the shared one next to
            // the one of the space. With the version of another note, the agent could replace the
            // wrong one, so it gets only the exact one.
            let (limit, max_bytes) = (Some(usize::MAX), Some(usize::MAX));
            let request =
                notes::Request { topic: text("topic"), limit, max_bytes, ..Default::default() };
            let notes = near(request)?.notes;
            let note = notes.iter().find(|note| is_place_of(note, args));
            return Err(with_note(&error_json(&error), note));
        }
        Err(error) => return Err(error.into()),
    };
    let saved: Json = serde_json::from_str(&saved).unwrap_or_default();
    let mut answer = saved["notes"][0].clone();
    // The note is saved, so a failure of this extra must not look like a failure of the write.
    let limit = Some(MAX_SIMILAR + 1);
    let similar = near(notes::Request { text: text("topic"), limit, ..Default::default() })
        .map(|found| found.notes)
        .unwrap_or_default();
    let similar = similar.iter().filter(|note| FORM.id(note.id) != answer["id"]).take(MAX_SIMILAR);
    let similar: Vec<Json> = similar
        .map(|note| {
            json!({
                "id": FORM.id(note.id), "version": note.version, "topic": note.topic,
                "text": short(&note.text, MAX_START),
            })
        })
        .collect();
    if !similar.is_empty() {
        answer["similar"] = similar.into();
    }
    Ok(visible::json(answer.to_string()))
}

fn is_place_of(note: &Note, args: &JsonObject) -> bool {
    let is_same = |name: &str, value: &Option<String>| {
        let sent = args.get(name).and_then(Json::as_str).map(str::trim);
        sent.filter(|text| !text.is_empty()) == value.as_deref()
    };
    let record = args.get("record").and_then(values::id::of);
    is_same("about", &note.about) && record == note.record && is_same("space", &note.space)
}

/// Adds the note that is there to an error, so that the agent needs no other call to see it.
fn with_note(error: &str, note: Option<&Note>) -> Failure {
    let mut answer: Json = serde_json::from_str(error).unwrap_or_default();
    if let Some(note) = note {
        answer["note"] = notes::one(note, FORM);
    }
    Failure::Tool(visible::json(answer.to_string()))
}
