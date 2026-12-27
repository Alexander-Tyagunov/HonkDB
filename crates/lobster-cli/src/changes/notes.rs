//! Notes of the memory in the list of changes.

use std::sync::atomic::Ordering;

use lobster_core::{
    Database, ErrorCode, InputError, NewNote, RecordRef, Result, SavedNote, Timestamp, Vector,
    Writer,
};
use serde::Deserialize;
use serde_json::{Value as Json, json};

use super::Author;
use super::values::{self, Form, SentVector};

/// A note as the client sends it, see [`NewNote`].
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sent {
    pub topic: String,
    text: String,
    also: Option<String>,
    pub about: Option<String>,
    /// The record of this collection.
    #[serde(default, deserialize_with = "values::id::optional")]
    record: Option<u64>,
    pub space: Option<String>,
    source: Option<String>,
    pinned: Option<bool>,
    /// A date or a time. Without an offset, it is a local time of the database.
    until: Option<String>,
    /// The ids of other notes.
    #[serde(default, deserialize_with = "values::id::list")]
    links: Vec<u64>,
    /// Records such as `orders/17`.
    #[serde(default)]
    cites: Vec<String>,
    /// The meaning of the note, from a model of the client.
    vector: Option<SentVector>,
    /// The same from the model of this program, when the client sends none.
    #[serde(skip)]
    own_vector: Option<Vector>,
    replaces: Option<u64>,
}

/// The most notes of one request that get a vector from the model of this program. Each one needs up to
/// 0.12 seconds.
const MAX_VECTORS: usize = 100;

/// Gives a vector to each note that the client sent without one. It runs before the writer, because the
/// other writers would wait. A note that the writer refuses gets none.
pub fn add_vectors<'a>(
    notes: impl Iterator<Item = &'a mut Sent>,
    db: &Database,
    author: &Author,
) -> Result<()> {
    let mut notes = notes.filter(|note| note.vector.is_none()).peekable();
    if notes.peek().is_none() {
        return Ok(());
    }
    // The first note of the owner makes the memory.
    let can_make = author.access.is_none() && author.is_owner;
    if !can_make && !db.read_as(author.access.as_ref())?.can_remember() {
        return Ok(());
    }
    for (i, note) in notes.enumerate() {
        if i == MAX_VECTORS {
            let error = format!("one request has at most {MAX_VECTORS} notes without a vector");
            let error = InputError::new(error).code(ErrorCode::WriteTooLarge);
            return Err(error.hint("send the others in the next request").into());
        }
        // The client can go away, or the server can stop.
        if author.stops.iter().any(|stop| stop.load(Ordering::Relaxed)) {
            let error = InputError::new("the change was stopped, and nothing was saved");
            return Err(error.code(ErrorCode::Canceled).into());
        }
        let (topic, text, also) = (note.topic.clone(), note.text.clone(), note.also.clone());
        let new = NewNote { topic, text, also, ..NewNote::default() };
        if new.check_texts().is_ok() {
            let also = new.also.as_deref().unwrap_or_default();
            note.own_vector = values::vector_of(&format!("{}. {} {also}", new.topic, new.text));
        }
    }
    Ok(())
}

impl Sent {
    pub fn save(&self, writer: &mut Writer<'_>, is_owner: bool) -> Result<SavedNote> {
        let zone = writer.catalog().zone()?;
        let read = |text: &String| {
            Timestamp::read(text, zone).ok_or_else(|| {
                InputError::new("until is not a date or a time").hint("such as 2027-01-31")
            })
        };
        let cites = self.cites.iter().map(|text| text.parse::<RecordRef>());
        let new = NewNote {
            topic: self.topic.clone(),
            text: self.text.clone(),
            also: self.also.clone(),
            about: self.about.clone(),
            record: self.record,
            space: self.space.clone(),
            source: self.source.clone(),
            pinned: self.pinned,
            until: self.until.as_ref().map(read).transpose()?,
            links: self.links.clone(),
            cites: cites.collect::<std::result::Result<_, _>>()?,
            vector: self.vector.clone().map(Vector::from).or_else(|| self.own_vector.clone()),
            replaces: self.replaces,
        };
        writer.remember(&new, is_owner)
    }
}

/// The note that a client deletes.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Forgotten {
    #[serde(with = "values::id")]
    pub id: u64,
    /// The version that the client read. When the note has another one now, nothing is saved. A client
    /// must send it, so it cannot delete a newer text that it did not see.
    pub version: u64,
}

/// The member of the answer with the saved notes, in the order of the changes. It starts with a comma.
pub fn member(notes: &[SavedNote], form: Form, is_dry: bool) -> String {
    if notes.is_empty() {
        return String::new();
    }
    let one = |note: &SavedNote| {
        // The next id tells how many notes there are, also the hidden ones.
        let is_next = is_dry && note.version == 1 && note.is_changed;
        let id = if is_next { Json::Null } else { form.id(note.id) };
        json!({ "id": id, "version": note.version, "changed": note.is_changed })
    };
    format!(r#","notes":{}"#, notes.iter().map(one).collect::<Json>())
}
