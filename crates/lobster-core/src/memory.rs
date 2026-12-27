//! The memory: short notes that people and agents keep for the next one.
//!
//! The notes are records of one collection, so the history, an undo, a purge, a backup and an export
//! work for them. The difference is who writes the fields: the engine sets the writer, its role, the
//! version and the times, and refuses a normal write. So a reader can trust these fields, but never
//! the text.
//!
//! A note belongs to a collection (`about`), to a space such as `user:42`, to both or to none.

mod head;
mod kept;
mod links;
mod note;
mod rank;
mod recall;
mod secrets;
mod vector;

use std::cmp::Ordering;

use lobster_store::{Direction, Feature};

use crate::catalog::validate_new_name;
use crate::database::damaged_schema;
use crate::error::{ErrorCode, InputError, cut};
use crate::invisible::is_invisible;
use crate::{Catalog, Collection, NoteRight, Result, Timestamp, Value, Writer, keys};

pub(crate) use kept::Notes;
use links::MAX_LINKS;
pub use note::{NewNote, Note, SavedNote};
use note::{Place, fields};
pub use recall::{Recall, Recalled};
pub use vector::Vector;

/// The name of a memory that a first note makes.
pub(crate) const NAME: &str = "memories";
/// The most notes of a database. A recall reads all of them, so this is also the limit for its time.
pub(crate) const MAX_NOTES: u64 = 10_000;
/// The most notes of one client with a role, so that it cannot fill the memory of the others.
const MAX_NOTES_WITH_ROLE: usize = 1_000;
/// The most bytes of the parts of a note.
const MAX_TOPIC: usize = 120;
const MAX_TEXT: usize = 4_000;
const MAX_ALSO: usize = 1_000;
const MAX_SPACE: usize = 200;
const MAX_SOURCE: usize = 400;
/// The roles of clients that can use the complete database. No role of a database can have these names.
const OWNER: &str = "admin";
const WRITER: &str = "write";
/// A full memory loses at most this many old notes in one change.
const MAX_REMOVED: usize = 100;

/// How much a role can do: the owner, a client for all records, or one with a role of the database.
fn rank(role: &str) -> u8 {
    match role {
        OWNER => 2,
        WRITER => 1,
        _ => 0,
    }
}

/// Compares the rights of a client with the ones of the writer of a note. Two different roles of a
/// database have no order.
fn compare(client: &str, writer: &str) -> Option<Ordering> {
    let order = rank(client).cmp(&rank(writer));
    (order != Ordering::Equal || client == writer).then_some(order)
}

/// Returns `true` when a client with a role of the database can know about a note: it is from a client
/// for all records, or from its own role.
fn can_see(client: &str, writer: &str) -> bool {
    rank(writer) >= rank(WRITER) || client == writer
}

impl Catalog {
    /// The collection with the notes, or `None` when the database has no memory.
    pub fn memory(&self) -> Option<&Collection> {
        self.collections.iter().find(|collection| collection.memory && !self.hides_memory())
    }

    /// Checks that nobody changed the fields and the rules of the memory.
    pub(crate) fn check_memory(&self) -> std::result::Result<(), InputError> {
        let mut found = self.collections.iter().filter(|collection| collection.memory);
        let Some(memory) = found.next() else { return Ok(()) };
        let has_rules = !(memory.checks.is_empty()
            && memory.computed.is_empty()
            && memory.together.is_empty()
            && memory.triggers.is_empty());
        // A note that goes away must not change or stop a record of another collection.
        if let Some((c, f)) = self.links_to(&memory.name).first() {
            let source = &self.collections[*c];
            let error = format!("{}.{} cannot link to a note", source.name, source.fields[*f].name);
            return Err(InputError::new(error).hint("it is the memory of the database"));
        }
        if found.next().is_some() || has_rules || memory.fields != fields() {
            let error = format!("the fields and the rules of {} cannot change", memory.name);
            return Err(InputError::new(error).hint("it is the memory of the database"));
        }
        Ok(())
    }
}

/// Keeps the usual name of the memory free. The text is the same for each database, so it does not
/// tell a client that must not know it that there are notes.
pub(crate) fn check_free(name: &str) -> std::result::Result<(), InputError> {
    if name != NAME {
        return Ok(());
    }
    Err(InputError::new(format!("'{name}' is a reserved name"))
        .hint("only the notes of agents can have it: use another name"))
}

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
fn topic_of(text: &str) -> String {
    let words = text.split(|c: char| c.is_whitespace() || c == '_' || c == '-');
    let words: Vec<String> = words.filter(|word| !word.is_empty()).map(str::to_lowercase).collect();
    words.join(" ")
}

fn check_text(name: &str, text: &str, max: usize) -> std::result::Result<(), InputError> {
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

impl Writer<'_> {
    /// Makes the collection for the notes. Its name is `memories` when the caller gives none.
    pub fn create_memory(&mut self, name: Option<&str>) -> Result<()> {
        self.refuse_role("make the memory")?;
        if self.catalog.notes < NoteRight::Write || !self.is_owner() {
            return Err(InputError::new("only the owner can make the memory")
                .code(ErrorCode::NotAllowed)
                .hint("use lobster memory create, or a token with the role admin")
                .into());
        }
        if let Some(memory) = self.catalog.memory() {
            let error = format!("the database has a memory already: {}", memory.name);
            return Err(InputError::new(error).into());
        }
        let name = name.unwrap_or(NAME);
        validate_new_name(name)?;
        if self.catalog.position(name).is_ok() {
            let hint = "make the memory with create_memory and another name";
            let error = InputError::new(format!("collection '{}' exists already", cut(name)));
            return Err(error.hint(hint).into());
        }
        self.add_collection(name, fields())?;
        self.txn.use_feature(Feature::Memory)?;
        if let Some(memory) = self.catalog.collections.last_mut() {
            memory.memory = true;
        }
        self.change_schema();
        Ok(())
    }

    /// Saves a note. The first one of the owner makes the memory. Nobody else can make it, because
    /// earlier versions of LobsterDB cannot open the file after that.
    ///
    /// `is_owner` is `true` for the owner of the database. Nobody else can change a note of the owner.
    pub fn remember(&mut self, new: &NewNote, is_owner: bool) -> Result<SavedNote> {
        let role = self.role_for_notes(is_owner);
        if self.catalog.memory().is_none() {
            if self.change.limits.is_some()
                || self.catalog.notes < NoteRight::Write
                || !self.is_owner()
            {
                return Err(self.no_memory());
            }
            self.create_memory(None)?;
        }
        let c = self.writable_memory()?;
        let now = Timestamp::now();
        let note = self.new_note(new, role, now)?;
        let Some(old) = self.same_topic(c, &note)? else {
            if new.replaces.is_some() {
                return Err(InputError::new("the memory has no note with this topic")
                    .code(ErrorCode::RecordNotFound)
                    .hint("leave replaces out to save a new note")
                    .into());
            }
            self.make_room(c, &note, now)?;
            let id = self.write_note(|writer, name| writer.insert(name, None, &note.values()))?;
            return Ok(SavedNote { id, version: 1, is_changed: true });
        };
        let note = Note { pinned: new.pinned.unwrap_or(old.pinned), ..note };
        // The client can send a note again when it got no answer.
        // With more rights, the note gets a new version, so that a client with fewer cannot change it.
        if !old.is_old(now) && old.role == note.role && old.has_content_of(&note) {
            return Ok(SavedNote { id: old.id, version: old.version, is_changed: false });
        }
        if new.replaces.is_some_and(|version| version != old.version) {
            return Err(changed());
        }
        if new.replaces.is_none() && !old.is_old(now) {
            let error = InputError::new("the memory has another note with this topic");
            let hint = "read it with recall and its topic. To replace it, send its version in \
                        replaces. For another fact, use another topic";
            return Err(error.code(ErrorCode::NoteExists).hint(hint).into());
        }
        let version = old.version.saturating_add(1);
        let note = Note { id: old.id, version, created: old.created, ..note };
        let changes: Vec<_> = note.values().into_iter().enumerate().collect();
        self.write_note(|writer, name| writer.update(name, old.id, &changes))?;
        Ok(SavedNote { id: old.id, version, is_changed: true })
    }

    /// Deletes a note. With a version, it must still be this one. The history keeps the note, so the
    /// owner can remove it for ever with a purge.
    pub fn forget(&mut self, id: u64, version: Option<u64>, is_owner: bool) -> Result<()> {
        let role = self.role_for_notes(is_owner);
        let c = self.writable_memory()?;
        let missing = || {
            InputError::new(format!("the memory has no note {id}")).code(ErrorCode::RecordNotFound)
        };
        if self.is_added(c, id) || self.is_hidden(c, id)? {
            return Err(missing().into());
        }
        let bytes = self.stored(c, id)?.ok_or_else(missing)?;
        let note = Note::read(id, &bytes)?;
        let is_of_other_role = self.change.limits.is_some() && !can_see(&role, &note.role);
        if is_of_other_role || !self.shows_about(&note) {
            return Err(missing().into());
        }
        if compare(&role, &note.role).is_none_or(Ordering::is_lt) {
            return Err(not_yours());
        }
        if version.is_some_and(|version| version != note.version) {
            return Err(changed());
        }
        self.write_note(|writer, name| writer.delete(name, id))
    }

    /// Checks that the client can save and delete notes.
    pub fn check_note_right(&self) -> Result<()> {
        if self.change.limits.is_none() && self.catalog.notes == NoteRight::Write {
            return Ok(());
        }
        self.writable_memory().map(drop)
    }

    /// The role that the engine writes into a note.
    fn role_for_notes(&self, is_owner: bool) -> String {
        match &self.change.limits {
            Some(limits) => limits.role.clone(),
            None if is_owner => OWNER.to_owned(),
            None => WRITER.to_owned(),
        }
    }

    fn no_memory(&self) -> crate::Error {
        InputError::new("this client has no memory here")
            .code(ErrorCode::NotAllowed)
            .hint(
                "the owner can make one with create_memory, and permit it in the role, or with \
                 lobster user change --knowledge",
            )
            .into()
    }

    fn writable_memory(&self) -> Result<usize> {
        let position = self.catalog.collections.iter().position(|collection| collection.memory);
        let position = position.filter(|_| self.catalog.notes == NoteRight::Write);
        let Some(c) = position else { return Err(self.no_memory()) };
        if let Some(limits) = &self.change.limits
            && limits.memory.is_none()
        {
            return Err(self.no_memory());
        }
        if let Some(limits) = &self.change.limits {
            limits.can_write_notes()?;
        }
        Ok(c)
    }

    /// Returns `false` for a note about a collection that the client cannot see.
    fn shows_about(&self, note: &Note) -> bool {
        note.number.is_none_or(|number| self.catalog().numbered(number).is_some())
    }

    /// Checks what the client sent, and adds what only the engine knows.
    fn new_note(&self, new: &NewNote, role: String, now: Timestamp) -> Result<Note> {
        let topic = topic_of(&new.topic);
        check_text("topic", &topic, MAX_TOPIC)?;
        check_visible("topic", &topic)?;
        // A key has another form in the comparable topic.
        check_secret("topic", &new.topic)?;
        check_secret("reason", self.change.reason().unwrap_or_default())?;
        check_visible("space", new.space.as_deref().unwrap_or_default())?;
        check_text("text", &new.text, MAX_TEXT)?;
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
                Some(bytes) if !self.is_hidden(c, *id)? => {
                    let note = Note::read(*id, &bytes)?;
                    let is_of_other_role =
                        self.change.limits.is_some() && !can_see(role, &note.role);
                    !is_of_other_role && self.shows_about(&note) && !note.is_old(now)
                }
                _ => false,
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

    /// Finds the note that a new one replaces: the same topic, collection and space, from a client with
    /// the same rights or fewer. A note of a client with more rights is an error. A role of the
    /// database has its own notes, so it cannot prepare a topic for the clients with more rights.
    fn same_topic(&mut self, c: usize, new: &Note) -> Result<Option<Note>> {
        let now = new.created;
        // An earlier change of this transaction can have added the note.
        let topic = Place::Topic as usize;
        self.write_index(c, topic)?;
        let value = Value::Str(new.topic.as_str().into());
        let (start, end) = (keys::index(&value, 0), keys::index(&value, u64::MAX));
        let mut ids = Vec::new();
        let tree = self.txn.tree(&self.catalog.collections[c].index_tree(topic))?;
        let mut range = tree.range(&start, Some(&end), Direction::Forward)?;
        while let Some(entry) = range.next_entry()? {
            ids.push(keys::id_of(entry.key()).ok_or_else(damaged_schema)?);
        }
        let mut found = None;
        for id in ids {
            let Some(bytes) = self.stored(c, id)? else { continue };
            self.change.work.step(bytes.len())?;
            let note = Note::read(id, &bytes)?;
            if note.number != new.number || note.space != new.space {
                continue;
            }
            if self.is_hidden(c, id)? || !self.shows_about(&note) {
                continue;
            }
            match compare(&new.role, &note.role) {
                // Nobody gets this note any more, so its topic is free.
                Some(Ordering::Less) if note.is_old(now) => {}
                Some(Ordering::Less) => return Err(not_yours()),
                Some(Ordering::Equal) => found = Some(note),
                Some(Ordering::Greater) if rank(&note.role) > 0 && found.is_none() => {
                    found = Some(note);
                }
                _ => {}
            }
        }
        Ok(found)
    }

    /// Makes sure that there is a place for one more note. Notes that are too old go first.
    fn make_room(&mut self, c: usize, new: &Note, now: Timestamp) -> Result<()> {
        let is_limited = self.change.limits.is_some();
        let tree = self.txn.tree(&self.catalog.collections[c].records_tree())?;
        let is_full = tree.len() >= MAX_NOTES;
        if !is_full && !is_limited {
            return Ok(());
        }
        let (mut own, mut old) = (0, Vec::new());
        let mut range = tree.range(&[], None, Direction::Forward)?;
        while let Some(entry) = range.next_entry()? {
            let id = keys::id_of(entry.key()).ok_or_else(damaged_schema)?;
            let bytes = entry.value()?;
            self.change.work.step(bytes.len())?;
            let note = Note::read(id, &bytes)?;
            if note.is_old(now) && old.len() < MAX_REMOVED {
                old.push(id);
            } else if note.by == new.by && note.role == new.role {
                own += 1;
            }
        }
        if is_limited && own >= MAX_NOTES_WITH_ROLE {
            let error =
                format!("a client with a role can have at most {MAX_NOTES_WITH_ROLE} notes");
            return Err(InputError::new(error).hint("forget some of them first").into());
        }
        if !is_full {
            return Ok(());
        }
        if old.is_empty() {
            let error = InputError::new(format!("the memory has {MAX_NOTES} notes, and is full"));
            let hint = "forget some, or keep these facts as records of a normal collection";
            return Err(error.hint(hint).into());
        }
        // The engine removes them, and not the client, so its role does not matter.
        let limits = self.change.limits.take();
        let result = old
            .into_iter()
            .try_for_each(|id| self.write_note(|writer, name| writer.delete(name, id)));
        self.change.limits = limits;
        result
    }

    /// Runs a write of the memory. All others fail in [`Self::check_note`].
    fn write_note<T>(&mut self, write: impl FnOnce(&mut Self, &str) -> Result<T>) -> Result<T> {
        let name = self.catalog.memory().map(|memory| memory.name.clone());
        let name = name.ok_or_else(|| self.no_memory())?;
        self.change.writes_note = true;
        let result = write(self, &name);
        self.change.writes_note = false;
        result
    }

    /// Refuses a normal write to the memory, because its fields say who wrote a note. An undo can give
    /// a note back, but only the owner can undo a change of a note of the owner.
    pub(crate) fn check_note(
        &self,
        c: usize,
        old: Option<&[Value<'_>]>,
        new: Option<&[Value<'_>]>,
    ) -> Result<()> {
        let collection = &self.catalog.collections[c];
        if !collection.memory || self.change.writes_note {
            return Ok(());
        }
        if self.change.gives_back {
            let is_of_owner = |values: &[Value<'_>]| {
                let role = values.get(Place::Role as usize);
                matches!(role, Some(Value::Str(role)) if **role == *OWNER)
            };
            if !self.is_owner() && old.into_iter().chain(new).any(is_of_owner) {
                return Err(not_yours());
            }
            return Ok(());
        }
        Err(InputError::new(format!("{} is the memory of the database", collection.name))
            .code(ErrorCode::NotAllowed)
            .hint("use remember to save a note, and forget to delete one")
            .into())
    }
}

fn changed() -> crate::Error {
    let error = InputError::new("the note has another version now");
    error.code(ErrorCode::RecordChanged).hint("read it again with recall").into()
}

fn not_yours() -> crate::Error {
    InputError::new("a client with other rights wrote this note")
        .code(ErrorCode::NotAllowed)
        .hint("use another topic, or ask the owner of the database to change it")
        .into()
}
