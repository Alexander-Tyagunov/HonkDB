//! A database on another computer. `honk app-link` reads it from its server.
//!
//! The windows draw all their content for each frame, and an answer needs longer than a frame. So a
//! [`View`] of a window never waits: it starts a request, says [`is_waiting`], and has the answer in a
//! later frame. Work on another thread uses a view that waits.
//!
//! The server gives each answer from its newest data. Two answers can thus show different moments.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::Hash;
use std::io;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use eframe::egui::Context;
use honk_core::{
    ChangeInfo, Collection, Error, ErrorCode, File, ID, InputError, QueryOptions, QueryResult,
    RecordChange, StoreError, Value,
};
use serde_json::{Value as Json, json};

use crate::connections::steps::Step;
use crate::data::Snapshot;
use crate::values::Values;

mod link;
mod schema;
mod views;

pub use crate::connections::text::sentence;
pub use crate::connections::{Place, Secrets, shown};
pub use link::{Connecting, Lost, Refused, Unknown, Wanted};
use link::{Link, until};
use schema::Schema;
pub use schema::Written;

type Read<T> = Result<T, Error>;

/// The server gives at most this number of rows.
pub const MOST_ROWS: usize = 100_000;
/// The records that one request reads.
const BATCH: usize = 100;
/// The requests for records of the table that can run at one time. The other places are for the rest of
/// the window.
const MOST_BATCHES: usize = 4;
/// The approximate bytes of the answers that the windows keep.
const MOST_KEPT: usize = 64 << 20;

/// An open connection. All copies are the same one.
#[derive(Clone)]
pub struct Cloud(Arc<Shared>);

struct Shared {
    link: Link,
    place: Place,
    ctx: Context,
    state: Mutex<State>,
}

struct State {
    schema: Arc<Schema>,
    /// Increases with each reload. An older answer stays on the screen until the new one is there.
    generation: u64,
    frame: u64,
    records: Kept<(String, u64), Option<Arc<Row>>>,
    /// The other answers by their request.
    answers: Kept<(&'static str, String), Arc<Json>>,
    /// The records that the last frame needed and that are not there.
    wanted: BTreeMap<String, BTreeSet<u64>>,
    batches: usize,
}

/// The values of a record: the stored ones by the names of the fields, and the computed ones in the order
/// of the schema.
#[derive(Debug)]
pub struct Row {
    names: Arc<[String]>,
    values: Vec<Value<'static>>,
    stored: usize,
}

impl Row {
    pub fn value(&self, field: &str) -> Read<Value<'_>> {
        let at = self.names[..self.stored].iter().position(|name| name == field);
        // Somebody added the field after this answer.
        Ok(at.map_or(Value::Null, |at| self.values[at].clone()))
    }

    pub fn computed(&self) -> &[Value<'static>] {
        &self.values[self.stored..]
    }
}

/// Why there is no answer. The windows show it again for each frame.
#[derive(Clone)]
enum Fault {
    /// The first answer is on its way.
    Waiting,
    Input(Box<InputError>),
    Other(String),
}

impl From<Error> for Fault {
    fn from(error: Error) -> Self {
        match error {
            Error::Input(error) => Self::Input(error.into()),
            other => Self::Other(other.to_string()),
        }
    }
}

impl From<Fault> for Error {
    fn from(fault: Fault) -> Self {
        match fault {
            Fault::Waiting => StoreError::Io(io::ErrorKind::WouldBlock.into()).into(),
            Fault::Input(error) => (*error).into(),
            Fault::Other(text) => InputError::new(text).into(),
        }
    }
}

impl From<Lost> for Error {
    fn from(lost: Lost) -> Self {
        InputError::new(lost.text).into()
    }
}

/// Answers that a window needs again.
struct Kept<K, T> {
    all: HashMap<K, Entry<T>>,
    size: usize,
}

struct Entry<T> {
    value: Option<Result<T, Fault>>,
    generation: u64,
    /// The last frame that showed it.
    frame: u64,
    size: usize,
}

impl<K, T> Default for Kept<K, T> {
    fn default() -> Self {
        Self { all: HashMap::new(), size: 0 }
    }
}

impl<K: Eq + Hash, T: Clone> Kept<K, T> {
    /// The answer that is there, and `true` when a request for a newer one is necessary.
    fn look(&mut self, key: K, generation: u64, frame: u64) -> (Option<Result<T, Fault>>, bool) {
        let new = || Entry { value: None, generation: 0, frame, size: 0 };
        let entry = self.all.entry(key).or_insert_with(new);
        entry.frame = frame;
        (entry.value.clone(), entry.generation != generation)
    }

    /// A request for this answer is on its way.
    fn start(&mut self, key: &K, generation: u64) {
        if let Some(entry) = self.all.get_mut(key) {
            entry.generation = generation;
        }
    }

    fn forget(&mut self, key: &K) {
        self.size -= self.all.remove(key).map_or(0, |entry| entry.size);
    }

    fn put(&mut self, key: &K, generation: u64, value: Result<T, Fault>, size: usize) {
        // It is not there after a purge, or a newer request is on its way.
        let Some(entry) = self.all.get_mut(key).filter(|entry| entry.generation == generation)
        else {
            return;
        };
        self.size = self.size + size - entry.size;
        entry.value = Some(value);
        entry.size = size;
        if self.size > MOST_KEPT {
            // The last two frames stay, or the window would ask for the same answers again and again.
            let frame = self.all.values().map(|entry| entry.frame).max().unwrap_or_default();
            self.all.retain(|_, entry| entry.frame + 1 >= frame);
            self.size = self.all.values().map(|entry| entry.size).sum();
        }
    }
}

/// The answer is on its way, so this is not a problem.
pub fn is_waiting(error: &Error) -> bool {
    matches!(error, Error::Store(StoreError::Io(e)) if e.kind() == io::ErrorKind::WouldBlock)
}

impl Cloud {
    /// Connects and reads the schema. It runs until the server answered, so it is not for the thread of the
    /// window.
    pub fn open(
        ctx: &Context,
        honk: &Path,
        wanted: &mut Wanted,
        connecting: &Connecting,
    ) -> Result<Self, Refused> {
        let (link, proof) = Link::start(ctx, honk, wanted, connecting)?;
        let place = wanted.place.clone().with_proof(proof);
        let schema = read_schema(&link).map_err(|error| error.to_string())?;
        connecting.steps.end(Step::Database);
        let state = State {
            schema: Arc::new(schema),
            generation: 1,
            frame: 0,
            records: Kept::default(),
            answers: Kept::default(),
            wanted: BTreeMap::new(),
            batches: 0,
        };
        Ok(Self(Arc::new(Shared { link, place, ctx: ctx.clone(), state: Mutex::new(state) })))
    }

    pub fn place(&self) -> &Place {
        &self.0.place
    }

    /// Why the connection ended, when it did.
    pub fn ended(&self) -> Option<String> {
        self.0.link.ended()
    }

    /// As if this collection has a field with a type of a later version.
    #[cfg(all(test, unix))]
    pub fn add_unknown_field(&self, collection: &str) {
        let mut state = self.state();
        Arc::make_mut(&mut state.schema).with_unknown.insert(collection.to_owned());
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The data for work on another thread.
    pub fn read(&self) -> View {
        View { cloud: self.clone(), schema: Arc::clone(&self.state().schema), waits: true }
    }

    /// The data for the next frame of the window.
    pub fn look(&self) -> View {
        let mut state = self.state();
        state.frame += 1;
        state.wanted.clear();
        View { cloud: self.clone(), schema: Arc::clone(&state.schema), waits: false }
    }

    /// Starts the requests for the records that the frame needed. The table scrolls faster than a server
    /// answers, so only the last frame counts.
    pub fn end_frame(&self) {
        let mut state = self.state();
        let generation = state.generation;
        while state.batches < MOST_BATCHES {
            let Some((name, ids)) = state.wanted.iter_mut().find(|(_, ids)| !ids.is_empty()) else {
                return;
            };
            let name = name.clone();
            let rest = ids.iter().nth(BATCH).copied();
            let rest = rest.map(|id| ids.split_off(&id)).unwrap_or_default();
            let ids: Vec<u64> = std::mem::replace(ids, rest).into_iter().collect();
            for id in &ids {
                state.records.start(&(name.clone(), *id), generation);
            }
            state.batches += 1;
            let cloud = self.clone();
            thread::spawn(move || {
                let schema = Arc::clone(&cloud.state().schema);
                cloud.read_batch(&schema, &name, &ids, generation);
                cloud.state().batches -= 1;
                cloud.0.ctx.request_repaint();
            });
        }
    }

    /// Reads records and keeps them. Records that are too large for one answer come in parts.
    fn read_batch(&self, schema: &Schema, name: &str, ids: &[u64], generation: u64) {
        let result = self.rows_of(schema, name, ids);
        let is_large = |error: &Error| match error {
            Error::Input(error) => error.code == ErrorCode::QueryTooLarge,
            _ => false,
        };
        if result.as_ref().is_err_and(is_large) && ids.len() > 1 {
            let (first, second) = ids.split_at(ids.len() / 2);
            self.read_batch(schema, name, first, generation);
            return self.read_batch(schema, name, second, generation);
        }
        let result = result.map_err(Fault::from);
        let mut state = self.state();
        match result {
            Ok((mut rows, size)) => {
                for id in ids {
                    let row = Ok(rows.remove(id).map(Arc::new));
                    state.records.put(&(name.to_owned(), *id), generation, row, size / ids.len());
                }
            }
            Err(fault) => {
                for id in ids {
                    state.records.put(&(name.to_owned(), *id), generation, Err(fault.clone()), 0);
                }
            }
        }
    }

    /// The records with these ids, and the size of the answer.
    fn rows_of(
        &self,
        schema: &Schema,
        name: &str,
        ids: &[u64],
    ) -> Read<(HashMap<u64, Row>, usize)> {
        let collection = schema.catalog.collection(name)?;
        let stored = collection.fields.iter().map(|field| field.name.clone());
        let computed = schema.catalog.computed_columns(collection).unwrap_or_default();
        let computed = computed.into_iter().map(|column| column.name);
        let names: Arc<[String]> = stored.chain(computed).collect();
        let list: Vec<String> = ids.iter().map(u64::to_string).collect();
        let query = format!(
            "{name} | where {ID} in ({}) | select {}",
            list.join(", "),
            [ID].into_iter().chain(names.iter().map(String::as_str)).collect::<Vec<_>>().join(", ")
        );
        let body = json!({ "query": query, "max_rows": ids.len() }).to_string();
        let answer = self.ask(&json!("query"), body.as_bytes(), None)?;
        let json = serde_json::from_slice(&answer).unwrap_or_default();
        let records = schema::records(&json, collection, &names, &schema.catalog)?;
        let stored = collection.fields.len();
        let row = |(id, values)| (id, Row { names: Arc::clone(&names), values, stored });
        Ok((records.into_iter().map(row).collect(), answer.len()))
    }

    fn ask(&self, call: &Json, body: &[u8], stop: Option<&AtomicBool>) -> Read<Vec<u8>> {
        let answer = self.0.link.ask(call, body, until(stop))?;
        if answer.status == 200 {
            Ok(answer.body)
        } else {
            Err(schema::error(answer.status, &answer.body))
        }
    }

    /// Sends one change of a record, and never sends it again. The record is its name and its id.
    pub fn write(&self, (name, id): (&str, Option<u64>), change: &Json) -> Written {
        let body = json!({ "changes": [change] }).to_string();
        let written = match self.0.link.ask(&json!("write"), body.as_bytes(), until(None)) {
            Err(lost) if lost.is_unknown => Written::Unknown(lost.text),
            Err(lost) => Written::Refused(lost.into()),
            Ok(answer) => schema::written(answer.status, &answer.body),
        };
        if let Some(id) = id {
            // The window must not show the earlier values as the ones of now.
            self.state().records.forget(&(name.to_owned(), id));
        }
        written
    }

    /// Reads all data again. The windows keep the earlier data until the new one is there.
    pub fn reload(&self) {
        let cloud = self.clone();
        self.state().generation += 1;
        thread::spawn(move || {
            // Without a connection, the window says so.
            if let Ok(schema) = read_schema(&cloud.0.link) {
                let mut state = cloud.state();
                let is_new = state.schema.catalog != schema.catalog;
                state.schema = Arc::new(schema);
                if is_new {
                    // The requests of the last moment have the earlier fields.
                    state.generation += 1;
                }
            }
            cloud.0.ctx.request_repaint();
        });
    }

    /// Writes the rows of a query to a new file at `path`. `progress` gets the rows that are done, and ends
    /// the export with `false`.
    pub fn export(
        &self,
        export: &honk_import::Export,
        values: &Values,
        path: &Path,
        mut progress: impl FnMut(usize) -> bool,
    ) -> Read<usize> {
        let call = json!({ "export": {
            "path": path,
            "kind": export.kind.extension(),
            "name": export.query.split('|').next().unwrap_or_default().trim(),
            "steps": export.steps.iter().map(ToString::to_string).collect::<Vec<_>>(),
            "zone": values.zone_in(&Snapshot::Cloud(self.read())).name(),
        } });
        let mut body = json!({ "query": export.query });
        values.add_to(&mut body);
        let body = body.to_string();
        let mut rows = 0;
        let answer = self.0.link.ask(&call, body.as_bytes(), |done| {
            rows = done.unwrap_or(rows);
            progress(rows)
        })?;
        if answer.status == 200 {
            Ok(answer.rows)
        } else {
            Err(schema::error(answer.status, &answer.body))
        }
    }
}

fn read_schema(link: &Link) -> Read<Schema> {
    let answer = link.ask(&json!("schema"), b"", until(None))?;
    if answer.status != 200 {
        return Err(schema::error(answer.status, &answer.body));
    }
    schema::schema(&serde_json::from_slice(&answer.body).unwrap_or_default())
}

/// What the windows and the work on other threads read.
pub struct View {
    cloud: Cloud,
    schema: Arc<Schema>,
    /// Gives an answer only when it is there. Without this, a request blocks its thread.
    waits: bool,
}

impl View {
    pub fn schema(&self) -> &Schema {
        &self.schema
    }

    /// Changes with each reload.
    pub fn generation(&self) -> u64 {
        self.cloud.state().generation
    }

    pub fn get(&self, collection: &str, id: u64) -> Read<Option<Arc<Row>>> {
        if self.waits {
            let mut rows = self.cloud.rows_of(&self.schema, collection, &[id])?.0;
            return Ok(rows.remove(&id).map(Arc::new));
        }
        let mut state = self.cloud.state();
        let (generation, frame) = (state.generation, state.frame);
        let key = (collection.to_owned(), id);
        let (value, is_old) = state.records.look(key, generation, frame);
        if is_old {
            state.wanted.entry(collection.to_owned()).or_default().insert(id);
        }
        value.unwrap_or(Err(Fault::Waiting)).map_err(Error::from)
    }

    /// The answer to a call without a text of the person. `body` tells it apart from others.
    fn answer(&self, call: &'static str, body: String) -> Read<Arc<Json>> {
        let read = move |cloud: &Cloud, body: &str| {
            let answer = cloud.ask(&json!(call), body.as_bytes(), None)?;
            let json = serde_json::from_slice(&answer).unwrap_or_default();
            Ok::<(Arc<Json>, usize), Error>((Arc::new(json), answer.len()))
        };
        if self.waits {
            return Ok(read(&self.cloud, &body)?.0);
        }
        let key = (call, body);
        let mut state = self.cloud.state();
        let (generation, frame) = (state.generation, state.frame);
        let (value, is_old) = state.answers.look(key.clone(), generation, frame);
        if is_old {
            state.answers.start(&key, generation);
            let cloud = self.cloud.clone();
            thread::spawn(move || {
                let (value, size) = match read(&cloud, &key.1) {
                    Ok((json, size)) => (Ok(json), size),
                    Err(error) => (Err(error.into()), 0),
                };
                cloud.state().answers.put(&key, generation, value, size);
                cloud.0.ctx.request_repaint();
            });
        }
        value.unwrap_or(Err(Fault::Waiting)).map_err(Error::from)
    }

    /// The server uses its own limits for the memory and the time.
    pub fn query(&self, query: &str, options: &QueryOptions) -> Read<QueryResult> {
        let body = json!({ "query": query, "max_rows": options.max_rows.min(MOST_ROWS) });
        self.ask_query(&body, options.cancel.as_deref())
    }

    /// The same with the values for the names in the query.
    pub fn query_with(&self, query: &str, max_rows: usize, values: &Values) -> Read<QueryResult> {
        let mut body = json!({ "query": query, "max_rows": max_rows.min(MOST_ROWS) });
        values.add_to(&mut body);
        self.ask_query(&body, None)
    }

    fn ask_query(&self, body: &Json, stop: Option<&AtomicBool>) -> Read<QueryResult> {
        let (known, catalog) = (HashMap::new(), &self.schema.catalog);
        if self.waits {
            let answer = self.cloud.ask(&json!("query"), body.to_string().as_bytes(), stop)?;
            let json = serde_json::from_slice(&answer).unwrap_or_default();
            return schema::rows(&json, &known, catalog);
        }
        schema::rows(&*self.answer("query", body.to_string())?, &known, catalog)
    }

    pub fn count(&self, collection: &Collection) -> Read<u64> {
        if let Some(count) = self.schema.counts.get(&collection.name) {
            return Ok(*count);
        }
        let query = format!("{} | agg n = count()", collection.name);
        let result = self.query(&query, &QueryOptions::default())?;
        match result.rows.first().and_then(|row| row.first()) {
            Some(Value::Int(count)) => Ok(count.unsigned_abs()),
            _ => Ok(0),
        }
    }

    /// The content of a file in a record. It must be the one that the record names.
    pub fn content(&self, collection: &str, id: u64, field: &str, file: &File) -> Read<Vec<u8>> {
        let call = json!({ "file": {
            "collection": collection, "id": id.to_string(), "field": field,
        } });
        let content = self.cloud.ask(&call, b"", None)?;
        let got = File::new(file.name(), Some(file.media_type()), content.clone())?;
        if got.sha256() != file.sha256() {
            return Err(InputError::new("the record has another file now").into());
        }
        Ok(content)
    }

    pub fn changes(&self, limit: usize) -> Read<Vec<ChangeInfo>> {
        schema::changes(&*self.answer("history", json!({ "limit": limit }).to_string())?)
    }

    pub fn changed_records(&self, change: u64, limit: usize) -> Read<Vec<RecordChange>> {
        let body = json!({ "change": change, "limit": limit }).to_string();
        schema::changed_records(&*self.answer("history", body)?, &self.schema.catalog)
    }

    pub fn record_history(&self, name: &str, id: u64, limit: usize) -> Read<Vec<RecordChange>> {
        let body = json!({ "collection": name, "id": id.to_string(), "limit": limit });
        let answer = self.answer("history", body.to_string())?;
        schema::record_history(&answer, &self.schema.catalog, name, id)
    }
}
