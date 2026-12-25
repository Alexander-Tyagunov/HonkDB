//! The tools for the memory: `recall`, `remember` and `forget`.
//!
//! The agent decides what two notes about the same thing mean, because it knows the conversation and
//! the engine does not. So `remember` never replaces a note without its version, and shows the note
//! that is there and the ones with a similar topic.

use lobster_core::{Database, Error, ErrorCode, Note, Recalled, Snapshot};
use rmcp::model::JsonObject;
use serde_json::{Value as Json, json};

use super::answer::{MAX_ANSWER, short};
use super::{FORM, Failure, parse};
use crate::changes::{Author, Changes};
use crate::{error_json, notes, visible};

/// How many notes with a similar topic an agent sees after it saves one.
const MAX_SIMILAR: usize = 3;
/// The characters of each of them.
const MAX_START: usize = 200;

/// Finds notes. The answer always fits.
pub fn recall(view: &Snapshot, args: JsonObject) -> Result<String, Failure> {
    let mut found = parse::<notes::Request>(args)?.find(view)?;
    loop {
        let answer = visible::json(notes::answer(&found, FORM));
        if answer.len() <= MAX_ANSWER || found.notes.pop().is_none() {
            return Ok(answer);
        }
        found.more += 1;
    }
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

/// Saves the note of `args`.
pub fn remember(db: &Database, author: &Author, args: &JsonObject) -> Result<String, Failure> {
    let changes = change("remember", args.clone())?;
    let text = |name: &str| args.get(name).and_then(Json::as_str).map(str::to_owned);
    let near =
        |topic: Option<String>, question: Option<String>| -> lobster_core::Result<Recalled> {
            let (about, space) = (text("about"), text("space"));
            let limit = Some(MAX_SIMILAR + 1);
            let request =
                notes::Request { text: question, topic, about, space, limit, ..Default::default() };
            request.find(&db.read_as(author.access.as_ref())?)
        };
    let saved = match changes.save_as(db, author.clone(), FORM) {
        Ok(saved) => saved,
        Err(Error::Input(error))
            if matches!(error.code, ErrorCode::NoteExists | ErrorCode::RecordChanged) =>
        {
            let notes = near(text("topic"), None)?.notes;
            // The topic alone can find the shared note next to the one of the space.
            let note = notes.iter().find(|note| is_place_of(note, args)).or(notes.first());
            return Err(with_note(&error_json(&error), note));
        }
        Err(error) => return Err(error.into()),
    };
    let saved: Json = serde_json::from_str(&saved).unwrap_or_default();
    let mut answer = saved["notes"][0].clone();
    // The note is saved, so a failure of this extra must not look like a failure of the write.
    let similar = near(None, text("topic")).map(|found| found.notes).unwrap_or_default();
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
        args.get(name).and_then(Json::as_str) == value.as_deref()
    };
    is_same("about", &note.about) && is_same("space", &note.space)
}

/// Adds the note that is there to an error, so that the agent needs no other call to see it.
fn with_note(error: &str, note: Option<&Note>) -> Failure {
    let mut answer: Json = serde_json::from_str(error).unwrap_or_default();
    if let Some(note) = note {
        answer["note"] = notes::one(note, FORM);
    }
    Failure::Tool(visible::json(answer.to_string()))
}
