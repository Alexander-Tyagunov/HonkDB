//! Import and export: the steps between the page, the file process and the database server.
//!
//! An import keeps nothing between two requests. The page sends the file again with each step, so no
//! copy of it waits on the disk for a person who went away.
//!
//! The file process reads what anybody could have made, so this module does not trust its answer. The
//! process can only name the collections of the recipe, and only four kinds of changes.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Seek, SeekFrom};
use std::process::Stdio;
use std::time::Duration;

use hyper::StatusCode;
use lobster_core::ID;
use lobster_import::{Existing, FileKind, Recipe};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value as Json, json};
use tokio::io::AsyncWriteExt;
use tokio::sync::OwnedSemaphorePermit;
use tokio::time::timeout;

use super::api::{App, From, broken, defect, no_answer, no_server, not_valid, object};
use super::chunks::Chunks;
use super::content::Download;
use super::errors;
use super::files::{self, Keys, ReadJob, Records, Schema, Work, WriteJob};
use super::identity::Stream;
use super::route::{Reply, Step};
use super::sizes::Sizes;
use super::upload::{unnamed_file, with_hint};
use super::upstream::{Answer, Call, Opened};
use super::wanted::Gone;
use crate::names;

/// A preview has its own limits, and they are smaller.
const MOST_LOOK: usize = 16 << 20;
/// The values for links and updates.
const MOST_KEYS: usize = 16 << 20;
/// The rows of an export before they are a file.
const MOST_ROWS: usize = 512 << 20;
/// The longest time without a part of an export, and without the file process taking it.
const PART_TIME: Duration = Duration::from_secs(45);
const REASON: &str = "import of a file in the web app";

/// The log gets only this text: the reason of an error can have a part of a record.
const NOT_READABLE: &str = "the file process wrote changes that the web server does not accept";

/// The first line of an upload.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Job {
    act: Act,
    /// The name of the file without its extension.
    name: String,
    extension: String,
    recipe: Option<String>,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Act {
    /// Shows the tabs, and suggests a recipe when there is none.
    Look,
    /// Lets the server check all records. It saves nothing.
    Check,
    Save,
}

/// The changes of an import that passed all checks here.
#[derive(Debug, Default)]
pub struct Ready {
    pub schema: Vec<Json>,
    /// One change in each line.
    pub lines: Vec<u8>,
    /// The values in the lines.
    pub values: usize,
    pub summary: Json,
    /// The field of a file that the import would replace or remove.
    pub file: Option<String>,
}

/// What the file process gave.
enum Done {
    /// The answer for the page.
    Answer(Reply),
    /// The changes for a save. They hold their place in the memory.
    Changes(Ready, Sizes, OwnedSemaphorePermit),
}

/// The fields with files, by the name of the collection.
type FileFields = HashMap<String, Vec<String>>;

impl App {
    /// A look and a check stop when nobody wants the result any more, and so does a save before its first
    /// write. After that, the save goes on to its end: nobody could say what a half of it saved.
    pub async fn import(&self, from: &From, job: Job, file: File, gone: Gone) -> Step<Reply> {
        let is_save = job.act == Act::Save;
        let work = async {
            match self.read(from, job, file).await? {
                Done::Changes(ready, sizes, _held) if !is_save => {
                    self.save(from, ready, &sizes, true).await.map(Done::Answer)
                }
                done => Ok(done),
            }
        };
        match self.while_wanted(&from.signed, gone, work).await? {
            Done::Answer(reply) => Ok(reply),
            Done::Changes(ready, sizes, _held) => self.save(from, ready, &sizes, false).await,
        }
    }

    /// Lets the file process read an upload.
    async fn read(&self, from: &From, job: Job, file: File) -> Step<Done> {
        let Job { act, name, extension, recipe } = job;
        let schema: Schema = self.ask(Call::Schema, from, b"").await?;
        let read = |recipe: &str| {
            Recipe::read(recipe).map_err(|error| {
                let error = files::explain(&error);
                let part = |name: &str| error[name].as_str().unwrap_or_default().to_owned();
                with_hint(&part("message"), &part("hint"))
            })
        };
        let known = recipe.as_deref().map(read).transpose()?;
        let mut tabs = known.iter().flat_map(|recipe| &recipe.tabs);
        if let Some(field) = tabs.find_map(|tab| tab.new_fields.first()) {
            // The page has no question for this, and without one the line would do nothing.
            let field: String = field.chars().take(100).collect();
            let message = format!(
                "The recipe has the line 'new fields' with '{field}'. The web app cannot add fields."
            );
            let hint = "Use the command lobster import for this recipe, or remove the line.";
            return Err(with_hint(&message, hint));
        }
        let (existing, sizes) = match (&known, act) {
            (_, Act::Look) => (None, None),
            (None, _) => return Err(not_valid()),
            (Some(recipe), _) => {
                let records = self.records(from, &schema, recipe).await?;
                let info: Json = self.ask(Call::Info, from, b"").await?;
                (Some(records), Some(Sizes::of(&info)))
            }
        };
        let most = sizes.as_ref().map_or(MOST_LOOK, |sizes| sizes.load);
        let into: HashSet<String> =
            known.iter().flat_map(|recipe| &recipe.tabs).map(|tab| tab.into.clone()).collect();
        let is_known = schema.collections.iter().map(|part| part.name.clone()).collect();
        let files = schema.collections.iter();
        let files: FileFields = files
            .map(|part| (part.name.clone(), part.files().map(str::to_owned).collect()))
            .collect();
        let job = ReadJob { name, extension, schema, recipe, existing };
        let file = blocking(move || {
            let mut file = file;
            files::add_job(&mut file, &job)?;
            Ok(file)
        });
        let file = file.await?;
        // The output can be in the memory two times: as the lines, and as the request.
        let held = self.memory.answer(most).await.ok_or_else(Reply::busy)?;
        let output = self.files.read(file, most).await?;
        let Some(sizes) = sizes else {
            let is_json = serde_json::from_slice::<serde::de::IgnoredAny>(&output).is_ok();
            return if is_json {
                Ok(Done::Answer(Reply::new(StatusCode::OK, "application/json", output)))
            } else {
                Err(broken("the file process wrote no JSON"))
            };
        };
        let ready = blocking(move || Ok(Ready::read(output, &into, &is_known, &files)));
        let ready = ready.await?.map_err(broken)?;
        // An empty cell would remove the file, and nobody compares it with the one that is there. A check
        // and a save both get their changes from here, so neither can pass this rule.
        if let Some(field) = &ready.file {
            let message = format!("An import cannot change the files in '{field}' of old records.");
            return Err(with_hint(
                &message,
                "Leave this column out, and change the files one by one.",
            ));
        }
        Ok(Done::Changes(ready, sizes, held))
    }

    /// Sends the changes. With `is_dry`, the server only checks them.
    async fn save(&self, from: &From, ready: Ready, sizes: &Sizes, is_dry: bool) -> Step<Reply> {
        let Ready { schema, lines, values, summary, .. } = ready;
        let mut answer = json!({ "summary": summary, "saved": !is_dry, "is_complete": true });
        let schema_text = schema.iter().map(Json::to_string).collect::<Vec<_>>().join(",");
        // Each change of the schema has fewer values than bytes.
        let (bytes, values) = (lines.len() + schema_text.len(), values + schema_text.len() / 4);
        let changes = lines.iter().filter(|byte| **byte == b'\n').count();
        let has_index = schema.iter().any(|change| change["op"] == "create_index");
        if sizes.is_one_write(bytes, values, changes) {
            // All of it is one transaction.
            let records = String::from_utf8(lines).map_err(|_| broken(NOT_READABLE))?;
            let records = records.trim_end().replace('\n', ",");
            let comma = if schema_text.is_empty() || records.is_empty() { "" } else { "," };
            let body = write_body(is_dry, &format!("{schema_text}{comma}{records}"));
            let result = self.ask::<Json>(Call::Write { is_dry }, from, body.as_bytes()).await;
            let result = result.map_err(|reply| too_much_work(reply, has_index && changes == 0))?;
            answer["change"] = result["change"].clone();
            return Ok(Reply::json(&answer));
        }
        if !schema.is_empty() {
            let body = write_body(is_dry, &schema_text);
            // This request has no records. A new collection is little work, so the index is the reason.
            let result = self.ask::<Json>(Call::Write { is_dry }, from, body.as_bytes()).await;
            result.map_err(|reply| too_much_work(reply, has_index))?;
            if is_dry {
                // The server cannot check records for a collection that it does not have yet.
                answer["is_complete"] = false.into();
                return Ok(Reply::json(&answer));
            }
        }
        let mut body = json!({ "dry_run": is_dry, "reason": REASON }).to_string().into_bytes();
        body.push(b'\n');
        body.extend_from_slice(&lines);
        drop(lines);
        let result = self.ask::<Json>(Call::Load { is_dry }, from, &body).await;
        let result = result.map_err(|reply| {
            let reply = too_much_work(reply, false);
            if schema.is_empty() { reply } else { half(&reply) }
        })?;
        answer["change"] = result["change"].clone();
        Ok(Reply::json(&answer))
    }

    /// Refuses a person who can only read. This comes before a file, so it takes no place from the others.
    /// The database server checks each change again.
    pub async fn can_write(&self, from: &From) -> Step<()> {
        let schema: Schema = self.ask(Call::Schema, from, b"").await?;
        if schema.can_write() {
            return Ok(());
        }
        Err(Reply::error(StatusCode::FORBIDDEN, "Your account can only read. Nothing was saved."))
    }

    /// Sends a request and reads its answer. An answer that is not good ends the request.
    pub async fn ask<T: DeserializeOwned>(&self, call: Call, from: &From, body: &[u8]) -> Step<T> {
        let From { headers, signed } = from;
        let may_go = || self.is_still_signed(headers, signed);
        let answer =
            self.upstream.send(call, &signed.token, body, self.memory.room(0), &may_go).await;
        let answer =
            answer.map_err(|error| no_answer(call, &error))?.ok_or_else(Reply::signed_out)?;
        let answer = self.good(from, answer)?;
        serde_json::from_slice(&answer.body)
            .map_err(|_| broken("the database server answered in another form"))
    }

    pub fn good(&self, from: &From, answer: Answer) -> Step<Answer> {
        if answer.status == StatusCode::OK {
            return Ok(answer);
        }
        if answer.status == StatusCode::UNAUTHORIZED {
            self.sessions.end(&from.signed.id);
        }
        Err(errors::of_server(&answer))
    }

    /// Reads the values that the links and updates of a recipe need, with the rights of the person.
    async fn records(&self, from: &From, schema: &Schema, recipe: &Recipe) -> Step<Records> {
        let existing = Existing::new(recipe);
        // Only names from the schema go into a query, so a recipe cannot add to it.
        let known = |name: &str| schema.collections.iter().find(|part| part.name == name);
        let mut records = Records::default();
        // The server refuses the ids of a person with a role.
        let ids = if schema.has_role() { HashSet::new() } else { existing.ids() };
        for part in ids.into_iter().filter_map(known) {
            let query = format!("{} | sort -id | take 1 | select id", part.name);
            let body = json!({ "query": query }).to_string();
            let answer: Json = self.ask(Call::Query, from, body.as_bytes()).await?;
            let id = match &answer["rows"][0][0] {
                Json::Null => Some(0),
                id => id.as_str().and_then(|id| id.parse().ok()),
            };
            let id = id.ok_or_else(|| broken("the database server sent no id"))?;
            records.last_ids.insert(part.name.clone(), id);
        }
        let mut left = MOST_KEYS;
        for (collection, field) in existing.keys() {
            let Some(part) = known(collection) else { continue };
            let is_id = field == ID;
            if !is_id && !part.fields.iter().any(|known| known.name == field) {
                continue;
            }
            let columns = if is_id { ID.to_owned() } else { format!("{ID}, {field}") };
            let query = json!({ "query": format!("{} | select {columns}", part.name) });
            let rows = self.keys(from, &query, &mut left).await?;
            records.keys.push(Keys { collection: collection.into(), field: field.into(), rows });
        }
        Ok(records)
    }

    /// Reads the id and the key of all records.
    async fn keys(&self, from: &From, query: &Json, left: &mut usize) -> Step<Vec<(String, Json)>> {
        let mut lines = self.open(from, query).await?;
        let (mut text, mut rows, mut is_first) = (Vec::new(), Vec::new(), true);
        while let Some(part) = next(&mut lines).await? {
            *left = left.checked_sub(part.len()).ok_or_else(|| {
                with_hint(
                    "The collection of a link or an update has too many records for this app.",
                    "Use the lobster import command.",
                )
            })?;
            text.extend_from_slice(&part);
            let Some(end) = text.iter().rposition(|byte| *byte == b'\n') else { continue };
            let rest = text.split_off(end + 1);
            for line in text.split(|byte| *byte == b'\n').filter(|line| !line.is_empty()) {
                // The first line has the names and types.
                if std::mem::take(&mut is_first) {
                    continue;
                }
                match serde_json::from_slice(line) {
                    Ok(Json::Array(mut row)) if matches!(row.len(), 1 | 2) => {
                        let key = row.pop().unwrap_or_default();
                        let id = row.pop().unwrap_or_else(|| key.clone());
                        let id = id.as_str().ok_or_else(|| broken("an id is not a text"))?;
                        rows.push((id.to_owned(), key));
                    }
                    Ok(Json::Object(end)) if end.get("end") == Some(&Json::Bool(true)) => {
                        return Ok(rows);
                    }
                    _ => return Err(broken("the database server stopped a result")),
                }
            }
            text = rest;
        }
        Err(broken("the database server sent no complete result"))
    }

    async fn open(&self, from: &From, query: &Json) -> Step<Chunks<Stream>> {
        let From { headers, signed } = from;
        let may_go = || self.is_still_signed(headers, signed);
        let body = query.to_string();
        let opened =
            self.upstream.open(&signed.token, body.as_bytes(), &self.memory, &may_go).await;
        let opened = opened.map_err(|error| no_answer(Call::Export, &error))?;
        match opened.ok_or_else(Reply::signed_out)? {
            Opened::Lines(lines) => Ok(lines),
            Opened::Refused(answer) => {
                self.good(from, answer)?;
                Err(broken("the database server answered an export in another form"))
            }
        }
    }

    /// Writes all rows of a query as a file for the browser, as long as somebody wants it.
    pub async fn export(&self, from: &From, body: &[u8], gone: Gone) -> Step<Reply> {
        self.while_wanted(&from.signed, gone, self.write_file(from, body)).await
    }

    async fn write_file(&self, from: &From, body: &[u8]) -> Step<Reply> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            query: String,
            #[serde(default)]
            params: Json,
            /// Without it, the query and the file use the zone of the database.
            zone: Option<String>,
            /// The extension of the file.
            kind: String,
            /// The name of the sheet in Excel.
            name: String,
            #[serde(default)]
            steps: Vec<String>,
        }
        let args: Args = serde_json::from_value(object(body)?).map_err(|_| not_valid())?;
        let Args { query, params, zone, kind, name, steps } = args;
        kind.parse::<FileKind>().map_err(|_| not_valid())?;
        if from.signed.needs_password {
            let message = "Type your password again to export data.";
            let body = json!({ "error": { "code": "password_needed", "message": message } });
            let reply = Reply::error(StatusCode::FORBIDDEN, message);
            return Err(Reply { body: body.to_string().into(), ..reply });
        }
        let turn = self.files.enter(&from.signed.name).await?;
        let schema: Schema = self.ask(Call::Schema, from, b"").await?;
        let mut request = json!({ "query": query });
        if !params.is_null() {
            request["params"] = params;
        }
        if let Some(zone) = &zone {
            request["zone"] = zone.as_str().into();
        }
        let lines = self.open(from, &request).await?;
        let (file, output) = blocking(|| {
            let file = unnamed_file()?;
            let output = file.try_clone()?;
            Ok((file, output))
        })
        .await?;
        let job = WriteJob { kind, name, steps, zone: zone.unwrap_or(schema.zone) };
        let job = serde_json::to_string(&job).map_err(|error| defect(&error.into()))?;
        let mut running = self.files.start(Work::Write, Stdio::piped(), output.into()).await?;
        let input = running.input.take();
        let mut input = input.ok_or_else(|| broken("the file process has no input"))?;
        send(&mut input, format!("{job}\n").as_bytes(), lines).await?;
        // The process sees the end of its input only when nobody has it any more.
        drop(input);
        running.end().await?;
        if !self.is_still_signed(&from.headers, &from.signed) {
            return Err(Reply::signed_out());
        }
        let (file, size) = blocking(move || {
            let mut file = file;
            let size = file.seek(SeekFrom::End(0))?;
            file.rewind()?;
            Ok((file, size))
        })
        .await?;
        let reply = Reply::new(StatusCode::OK, "application/octet-stream", "");
        let end = from.signed.end.clone();
        Ok(Reply { file: Some(Box::new(Download { file, size, turn, end })), ..reply })
    }
}

/// Gives the rows to the file process. When the process stops early, it explains the reason itself.
async fn send(
    input: &mut (impl AsyncWriteExt + Unpin),
    job: &[u8],
    mut lines: Chunks<Stream>,
) -> Step<()> {
    let slow = |_| broken("the file process takes no data");
    if timeout(PART_TIME, input.write_all(job)).await.map_err(slow)?.is_err() {
        return Ok(());
    }
    let mut size = 0;
    while let Some(part) = next(&mut lines).await? {
        size += part.len();
        if size > MOST_ROWS {
            let message = format!("The export has more than {} MiB of data.", MOST_ROWS >> 20);
            return Err(with_hint(&message, "Export fewer records with a query."));
        }
        if timeout(PART_TIME, input.write_all(&part)).await.map_err(slow)?.is_err() {
            return Ok(());
        }
    }
    Ok(())
}

async fn next(lines: &mut Chunks<Stream>) -> Step<Option<hyper::body::Bytes>> {
    let part = timeout(PART_TIME, lines.next()).await;
    let part = part.map_err(|_| broken("the database server stopped in an export"))?;
    part.map_err(|error| no_server(&error))
}

/// Runs work with files in a thread that can wait.
pub async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> std::io::Result<T> + Send + 'static,
) -> Step<T> {
    let done = tokio::task::spawn_blocking(work).await;
    let done = done.map_err(|_| broken("work with a file stopped"))?;
    done.map_err(|error| broken(&format!("cannot use a temporary file: {error}")))
}

fn write_body(is_dry: bool, changes: &str) -> String {
    format!(r#"{{"dry_run":{is_dry},"reason":"{REASON}","changes":[{changes}]}}"#)
}

/// The hint of the server for too much work is about requests, and a person has a file. A smaller file
/// does not help when only the index is too much work.
fn too_much_work(reply: Reply, is_index: bool) -> Reply {
    match serde_json::from_slice::<Json>(&reply.body) {
        Ok(mut body) if body["error"]["code"] == "write_too_large" => {
            let hint = if is_index {
                "This index is too much work for the running server. Ask the person who runs the \
                 server to stop it and create the index with the `lobster` command."
            } else {
                "Divide the file into smaller ones."
            };
            body["error"]["hint"] = hint.into();
            Reply { body: body.to_string().into(), ..reply }
        }
        _ => reply,
    }
}

/// Adds that the new collections are saved. Only some answers tell that the records are not.
///
/// The status is never 401. The page takes 401 for a request that did nothing, gets a new proof and
/// sends the same file again. The code tells the page that it must not offer the same save again.
fn half(reply: &Reply) -> Reply {
    let over = Reply::error(StatusCode::CONFLICT, "Your session ended during the import.");
    let reply = if reply.status == StatusCode::UNAUTHORIZED { &over } else { reply };
    let mut body: Json = serde_json::from_slice(&reply.body).unwrap_or_default();
    body["error"]["code"] = "half_saved".into();
    let reason = body["error"]["message"].as_str().unwrap_or_default();
    // The server tells only about its last transaction, and the collections were in an earlier one.
    let reason = reason.strip_suffix("; nothing was saved").unwrap_or(reason);
    let end = if reason.ends_with('.') { "" } else { "." };
    let is_refused =
        reply.status.is_client_error() || reply.status == StatusCode::SERVICE_UNAVAILABLE;
    let records = if is_refused {
        "The new collections are saved, but without the records."
    } else {
        "The new collections are saved, and the records can be saved too. Look at them before you try \
         again."
    };
    let message = format!("{reason}{end} {records}");
    body["error"]["message"] = message.into();
    Reply { wait: reply.wait, ..Reply::new(reply.status, reply.kind, body.to_string()) }
}

impl Ready {
    /// Reads what the file process wrote, and refuses all that the recipe does not permit.
    pub fn read(
        output: Vec<u8>,
        into: &HashSet<String>,
        known: &HashSet<String>,
        files: &FileFields,
    ) -> Result<Self, &'static str> {
        Self::parse(output, into, known, files).map_err(|_| NOT_READABLE)
    }

    fn parse(
        mut output: Vec<u8>,
        into: &HashSet<String>,
        known: &HashSet<String>,
        files: &FileFields,
    ) -> anyhow::Result<Self> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Line<'l> {
            op: &'l str,
            collection: String,
            #[serde(default)]
            id: Option<String>,
            #[serde(rename = "record")]
            _record: serde::de::IgnoredAny,
        }
        #[derive(Deserialize)]
        struct Names {
            record: HashMap<String, serde::de::IgnoredAny>,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct End {
            end: bool,
            schema: Vec<Json>,
            inserted: u64,
            updated: u64,
            tabs: Json,
        }
        anyhow::ensure!(output.pop() == Some(b'\n'), "the file process wrote no complete answer");
        let start = output.iter().rposition(|byte| *byte == b'\n').map_or(0, |at| at + 1);
        let last = output.split_off(start);
        names::check(&last)?;
        let End { end, schema, inserted, updated, tabs } = serde_json::from_slice(&last)?;
        anyhow::ensure!(end, "the file process wrote no end");
        for change in &schema {
            let name = change["collection"].as_str().unwrap_or_default();
            let is_good = into.contains(name)
                && change.get("reuse_names").is_none()
                && match change["op"].as_str() {
                    Some("create_collection") => !known.contains(name),
                    Some("create_index") => known.contains(name),
                    _ => false,
                };
            anyhow::ensure!(is_good, "the file process wrote a change that is not permitted");
        }
        let (mut values, mut counts, mut file) = (0, [0_u64; 2], None);
        for line in output.split(|byte| *byte == b'\n').filter(|line| !line.is_empty()) {
            values += names::check(line)?;
            let Line { op, collection, id, .. } = serde_json::from_slice(line)?;
            let kind = match op {
                "insert" if id.is_none() => 0,
                "update" if id.is_some() => 1,
                _ => anyhow::bail!("the file process wrote a change that is not permitted"),
            };
            counts[kind] += 1;
            anyhow::ensure!(into.contains(&collection), "a change is for another collection");
            if let Some(fields) = files.get(&collection).filter(|all| kind == 1 && !all.is_empty())
            {
                let Names { record } = serde_json::from_slice(line)?;
                file =
                    file.or_else(|| fields.iter().find(|name| record.contains_key(*name)).cloned());
            }
        }
        // An update that only sets a link to a later row comes in addition.
        anyhow::ensure!(
            counts[0] == inserted && counts[1] >= updated,
            "the numbers of the file process are not correct"
        );
        let new: Vec<&str> = schema
            .iter()
            .filter(|change| change["op"] == "create_collection")
            .filter_map(|change| change["collection"].as_str())
            .collect();
        let summary = json!({ "inserted": inserted, "updated": updated, "tabs": tabs, "new": new });
        Ok(Self { schema, lines: output, values, summary, file })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    fn read(text: &str) -> Result<Ready, &'static str> {
        let set = |name: &str| HashSet::from([name.to_owned()]);
        let files = HashMap::from([("bills".to_owned(), vec!["scan".to_owned()])]);
        Ready::read(text.as_bytes().to_vec(), &set("bills"), &set("bills"), &files)
    }

    const END: &str = r#"{"end":true,"schema":[],"inserted":1,"updated":0,"tabs":[]}"#;

    /// WEB-21
    #[test]
    fn the_file_process_can_only_change_the_collections_of_the_recipe() {
        let good = r#"{"op":"insert","collection":"bills","record":{"total":"1"}}"#;
        assert_eq!(read(&format!("{good}\n{END}\n")).unwrap().summary["inserted"], 1);
        for wrong in [
            r#"{"op":"insert","collection":"people","record":{}}"#,
            r#"{"op":"delete","collection":"bills","id":"1","record":{}}"#,
            r#"{"op":"set_history","collection":"bills","record":{}}"#,
            r#"{"op":"insert","op":"delete","collection":"bills","record":{}}"#,
            r#"{"op":"insert","collection":"bills","record":{},"more":1}"#,
            r#"{"op":"insert","collection":"bills","record":{}},{"op":"undo"}"#,
            "",
        ] {
            assert!(read(&format!("{wrong}\n{END}\n")).is_err(), "{wrong}");
        }
        for schema in [
            r#"{"op":"create_collection","collection":"bills","fields":[]}"#,
            r#"{"op":"create_index","collection":"people","field":"name"}"#,
            r#"{"op":"set_rules","collection":"bills","rules":""}"#,
        ] {
            let end = END.replace("[],\"inserted\"", &format!("[{schema}],\"inserted\""));
            assert!(read(&format!("{good}\n{end}\n")).is_err(), "{schema}");
        }
    }

    /// WEB-25: a line can have a value in each place, and the text for the log has none of them.
    #[test]
    fn a_line_that_is_not_correct_has_one_text_for_the_log() {
        for line in [
            r#"{"op":"insert","collection":"bills","record":{},"Lia":1}"#,
            r#"{"op":"insert","collection":"bills","id":["Lia"],"record":{}}"#,
            r#"{"op":"insert","collection":"bills","id":{"Lia":1,"Lia":2},"record":{}}"#,
            r#""Lia""#,
        ] {
            assert_eq!(read(&format!("{line}\n{END}\n")).err(), Some(NOT_READABLE), "{line}");
        }
        let end = END.replace("\"inserted\":1", "\"inserted\":\"Lia\"");
        assert_eq!(read(&format!("{end}\n")).err(), Some(NOT_READABLE));
    }

    /// WEB-21
    #[test]
    fn the_file_process_cannot_use_an_old_name_again() {
        let read = |more: &str| {
            let start = r#""op":"create_collection","collection":"bills","fields":[]"#;
            let change = format!("{{{start}{more}}}");
            let end = END.replace("[],\"inserted\":1", &format!("[{change}],\"inserted\":0"));
            let into = HashSet::from(["bills".to_owned()]);
            let text = format!("{end}\n").into_bytes();
            Ready::read(text, &into, &HashSet::new(), &HashMap::new())
        };
        assert_eq!(read("").unwrap().summary["new"], json!(["bills"]));
        for names in [r#"["bills"]"#, "[]", "null"] {
            assert!(read(&format!(r#","reuse_names":{names}"#)).is_err(), "{names}");
        }
    }

    /// WEB-24
    #[test]
    fn an_import_finds_the_files_that_it_would_change() {
        let end = END.replace("\"inserted\":1,\"updated\":0", "\"inserted\":0,\"updated\":1");
        for (record, file) in [
            (r#"{"total":"1"}"#, None),
            (r#"{"total":"1","scan":null}"#, Some("scan")),
            (r#"{"sc\u0061n":{"name":"a.txt","text":"a"}}"#, Some("scan")),
        ] {
            let update =
                format!(r#"{{"op":"update","collection":"bills","id":"1","record":{record}}}"#);
            let ready = read(&format!("{update}\n{end}\n")).unwrap();
            assert_eq!(ready.file.as_deref(), file, "{record}");
        }
        // A new record has no file that somebody could lose.
        let insert = r#"{"op":"insert","collection":"bills","record":{"scan":null}}"#;
        assert_eq!(read(&format!("{insert}\n{END}\n")).unwrap().file, None);
    }

    /// After no answer or a defect, nobody knows if the server saved the records.
    #[test]
    fn a_half_import_tells_only_what_is_known() {
        for (status, message, expected) in [
            (
                409,
                "change 2: a record 3; nothing was saved",
                "change 2: a record 3. The new collections are saved, but without",
            ),
            (503, "Too many.", "Too many. The new collections are saved, but without"),
            (
                500,
                "The log has the reason.",
                "reason. The new collections are saved, and the records can be saved",
            ),
            (
                502,
                "No server.",
                "No server. The new collections are saved, and the records can be saved",
            ),
            (
                401,
                "Sign in to continue.",
                "Your session ended during the import. The new collections are saved, but without",
            ),
        ] {
            let status = StatusCode::from_u16(status).unwrap();
            let reply = half(&Reply::error(status, message));
            let body: Json = serde_json::from_slice(&reply.body).unwrap();
            let text = body["error"]["message"].as_str().unwrap();
            assert!(text.contains(expected), "{status}: {text}");
            assert_eq!(body["error"]["code"], "half_saved");
            assert_ne!(reply.status, StatusCode::UNAUTHORIZED, "the page would send it again");
        }
    }

    #[test]
    fn too_much_work_for_an_index_has_a_hint_of_its_own() {
        let reply = |code: &str| {
            let body = json!({ "error": { "code": code, "message": "Too much.", "hint": "Old." } });
            Reply::new(StatusCode::UNPROCESSABLE_ENTITY, "application/json", body.to_string())
        };
        for (code, is_index, expected) in [
            ("write_too_large", false, "Divide the file into smaller ones."),
            (
                "write_too_large",
                true,
                "This index is too much work for the running server. Ask the person who runs the \
                 server to stop it and create the index with the `lobster` command.",
            ),
            ("invalid_value", true, "Old."),
        ] {
            let answer = too_much_work(reply(code), is_index);
            assert_eq!(answer.status, StatusCode::UNPROCESSABLE_ENTITY);
            let body: Json = serde_json::from_slice(&answer.body).unwrap();
            assert_eq!(body["error"]["hint"], expected, "{code} {is_index}");
            assert_eq!(body["error"]["message"], "Too much.");
        }
    }

    /// WEB-21
    #[test]
    fn an_answer_that_ends_early_saves_nothing() {
        let good = r#"{"op":"insert","collection":"bills","record":{}}"#;
        for cut in ["", good, &format!("{good}\n"), &format!("{good}\n{END}")] {
            assert!(read(cut).is_err(), "{cut}");
        }
    }
}
