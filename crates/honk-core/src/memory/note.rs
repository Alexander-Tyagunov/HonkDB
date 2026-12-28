//! A note, and how it becomes a record.

use super::about::{self, Kept, RecordRef};
use super::{Vector, links};
use crate::database::damaged_schema;
use crate::record::Reader;
use crate::{Field, Result, Timestamp, Type, Value};

/// The positions of the fields.
#[derive(Clone, Copy)]
pub(super) enum Place {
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
    Links,
    Model,
    Vector,
    Record,
    Cites,
}

/// The number of the fields.
const PLACES: usize = Place::Cites as usize + 1;

/// The fields of the memory, in the order of [`Place`].
pub(super) fn fields() -> Vec<Field> {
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
        // The numbers of other notes, with a space between them.
        text("links"),
        // The model of the vector, and its numbers as one character each.
        text("model"),
        text("vector"),
        // The record that the note is about, and the records that it cites, see `about::to_text`.
        text("record").indexed(),
        text("cites"),
    ]
}

/// What a client sends for a note.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NewNote {
    /// The short name, such as `refund rule`. A later note with the same topic, collection, record
    /// and space takes the place of this one.
    pub topic: String,
    /// The note itself.
    pub text: String,
    /// Other words that somebody can search for.
    pub also: Option<String>,
    /// The collection that the note is about.
    pub about: Option<String>,
    /// The record of this collection that the note is about. The note exists only for a client that can
    /// read the record.
    pub record: Option<u64>,
    /// Whom or what the note is for, such as `user:42`. A recall without a space does not find it.
    pub space: Option<String>,
    /// Where the client has this from. Nobody checks it.
    pub source: Option<String>,
    /// It comes before others, and an agent sees it in the schema. Without a value, a note that replaces
    /// another one keeps the pin of that one.
    pub pinned: Option<bool>,
    /// Nobody gets the note after this time.
    pub until: Option<Timestamp>,
    /// The ids of other notes that belong to this one. A recall that finds one of them also finds the
    /// others.
    pub links: Vec<u64>,
    /// The records that show why the note is true.
    pub cites: Vec<RecordRef>,
    /// The meaning of the note, from a model of the client.
    pub vector: Option<Vector>,
    /// The version of the note that this one replaces. Without it, a note with other content is an
    /// error, because the client did not see it.
    pub replaces: Option<u64>,
}

/// What [`Writer::remember`](crate::Writer::remember) did.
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
    /// The record of this collection that it is about.
    pub record: Option<u64>,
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
    /// The ids of the linked notes. A recall has only the ones that the client can get.
    pub links: Vec<u64>,
    /// The records that show why it is true. A recall has only the ones that the client can read.
    pub cites: Vec<RecordRef>,
    /// The same records as the note keeps them.
    pub(super) cited: Vec<Kept>,
    /// The model of the vector, and the vector as the record keeps it.
    pub(super) vector: Option<(String, String)>,
    /// The number of the collection in `about`.
    pub(super) number: Option<u32>,
}

impl Note {
    /// Reads a note, without the names of the collections.
    pub(super) fn read(id: u64, bytes: &[u8]) -> Result<Self> {
        let mut reader = Reader::new(bytes, 0);
        let mut values = Vec::with_capacity(PLACES);
        for _ in 0..PLACES {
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
        let number = match at(Place::About) {
            Value::Null => None,
            Value::Int(number) => Some(u32::try_from(*number).map_err(|_| damaged_schema())?),
            _ => return Err(damaged_schema()),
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
            links: links::from_text(text(Place::Links).as_deref())?,
            vector: text(Place::Model).zip(text(Place::Vector)),
            record: about::record_from_text(text(Place::Record).as_deref(), number)?,
            cites: Vec::new(),
            cited: about::from_text(text(Place::Cites).as_deref())?,
            number,
        })
    }

    pub(super) fn values(&self) -> Vec<Value<'_>> {
        let text = |text: &'_ str| Value::Str(text.to_owned().into());
        let optional = |value: &Option<String>| value.as_deref().map_or(Value::Null, text);
        let vector = self.vector.as_ref();
        let record: Vec<Kept> = self.number.zip(self.record).into_iter().collect();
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
            optional(&links::to_text(&self.links)),
            vector.map_or(Value::Null, |(model, _)| text(model)),
            vector.map_or(Value::Null, |(_, numbers)| text(numbers)),
            optional(&about::to_text(&record)),
            optional(&about::to_text(&self.cited)),
        ]
    }

    pub(super) fn is_old(&self, now: Timestamp) -> bool {
        self.until.is_some_and(|until| until <= now)
    }

    pub(super) fn has_content_of(&self, other: &Self) -> bool {
        let content = |note: &Self| {
            let Self { text, also, source, pinned, until, links, cited, vector, .. } = note.clone();
            (text, also, source, pinned, until, links, cited, vector)
        };
        content(self) == content(other)
    }
}
