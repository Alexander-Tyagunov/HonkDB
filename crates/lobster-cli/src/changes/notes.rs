//! Notes of the memory in the list of changes.

use lobster_core::{InputError, NewNote, RecordRef, Result, SavedNote, Timestamp, Vector, Writer};
use serde::Deserialize;
use serde_json::{Value as Json, json};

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
    replaces: Option<u64>,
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
            vector: self.vector.clone().map(Vector::from),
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
