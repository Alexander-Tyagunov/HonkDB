//! The memory: short notes that people and agents keep for the next one.
//!
//! The notes are records of one collection, so the history, an undo, a purge, a backup and an export
//! work for them. The difference is who writes the fields: the engine sets the writer, its role, the
//! version and the times, and refuses a normal write. So a reader can trust these fields, but never
//! the text.
//!
//! A note belongs to a collection (`about`), to a space such as `user:42`, to both or to none.

mod rank;
mod recall;
mod secrets;

use std::cmp::Ordering;

use lobster_store::{Direction, Feature};

use crate::catalog::validate_new_name;
use crate::database::damaged_schema;
use crate::error::{ErrorCode, InputError, cut};
use crate::invisible::is_invisible;
use crate::record::Reader;
use crate::{Catalog, Collection, Field, Result, Timestamp, Type, Value, Writer, keys};

pub use recall::{Recall, Recalled};

/// The name of a memory that a first note makes.
const NAME: &str = "memories";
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

/// The positions of the fields.
#[derive(Clone, Copy)]
enum Place {
    Topic,
    Text,
    Also,
    About,
    Space,
    Source,
    Pinned,
    Until,
    By,
    Role,
    Version,
    Created,
    Updated,
}

/// The fields of the memory, in the order of [`Place`].
fn fields() -> Vec<Field> {
    let must = |field: Field| Field { required: true, ..field };
    let text = |name: &str| Field::new(name, Type::String);
    vec![
        must(text("topic").indexed()),
        must(text("text")),
        text("also"),
        // The number of the collection, because a name can change.
        Field::new("about", Type::Int),
        text("space"),
        text("source"),
        must(Field::new("pinned", Type::Bool)),
        Field::new("until", Type::Timestamp),
        must(text("by")),
        must(text("role")),
        must(Field::new("version", Type::Int)),
        must(Field::new("created", Type::Timestamp)),
        must(Field::new("updated", Type::Timestamp)),
        // For the next version, so that it opens the same files. This one writes no value there.
        text("links"),
        text("model"),
        text("vector"),
    ]
}

/// What a client sends for a note.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NewNote {
    /// The short name, such as `refund rule`. A later note with the same topic, collection and space
    /// takes the place of this one.
    pub topic: String,
    /// The note itself.
    pub text: String,
    /// Other words that somebody can search for.
    pub also: Option<String>,
    /// The collection that the note is about.
    pub about: Option<String>,
    /// Whom or what the note is for, such as `user:42`. A recall without a space does not find it.
    pub space: Option<String>,
    /// Where the client has this from. Nobody checks it.
    pub source: Option<String>,
    /// It comes before others, and an agent sees it in the schema. Without a value, a note that replaces
    /// another one keeps the pin of that one.
    pub pinned: Option<bool>,
    /// Nobody gets the note after this time.
    pub until: Option<Timestamp>,
    /// The version of the note that this one replaces. Without it, a note with other content is an
    /// error, because the client did not see it.
    pub replaces: Option<u64>,
}

/// What [`Writer::remember`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SavedNote {
    /// The id of the note.
    pub id: u64,
    /// It is 1 for a new note, and then one more for each change.
    pub version: u64,
    /// `false` when the same note was there already.
    pub is_changed: bool,
}

/// A note of the memory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    /// The id of the record.
    pub id: u64,
    /// The short name.
    pub topic: String,
    /// The note itself.
    pub text: String,
    /// Other words for a search.
    pub also: Option<String>,
    /// The collection that it is about.
    pub about: Option<String>,
    /// Whom or what it is for.
    pub space: Option<String>,
    /// Where the writer has it from. Nobody checked it.
    pub source: Option<String>,
    /// It comes before others.
    pub pinned: bool,
    /// Nobody gets it after this time.
    pub until: Option<Timestamp>,
    /// The name of the token or the program that wrote it. The engine sets it.
    pub by: String,
    /// The right of the writer: `admin`, `write` or a role of the database. The engine sets it.
    pub role: String,
    /// The number of the version, from 1.
    pub version: u64,
    /// The time of the first version.
    pub created: Timestamp,
    /// The time of this version.
    pub updated: Timestamp,
    /// The number of the collection in `about`.
    number: Option<u32>,
}

impl Note {
    /// Reads a note, without the name of its collection.
    fn read(id: u64, bytes: &[u8]) -> Result<Self> {
        let mut reader = Reader::new(bytes, 0);
        let mut values = Vec::with_capacity(13);
        for _ in 0..13 {
            values.push(reader.value()?);
        }
        Self::of(id, &values)
    }

    fn of(id: u64, values: &[Value<'_>]) -> Result<Self> {
        let at = |place: Place| &values[place as usize];
        let text = |place| match at(place) {
            Value::Str(text) => Some(text.to_string()),
            _ => None,
        };
        let time = |place| match at(place) {
            Value::Timestamp(time) => Some(*time),
            _ => None,
        };
        let version = match at(Place::Version) {
            Value::Int(version) => u64::try_from(*version).ok(),
            _ => None,
        };
        Ok(Self {
            id,
            topic: text(Place::Topic).ok_or_else(damaged_schema)?,
            text: text(Place::Text).ok_or_else(damaged_schema)?,
            also: text(Place::Also),
            about: None,
            space: text(Place::Space),
            source: text(Place::Source),
            pinned: matches!(at(Place::Pinned), Value::Bool(true)),
            until: time(Place::Until),
            by: text(Place::By).ok_or_else(damaged_schema)?,
            role: text(Place::Role).ok_or_else(damaged_schema)?,
            version: version.ok_or_else(damaged_schema)?,
            created: time(Place::Created).ok_or_else(damaged_schema)?,
            updated: time(Place::Updated).ok_or_else(damaged_schema)?,
            number: match at(Place::About) {
                Value::Null => None,
                Value::Int(number) => Some(u32::try_from(*number).map_err(|_| damaged_schema())?),
                _ => return Err(damaged_schema()),
            },
        })
    }

    fn values(&self) -> Vec<Value<'_>> {
        let text = |text: &'_ str| Value::Str(text.to_owned().into());
        let optional = |value: &Option<String>| value.as_deref().map_or(Value::Null, text);
        vec![
            text(&self.topic),
            text(&self.text),
            optional(&self.also),
            self.number.map_or(Value::Null, |number| Value::Int(number.into())),
            optional(&self.space),
            optional(&self.source),
            Value::Bool(self.pinned),
            self.until.map_or(Value::Null, Value::Timestamp),
            text(&self.by),
            text(&self.role),
            Value::Int(self.version as i64),
            Value::Timestamp(self.created),
            Value::Timestamp(self.updated),
            Value::Null,
            Value::Null,
            Value::Null,
        ]
    }

    fn is_old(&self, now: Timestamp) -> bool {
        self.until.is_some_and(|until| until <= now)
    }

    fn has_content_of(&self, other: &Self) -> bool {
        let content = |note: &Self| {
            let Self { text, also, source, pinned, until, .. } = note.clone();
            (text, also, source, pinned, until)
        };
        content(self) == content(other)
    }
}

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
        self.collections.iter().find(|collection| collection.memory)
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
        if self.is_client() {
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
        self.create_collection(name, fields())?;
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
            if self.change.limits.is_some() || self.is_client() {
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
        match &self.change.limits {
            Some(_) => self.writable_memory().map(drop),
            None => Ok(()),
        }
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
            .hint("the owner can make one with create_memory, and permit it in the role")
            .into()
    }

    fn writable_memory(&self) -> Result<usize> {
        let position = self.catalog.collections.iter().position(|collection| collection.memory);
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

    /// Returns `true` for a client that is not the owner.
    pub(crate) fn is_client(&self) -> bool {
        self.change.guarded.is_some()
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
            role,
            version: 1,
            created: now,
            updated: now,
            number: about.map(|collection| collection.number),
        })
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
            if self.is_client() && old.into_iter().chain(new).any(is_of_owner) {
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
