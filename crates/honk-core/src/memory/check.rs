//! Checks what a client sends for a note.

use super::links::MAX_LINKS;
use super::{NewNote, Note, secrets};
use crate::error::{ErrorCode, InputError};
use crate::invisible::is_invisible;
use crate::{Result, Timestamp, Writer};

/// The most bytes of the parts of a note.
const MAX_TOPIC: usize = 120;
const MAX_TEXT: usize = 4_000;
const MAX_ALSO: usize = 1_000;
pub(super) const MAX_SPACE: usize = 200;
const MAX_SOURCE: usize = 400;

/// Refuses a name that looks the same as another one, or that hides a part of itself.
fn check_visible(name: &str, text: &str) -> std::result::Result<(), InputError> {
    if !text.chars().any(is_invisible) {
        return Ok(());
    }
    let error = format!("the {name} of a note has a character that nobody can see");
    Err(InputError::new(error)
        .code(ErrorCode::InvalidValue)
        .hint("write it without this character"))
}

/// Refuses a text that looks like it has a key or a password.
fn check_secret(name: &str, text: &str) -> std::result::Result<(), InputError> {
    if !secrets::is_in(text) {
        return Ok(());
    }
    let hint = "everyone who reads the memory would see it. Say where the secret is, and not what \
                it is";
    let error = format!("the {name} of a note looks like it has a secret");
    Err(InputError::new(error).code(ErrorCode::InvalidValue).hint(hint))
}

/// Makes a topic comparable: small letters, and one space in the place of spaces, `_` and `-`.
pub(super) fn topic_of(text: &str) -> String {
    let words = text.split(|c: char| c.is_whitespace() || c == '_' || c == '-');
    let words: Vec<String> = words.filter(|word| !word.is_empty()).map(str::to_lowercase).collect();
    words.join(" ")
}

pub(super) fn check_text(
    name: &str,
    text: &str,
    max: usize,
) -> std::result::Result<(), InputError> {
    let error = |what: String| InputError::new(what).code(ErrorCode::InvalidValue);
    if text.trim().is_empty() {
        return Err(error(format!("the {name} of a note is empty")));
    }
    if text.len() > max {
        let hint = "keep one fact in one note, and long texts in a normal collection";
        return Err(error(format!("the {name} of a note has at most {max} bytes")).hint(hint));
    }
    if text.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\t')) {
        return Err(error(format!("the {name} of a note has a control character")));
    }
    check_secret(name, text)
}

impl NewNote {
    /// Checks the texts of the note, without the database: their lengths, and that they have no secret. A
    /// writer does it again. It is for a client that uses the texts before, such as for a vector.
    pub fn check_texts(&self) -> Result<()> {
        let topic = topic_of(&self.topic);
        check_text("topic", &topic, MAX_TOPIC)?;
        check_visible("topic", &topic)?;
        // A key has another form in the comparable topic.
        check_secret("topic", &self.topic)?;
        check_text("text", &self.text, MAX_TEXT)?;
        let also = self.also.as_deref().map(str::trim);
        also.map(|also| check_text("also", also, MAX_ALSO)).transpose()?;
        Ok(())
    }

    /// The text that a model gets for the vector of the note. All programs use the same one, so that a
    /// question finds each note in the same way.
    #[must_use]
    pub fn text_for_vector(&self) -> String {
        format!("{}. {} {}", self.topic, self.text, self.also.as_deref().unwrap_or_default())
    }
}

impl Writer<'_> {
    /// Checks what the client sent, and adds what only the engine knows.
    pub(super) fn new_note(&self, new: &NewNote, role: String, now: Timestamp) -> Result<Note> {
        new.check_texts()?;
        let topic = topic_of(&new.topic);
        check_secret("reason", self.change.reason().unwrap_or_default())?;
        check_visible("space", new.space.as_deref().unwrap_or_default())?;
        let optional = |name, text: &Option<String>, max| -> Result<Option<String>> {
            // An empty one is a mistake of the client. Without its space, a note is for everybody.
            let text = text.as_deref().map(str::trim);
            text.map(|text| check_text(name, text, max)).transpose()?;
            Ok(text.map(str::to_owned))
        };
        let about = new.about.as_ref().map(|name| self.catalog().collection(name)).transpose()?;
        if about.is_some_and(|about| about.memory) {
            return Err(InputError::new("a note cannot be about the memory itself").into());
        }
        if new.until.is_some_and(|until| until <= now) {
            let error = InputError::new("until is not in the future");
            return Err(error.code(ErrorCode::InvalidValue).into());
        }
        let record = match (new.record, &new.about) {
            (None, _) => None,
            (Some(id), Some(about)) => Some(self.record_for_note(about, id)?.1),
            (Some(_), None) => {
                let error = InputError::new("a note about a record needs its collection in about");
                return Err(error.code(ErrorCode::InvalidValue).into());
            }
        };
        if new.cites.len() > MAX_LINKS {
            let error = InputError::new(format!("a note cites at most {MAX_LINKS} records"));
            return Err(error.code(ErrorCode::InvalidValue).into());
        }
        let cited = new.cites.iter().map(|cite| self.record_for_note(&cite.collection, cite.id));
        let mut cited = cited.collect::<Result<Vec<_>>>()?;
        cited.sort_unstable();
        cited.dedup();
        let model = new.vector.as_ref().map(|vector| vector.model.as_str()).unwrap_or_default();
        check_visible("model", model)?;
        check_secret("model", model)?;
        let vector = new.vector.as_ref();
        let vector =
            vector.map(|vector| Ok::<_, InputError>((vector.model.clone(), vector.to_text()?)));
        Ok(Note {
            id: 0,
            topic,
            text: new.text.trim().to_owned(),
            also: optional("other words", &new.also, MAX_ALSO)?,
            about: new.about.clone(),
            space: optional("space", &new.space, MAX_SPACE)?,
            source: optional("source", &new.source, MAX_SOURCE)?,
            pinned: new.pinned == Some(true),
            until: new.until,
            by: self.change.author().unwrap_or("unknown").to_owned(),
            version: 1,
            created: now,
            updated: now,
            links: self.links_of(new, &role, now)?,
            record,
            cites: Vec::new(),
            cited,
            vector: vector.transpose()?,
            role,
            number: about.map(|collection| collection.number),
        })
    }

    /// Checks the links of a new note. A note that the client cannot get is the same as a missing one.
    fn links_of(&self, new: &NewNote, role: &str, now: Timestamp) -> Result<Vec<u64>> {
        let mut links = new.links.clone();
        links.sort_unstable();
        links.dedup();
        if links.len() > MAX_LINKS {
            let error = InputError::new(format!("a note has at most {MAX_LINKS} links"));
            return Err(error.code(ErrorCode::InvalidValue).into());
        }
        let c = self.writable_memory()?;
        for id in &links {
            let can_get = match self.stored(c, *id)? {
                Some(bytes) => self.can_get(c, *id, &bytes, role, Some(now))?,
                None => false,
            };
            if !can_get {
                return Err(InputError::new(format!("the memory has no note {id} for a link"))
                    .code(ErrorCode::RecordNotFound)
                    .hint("use the ids that recall shows")
                    .into());
            }
        }
        Ok(links)
    }
}
