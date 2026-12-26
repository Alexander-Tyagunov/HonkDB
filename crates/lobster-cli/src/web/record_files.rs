//! The file in a field of a record: a picture for the page, a download, and a change of it.
//!
//! The database server checks the rights of the person at each request. This module trusts neither
//! the name nor the stored type of a file: anybody who can write a record can choose them.

use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Seek};
use std::time::Duration;

use hyper::StatusCode;
use lobster_core::{ErrorCode, MAX_FILE};
use serde::Deserialize;
use serde_json::{Value as Json, json};
use tokio::time::timeout;

use super::api::{App, From, broken, no_answer, no_server, not_valid, object};
use super::files::Schema;
use super::route::{Reply, Step};
use super::sessions::Signed;
use super::sizes;
use super::transfer::blocking;
use super::upload::with_hint;
use super::upstream::{Answer, Call, NewFile, Replaces};
use crate::files::Place;
use crate::image::{Image, Refusal};

/// The longest side of a picture. Graphics hardware usually has the same limit, and one line of a
/// picture with 1 x 50,000,000 pixels helps nobody.
const MOST_SIDE: u32 = 16_384;
/// A photo with 48 megapixels fits. The browser needs 4 bytes for each pixel, so 200 MB.
const MOST_PIXELS: u64 = 50_000_000;
/// The database server cannot give only a part of a file. So the web server looks at the size in the
/// record first, and does not read a larger file for a preview.
const MOST_PREVIEW: u64 = 16 << 20;
/// The time for one file from the database server. A slow one must not keep the place of others.
const READ_TIME: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 30 });
/// The database server has the exact rule for a name. A longer one could break the head of the request,
/// and then nobody knows if the server saved the file.
const MOST_NAME: usize = 1 << 10;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wanted {
    #[serde(rename = "as")]
    form: Form,
    place: Place,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Form {
    Picture,
    Download,
}

/// The first line of a change. The content of a new file comes after it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    place: Place,
    /// The name of the new file. Without one, the change removes the file.
    name: Option<String>,
    /// The value of the field that the page has: `null`, or the name, type, size and SHA-256.
    seen: Json,
}

impl App {
    /// Reads the file of a record.
    pub async fn file(&self, from: &From, body: &[u8]) -> Step<Reply> {
        let wanted = serde_json::from_value(object(body)?).map_err(|_| not_valid())?;
        let Wanted { form, place } = wanted;
        let reads = match form {
            Form::Picture => {
                let now = self.current(from, &place).await.map_err(no_file)?;
                let size = now["size"].as_u64().ok_or_else(nothing_here)?;
                if size > MOST_PREVIEW {
                    return Err(no_preview("Files with more than 16 MiB do not show here."));
                }
                &self.files.previews
            }
            Form::Download => &self.files.downloads,
        };
        let mut turn = reads.turns.enter(&from.signed.name).await?;
        let From { headers, signed } = from;
        let may_go = || self.is_still_signed(headers, signed);
        let answer = self.upstream.file(&place, &signed.token, &reads.memory, &may_go);
        let answer = timeout(READ_TIME, answer).await.map_err(|_| Reply::busy())?;
        // A slow browser keeps its part of the memory, but nobody waits for its place.
        turn.free_place();
        let answer = answer.map_err(|error| no_answer(Call::GetFile, &error))?;
        let answer = answer.ok_or_else(Reply::signed_out)?;
        // The session can end while the file comes.
        if !may_go() {
            return Err(Reply::signed_out());
        }
        let answer = self.good(from, answer).map_err(no_file)?;
        let kind = match form {
            Form::Download => "application/octet-stream",
            Form::Picture => picture(&answer.body)?,
        };
        let Answer { body, held, .. } = answer;
        Ok(Reply {
            held: Some(Box::new((held, Some(turn)))),
            end: Some(Box::new(signed.end.clone())),
            is_attachment: true,
            ..Reply::new(StatusCode::OK, kind, body)
        })
    }

    /// The most bytes of a new file: what the database server takes now, and never more than this one.
    pub async fn file_bytes(&self, from: &From) -> Step<usize> {
        let info: Json = self.ask(Call::Info, from, b"").await?;
        Ok(sizes::file_bytes(&info))
    }

    /// Saves, replaces or removes the file of a record, when it is still the one that the person saw.
    pub async fn change_file(&self, from: &From, change: Change, mut file: File) -> Step<Reply> {
        let Change { place, name, seen } = change;
        let size = file.metadata().ok().and_then(|data| usize::try_from(data.len()).ok());
        let size = size.filter(|size| *size <= MAX_FILE);
        let size = size.ok_or_else(|| broken("an upload has no size within its limit"))?;
        // A request that lost its name must not remove a file.
        if name.is_none() && size > 0 {
            return Err(not_valid());
        }
        if name.as_ref().is_some_and(|name| name.len() > MOST_NAME) {
            return Err(with_hint("The name of the file is too long.", "Rename the file."));
        }
        // The upload took some time. The owner can have changed the token or its role since the start.
        self.keep(&Signed { needs_look: true, ..from.signed.clone() }).await?;
        self.check_seen(from, &place, &seen).await?;
        // The save compares the content again, because another person can be faster.
        let replaces = hash_of(&seen)?;
        let Some(name) = name else {
            let expected = Json::from_iter([(place.field.clone(), replaces)]);
            let record = Json::from_iter([(place.field, Json::Null)]);
            let change = json!({
                "op": "update", "collection": place.collection, "id": place.id.to_string(),
                "expected": expected, "record": record,
            });
            let body = json!({ "changes": [change] }).to_string();
            let write = Call::Write { is_dry: false };
            let saved = self.ask::<Json>(write, from, body.as_bytes()).await;
            saved.map_err(changed)?;
            return Ok(Reply::json(&json!({ "saved": true })));
        };
        let _held = self.memory.answer(size).await.ok_or_else(Reply::busy)?;
        let content = blocking(move || {
            file.rewind()?;
            let mut content = Vec::with_capacity(size);
            file.take(size as u64).read_to_end(&mut content)?;
            Ok(content)
        });
        let content = content.await?;
        let From { headers, signed } = from;
        // This is the last look at the session, directly before the first byte goes out. After it, only
        // the database server can refuse the file, with the token and the rule of its role.
        let may_go = || self.is_still_signed(headers, signed);
        let replaces = replaces.map_or(Replaces::Nothing, Replaces::Hash);
        let new = (&place, NewFile { name: &name, replaces, kind: None });
        let sent =
            self.upstream.save_file(new, &signed.token, &content, &self.memory, &may_go).await;
        let answer = sent.map_err(|error| no_server(&error))?.ok_or_else(Reply::signed_out)?;
        self.good(from, answer).map_err(changed)?;
        Ok(Reply::json(&json!({ "saved": true })))
    }

    /// Refuses a write that sets a field with a file, also to `null` and in a new record. Only
    /// [`Self::change_file`] compares the file that is there with the one that the person saw.
    ///
    /// An undo stays possible: the server refuses it when a later change touched the record.
    pub async fn refuse_files(&self, from: &From, changes: &Json) -> Step<()> {
        let list = changes["changes"].as_array().map_or(&[][..], Vec::as_slice);
        let mut fields = HashSet::new();
        for change in list {
            let (Some(name), Some(record)) =
                (change["collection"].as_str(), change["record"].as_object())
            else {
                continue;
            };
            // The server refuses all other values for a file, so most writes need no schema.
            let can_be_file = |value: &Json| value.is_null() || value.is_object();
            let found = record.iter().filter(|(_, value)| can_be_file(value));
            fields.extend(found.map(|(field, _)| (name, field.as_str())));
        }
        if fields.is_empty() {
            return Ok(());
        }
        let schema: Schema = self.ask(Call::Schema, from, b"").await?;
        let (mut known, mut files) = (HashSet::new(), HashSet::new());
        for part in &schema.collections {
            known.insert(part.name.as_str());
            files.extend(part.files().map(|field| (part.name.as_str(), field)));
        }
        // A new collection is not in the schema yet. The page never fills one in the same request.
        let creates = list.iter().any(|change| change["op"] == "create_collection");
        let has_file = fields
            .iter()
            .any(|place| files.contains(place) || (creates && !known.contains(place.0)));
        if has_file {
            let message = "A file can change only on its own, and not with other values. Nothing was \
                           saved.";
            return Err(Reply::error(StatusCode::FORBIDDEN, message));
        }
        Ok(())
    }

    /// Refuses a change when the file is not the one that the person saw.
    ///
    /// It compares the name, the type, the size and the SHA-256. The save compares the SHA-256 once more,
    /// so only a new name or type of the same content can come in between.
    async fn check_seen(&self, from: &From, place: &Place, seen: &Json) -> Step<()> {
        if self.current(from, place).await? == *seen {
            return Ok(());
        }
        Err(file_changed())
    }

    /// The value of a field with a file: `null`, or the name, type, size and SHA-256.
    async fn current(&self, from: &From, place: &Place) -> Step<Json> {
        let schema: Schema = self.ask(Call::Schema, from, b"").await?;
        // Only names from the schema go into a query, so a request cannot add to it.
        let part = schema.collections.iter().find(|part| part.name == place.collection);
        let field = part.and_then(|part| part.files().find(|field| *field == place.field));
        let (Some(part), Some(field)) = (part, field) else { return Err(nothing_here()) };
        let query = json!({
            "query": format!("{} | where id = $id | select {field}", part.name),
            "params": { "id": { "type": "int", "value": place.id.to_string() } },
        });
        let answer: Json = self.ask(Call::Query, from, query.to_string().as_bytes()).await?;
        let now = answer["rows"].get(0).and_then(|row| row.get(0));
        now.cloned().ok_or_else(nothing_here)
    }
}

/// The SHA-256 in the value of a field, or `None` without a file. It goes into the head of a request.
fn hash_of(seen: &Json) -> Step<Option<&str>> {
    if seen.is_null() {
        return Ok(None);
    }
    let hash = seen["sha256"].as_str().filter(|hash| lobster_core::File::is_sha256_text(hash));
    hash.map(Some).ok_or_else(|| broken("the database server sent a file without its SHA-256"))
}

fn file_changed() -> Reply {
    let message = "Somebody changed this file since you opened the record. Nothing was saved.";
    let body = json!({ "error": {
        "code": "file_changed", "message": message,
        "hint": "Load the record again and look at the file that is there now.",
    } });
    Reply::new(StatusCode::CONFLICT, "application/json", body.to_string())
}

/// The answer when the comparison in the save found another file. The person gets the same words as
/// from the first comparison.
fn changed(reply: Reply) -> Reply {
    let is_changed = reply.status == StatusCode::CONFLICT
        && serde_json::from_slice::<Json>(&reply.body)
            .is_ok_and(|body| body["error"]["code"] == ErrorCode::RecordChanged.name());
    if is_changed { file_changed() } else { reply }
}

/// One answer for a record or a field that is missing, that a role hides, or that has no file. The
/// texts of the server can tell them apart.
fn no_file(reply: Reply) -> Reply {
    match reply.status {
        StatusCode::BAD_REQUEST
        | StatusCode::FORBIDDEN
        | StatusCode::NOT_FOUND
        | StatusCode::CONFLICT
        | StatusCode::UNPROCESSABLE_ENTITY => nothing_here(),
        _ => reply,
    }
}

fn nothing_here() -> Reply {
    Reply::error(StatusCode::NOT_FOUND, "There is no file here, or your role does not show it.")
}

fn no_preview(message: &str) -> Reply {
    with_hint(message, "You can download the file.")
}

/// The type of a picture that the page can show. It is one of four, and comes from the bytes.
fn picture(bytes: &[u8]) -> Step<&'static str> {
    let refuse = |message: &str| Err(no_preview(message));
    match Image::read(bytes) {
        Ok(image) if image.fits(MOST_SIDE, MOST_PIXELS) => Ok(image.kind.media_type()),
        Ok(_) => refuse("This picture is too large to show here."),
        Err(Refusal::NoPicture) => refuse("Only PNG, JPEG, GIF and WebP pictures can show here."),
        Err(Refusal::Damaged) => refuse("This picture is damaged, so it does not show here."),
        Err(Refusal::Animated) => refuse("Pictures that move do not show here."),
    }
}
