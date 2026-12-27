//! Reads the memory for `/v1/recall`, for an agent and for the description of the schema.

use lobster_core::{By, Found, Note, Recall, Recalled, Result, Snapshot, Step, Vector};
use serde::Deserialize;
use serde_json::{Map, Value as Json, json};

use crate::mcp::TIMEOUT;
use crate::values::{self, Form, SentVector};

/// The most bytes of the notes in the description of the complete schema, and of one collection. An
/// agent reads them before it knows if it needs them.
const IN_SCHEMA: usize = 4_000;
const IN_COLLECTION: usize = 8_000;
/// The most notes in a description.
const MAX_DESCRIBED: usize = 50;

/// What a client asks for, see [`Recall`].
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub text: Option<String>,
    pub vector: Option<SentVector>,
    pub topic: Option<String>,
    pub about: Option<String>,
    /// The record of this collection.
    #[serde(default, deserialize_with = "values::id::optional")]
    pub record: Option<u64>,
    /// The ids of the notes.
    #[serde(default, deserialize_with = "values::id::list")]
    pub ids: Vec<u64>,
    pub space: Option<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub from_others: bool,
    pub limit: Option<usize>,
    pub max_bytes: Option<usize>,
    /// Also the way of the recall.
    #[serde(default)]
    pub steps: bool,
}

impl Request {
    /// The body of a `/v1/recall`.
    #[cfg(unix)]
    pub fn json(&self) -> String {
        json!({
            "text": self.text, "topic": self.topic, "about": self.about, "record": self.record,
            "ids": self.ids, "steps": self.steps,
            "space": self.space,
            "pinned": self.pinned, "from_others": self.from_others, "limit": self.limit,
            "max_bytes": self.max_bytes,
        })
        .to_string()
    }

    pub fn find(self, view: &Snapshot) -> Result<Recalled> {
        let timeout = Some(TIMEOUT);
        let Self {
            text,
            vector,
            topic,
            about,
            record,
            ids,
            space,
            pinned,
            from_others,
            limit,
            max_bytes,
            steps,
        } = self;
        // A long text is an error, and a client without the memory gets nothing.
        let question = text.as_deref().filter(|text| {
            view.memory().is_some() && !text.trim().is_empty() && text.len() <= Recall::MAX_TEXT
        });
        let vector = vector.map(Vector::from).or_else(|| question.and_then(values::vector_of));
        view.recall(&Recall {
            text,
            vector,
            topic,
            about,
            record,
            space,
            pinned,
            from_others,
            limit,
            max_bytes,
            ids,
            steps,
            timeout,
            for_schema: false,
        })
    }
}

/// The answer to a recall.
pub fn answer(found: &Recalled, form: Form) -> String {
    let notes: Json = found.notes.iter().map(|note| one(note, form)).collect();
    let mut answer =
        json!({ "notes": notes, "more": found.more, "from_others": found.from_others });
    if !found.steps.is_empty() {
        answer["steps"] = found.steps.iter().map(|one| step(one, form)).collect();
    }
    answer.to_string()
}

/// One step of a recall. The page of the graph shows them in their order.
fn step(step: &Step, form: Form) -> Json {
    let by = match step.by {
        By::Start => "start",
        By::Data => "data",
        By::About => "about",
        By::Words => "words",
        By::Meaning => "meaning",
        By::Link => "link",
    };
    let mut json = json!({ "by": by });
    match &step.found {
        Found::Note(id) => {
            json["note"] = form.id(*id);
            // More digits would only look exact.
            json["score"] = ((f64::from(step.score) * 100.0).round() / 100.0).into();
        }
        Found::Record(record) => json["record"] = record.to_string().into(),
    }
    if let Some(from) = step.from {
        json["from"] = from.into();
    }
    json
}

/// One note. A member without a value is not there, because an agent pays for each word.
pub fn one(note: &Note, form: Form) -> Json {
    let mut json = Map::new();
    let mut add = |name: &str, value: Json| {
        if !value.is_null() {
            json.insert(name.to_owned(), value);
        }
    };
    add("id", form.id(note.id));
    add("topic", note.topic.as_str().into());
    add("text", note.text.as_str().into());
    add("also", note.also.as_deref().into());
    add("about", note.about.as_deref().into());
    add("record", note.record.map(|id| form.id(id)).into());
    add("space", note.space.as_deref().into());
    add("source", note.source.as_deref().into());
    if !note.links.is_empty() {
        add("links", note.links.iter().map(|id| form.id(*id)).collect());
    }
    if !note.cites.is_empty() {
        add("cites", note.cites.iter().map(ToString::to_string).collect());
    }
    if note.pinned {
        add("pinned", true.into());
    }
    add("until", note.until.map(|until| until.to_string()).into());
    add("by", note.by.as_str().into());
    add("role", note.role.as_str().into());
    add("version", note.version.into());
    add("created", note.created.to_string().into());
    add("updated", note.updated.to_string().into());
    json.into()
}

/// The pinned notes of the owner for the description of the schema, and the number of the others. An
/// agent reads this before its work, so nobody else can put a text there.
pub fn of_schema(view: &Snapshot) -> Result<Recalled> {
    view.recall(&Recall {
        pinned: true,
        limit: Some(MAX_DESCRIBED),
        max_bytes: Some(IN_SCHEMA),
        timeout: Some(TIMEOUT),
        for_schema: true,
        ..Recall::default()
    })
}

/// The same for all notes about one collection, but not about one record of it.
pub fn of_collection(view: &Snapshot, name: &str) -> Result<Recalled> {
    view.recall(&Recall {
        about: Some(name.to_owned()),
        limit: Some(MAX_DESCRIBED),
        max_bytes: Some(IN_COLLECTION),
        timeout: Some(TIMEOUT),
        for_schema: true,
        ..Recall::default()
    })
}
