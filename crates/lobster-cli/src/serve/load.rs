//! `/v1/load`: many records in one transaction. The body has one JSON value in each line.

use std::cell::RefCell;
use std::time::Duration;

use http_body_util::BodyExt;
use hyper::body::{Body, Incoming};
use lobster_core::{
    Check, Computed, Field, InputError, JsonTexts, RequestKey, SavedAnswer, Writer,
};
use serde::Deserialize;
use serde::de::IgnoredAny;
use tokio::time::{Instant, timeout_at};

use super::api::App;
use super::clock::Clock;
use super::errors::{self, Code, parse};
use super::labels::{Count, IN_JUMPS, Labels, MAX_LABELS};
use super::limits::{Kind, Load, Place, SMALL_RESPONSE, User, open_size};
use super::repeat::{self, Key};
use super::route::{Memory, Reply, Route, Step};
use crate::changes::{self, Author, Change, MAX_WORK, Once, Run};
use crate::values::Form;

/// The time for the body, and one second more for each [`PER_SECOND`] bytes that arrived.
pub const TIME: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 30 });
pub const PER_SECOND: usize = 512 << 10;
/// The time without a new byte.
pub const IDLE: Duration = Duration::from_secs(10);

/// The most bytes of the first line.
pub const MAX_HEAD: usize = 1 << 20;
/// For each byte of a load: the bytes of records that it can read and write beside [`MAX_WORK`].
const WORK_PER_BYTE: u64 = 64;

/// The first line.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Head {
    #[serde(default)]
    dry_run: bool,
    reason: Option<String>,
    /// [`NewCollection`] reads it later, after the check of the right.
    create: Option<IgnoredAny>,
}

/// The new collection in the first line.
#[derive(Deserialize)]
struct NewCollection {
    create: Create,
}

/// The members of the operation `create_collection`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Create {
    collection: String,
    fields: Vec<Field>,
    #[serde(default)]
    checks: Vec<Check>,
    #[serde(default)]
    computed: Vec<Computed>,
    #[serde(default)]
    unique_together: Vec<Vec<String>>,
    #[serde(default)]
    reuse_names: Vec<String>,
}

/// The lines of a body. Each one is correct JSON.
#[derive(Default)]
pub struct Lines {
    /// The most bytes and values of one line, without the first one.
    limit: (usize, usize),
    bytes: Vec<u8>,
    head: Option<Head>,
    count: usize,
    /// The start of the last line, which can be incomplete.
    start: usize,
    /// The memory of the largest line when it is open, for [`Kind::Open`].
    open: usize,
    labels: Count,
    /// The memory for the answer.
    answer: Option<Place>,
}

/// What a load found while it ran.
#[derive(Default)]
struct Found {
    labels: Labels,
    /// The member `refs` of the answer.
    refs: String,
    /// The roles that show something else with the new collection, for a dry run of the owner.
    roles_changed: Vec<String>,
    /// The engine has its own errors, so an answer about a line waits here.
    refused: RefCell<Option<Reply>>,
}

impl Lines {
    /// One line can have as many bytes and values as a request.
    fn new(bytes: usize, values: usize) -> Self {
        Self { limit: (bytes, values), ..Self::default() }
    }

    /// Adds bytes and looks at each line that is complete now.
    fn add(&mut self, data: &[u8]) -> Step<()> {
        let mut from = self.bytes.len();
        self.bytes.extend_from_slice(data);
        while let Some(end) = self.bytes[from..].iter().position(|byte| *byte == b'\n') {
            self.check(from + end)?;
            from += end + 1;
            self.start = from;
        }
        // A line without an end must not fill the memory first.
        if self.bytes.len() - self.start > self.most() { Err(self.too_long()) } else { Ok(()) }
    }

    fn end(&mut self) -> Step<()> {
        if self.start < self.bytes.len() {
            self.check(self.bytes.len())?;
        }
        if self.count == 0 {
            let message = "the first line of a load is an object such as {\"dry_run\": false}";
            return Err(Reply::error(Code::INVALID_REQUEST, message));
        }
        Ok(())
    }

    fn check(&mut self, end: usize) -> Step<()> {
        let line = &self.bytes[self.start..end];
        if line.len() > self.most() {
            return Err(self.too_long());
        }
        self.count += 1;
        let count = self.count;
        let values = errors::check_request(line, self.limit.1).map_err(|reply| reply.at(count))?;
        if count == 1 {
            self.head = Some(parse(line).map_err(|reply| reply.at(count))?);
        } else {
            self.labels.add(line);
            if self.labels.labels > MAX_LABELS {
                let message = format!("a load can have {MAX_LABELS} labels");
                return Err(Reply::error(Code::REQUEST_TOO_LARGE, &message).at(count));
            }
        }
        self.open = self.open.max(open_size(line.len(), values));
        Ok(())
    }

    /// The most bytes of the next line.
    fn most(&self) -> usize {
        if self.count == 0 { MAX_HEAD } else { self.limit.0 }
    }

    /// The memory for the largest line, the table of the labels and the ids of the lines, for
    /// [`Kind::Open`]. That kind has 16 bytes for each byte here.
    pub fn open(&self) -> usize {
        self.open + (self.labels.table() + self.count * IN_JUMPS).div_ceil(16)
    }

    fn too_long(&self) -> Reply {
        let which = if self.count == 0 { "the first line" } else { "a line" };
        let message = format!("{which} can have {} MiB", self.most() >> 20);
        Reply::error(Code::REQUEST_TOO_LARGE, &message).at(self.count + 1)
    }

    fn first(&self) -> &[u8] {
        self.bytes.split(|byte| *byte == b'\n').next().unwrap_or_default()
    }

    /// The changes with their positions from 0. The first line has the position 0 and is no change.
    fn changes(&self) -> impl Iterator<Item = (usize, &[u8])> {
        let text = self.bytes.strip_suffix(b"\n").unwrap_or(&self.bytes);
        text.split(|byte| *byte == b'\n').enumerate().skip(1)
    }
}

/// Reads the body. The memory for it is free when the second value goes away.
pub async fn read(app: &App, user: &User, body: &mut Incoming) -> Step<(Lines, Load)> {
    let max = app.limits.load_bytes;
    let too_large = || {
        let message = format!("a load can have {max} bytes on this server");
        Reply::error(Code::REQUEST_TOO_LARGE, &message).hint("send it in more than one load")
    };
    let size = body.size_hint();
    if size.lower() > max as u64 {
        return Err(too_large());
    }
    let mut place = app.limits.start_load(user).await.ok_or_else(Reply::busy)?;
    let mut lines = Lines::new(app.limits.request_bytes, app.limits.request_values);
    // The system gives the memory only when the bytes arrive.
    let most = size.upper().map_or(max, |bytes| bytes.min(max as u64) as usize);
    lines.bytes.try_reserve_exact(most).map_err(|_| Reply::busy())?;
    let mut end = Instant::now() + TIME;
    let mut idle_end = Instant::now() + IDLE;
    loop {
        let more = Duration::from_secs((lines.bytes.len() / PER_SECOND) as u64);
        let frame = timeout_at(idle_end.min(end + more), body.frame()).await;
        let late = |_| Reply::error(Code::REQUEST_TIMEOUT, "the request did not arrive in time");
        let Some(frame) = frame.map_err(late)? else { break };
        let broken = |_| Reply::error(Code::INVALID_REQUEST, "the body is not complete");
        let Ok(data) = frame.map_err(broken)?.into_data() else { continue };
        if data.is_empty() {
            continue;
        }
        if lines.bytes.len() + data.len() > max {
            return Err(too_large());
        }
        let wait = Instant::now();
        if !app.limits.grow_load(user, &mut place, lines.bytes.len() + data.len()).await {
            return Err(Reply::busy());
        }
        // The client is not late when it waited for the server.
        end += wait.elapsed();
        lines.add(&data)?;
        idle_end = Instant::now() + IDLE;
    }
    lines.end()?;
    if lines.open() > app.limits.most_open() {
        let message = "the load has too many lines or labels beside a line with many values";
        return Err(
            Reply::error(Code::REQUEST_TOO_LARGE, message).hint("send it in more than one load")
        );
    }
    // After the commit, the client must get its answer. So the memory comes before the turn to write.
    let has_refs = lines.labels.labels > 0 && lines.head.as_ref().is_some_and(|head| !head.dry_run);
    let answer = lines.labels.answer();
    if has_refs && answer > SMALL_RESPONSE {
        let memory = app.limits.take_bytes(user, Kind::Responses, answer).await;
        lines.answer = Some(memory.ok_or_else(Reply::busy)?);
    }
    if !app.limits.open_load(user, &mut place).await {
        return Err(Reply::busy());
    }
    Ok((lines, place))
}

/// Saves all lines or none of them. Only the line that runs now is open in the memory.
pub fn save(app: &App, mut lines: Lines, author: &Author, key: Option<Key>) -> Step<Reply> {
    let memory = lines.answer.take();
    let reply = save_all(app, &lines, author, key)?;
    Ok(match memory {
        Some(memory) => reply.memory(Memory::Has(memory)),
        None => reply,
    })
}

fn save_all(app: &App, lines: &Lines, author: &Author, key: Option<Key>) -> Step<Reply> {
    let Some(head) = &lines.head else { return Err(Reply::crashed()) };
    let key = key.filter(|_| !head.dry_run).map(|key| key.of(Route::Load, &lines.bytes));
    let new = lines.bytes.len().saturating_mul(4);
    if !app.is_known(key.as_ref())?
        && let Some(reason) = app.disk.refusal(&app.db, new)
    {
        return Err(Reply::error(Code::DISK_FULL, reason));
    }
    let mut found = Found { labels: Labels::new(lines.count), ..Found::default() };
    let mut run = |writer: &mut Writer<'_>| {
        run_all(lines, head, author, key.as_ref(), &app.clock, writer, &mut found)
    };
    let saved = if head.dry_run {
        app.db.dry_run_for(&author.sight, |_, writer| run(writer))
    } else {
        app.db.write().and_then(|mut writer| {
            let saved = run(&mut writer)?;
            if matches!(saved, Once::New(_)) {
                writer.commit()?;
            }
            Ok(saved)
        })
    };
    let Found { labels, refs, roles_changed, refused } = found;
    if let Some(reply) = refused.into_inner() {
        return Err(reply);
    }
    let saved = saved.map_err(|error| {
        let open = |(i, line)| Some((i, parse::<Change>(line).ok()?));
        app.failed(labels.place(error, lines.changes().filter_map(open)))
    })?;
    repeat::reply(saved, |saved| {
        let mut start = format!(
            r#"{{"committed":{},"inserted":{},"updated":{},"deleted":{}"#,
            !head.dry_run, saved.inserted, saved.updated, saved.deleted
        );
        if head.dry_run {
            start.push_str(r#","dry_run":true"#);
            if !roles_changed.is_empty() {
                let roles = serde_json::json!(roles_changed);
                start.push_str(&format!(r#","roles_changed":{roles}"#));
            }
        } else if let Some(change) = saved.change.filter(|_| author.sight.access.is_none()) {
            start.push_str(&format!(r#","change":{change}"#));
        }
        // `refs` has room for the start already.
        let mut answer = refs;
        if answer.is_empty() && lines.labels.labels > 0 && !head.dry_run {
            // The file does not keep them for a repeated answer.
            answer.push_str(r#","refs_complete":false"#);
        }
        answer.insert_str(0, &start);
        answer.push('}');
        Reply::json(answer)
    })
}

/// Reads the new collection of the first line.
fn new_collection(line: &[u8]) -> Step<Change> {
    let NewCollection { create } = parse(line)?;
    let Create { collection, fields, checks, computed, unique_together, reuse_names } = create;
    Ok(Change::CreateCollection {
        collection,
        fields,
        checks,
        computed,
        unique_together,
        reuse_names,
    })
}

fn run_all(
    lines: &Lines,
    head: &Head,
    author: &Author,
    key: Option<&RequestKey>,
    clock: &Clock,
    writer: &mut Writer<'_>,
    found: &mut Found,
) -> lobster_core::Result<Once<SavedAnswer>> {
    let Found { labels, refs, roles_changed, refused } = found;
    let refuse = |reply: Reply, i: usize| -> lobster_core::Error {
        refused.replace(Some(reply.at(i + 1)));
        // Nobody sees this one.
        InputError::new("a line is not valid").into()
    };
    let open = |i: usize, line: &[u8]| -> lobster_core::Result<Change> {
        let change = parse::<Change>(line).and_then(|change| {
            if change.is_for_records() {
                return Ok(change);
            }
            let message = "a load can only insert, update and delete records";
            Err(Reply::error(Code::INVALID_REQUEST, message))
        });
        change.map_err(|reply| refuse(reply, i))
    };
    let now = clock.now();
    if let Some(key) = key {
        changes::check_saved(writer, author, key, now)?;
    }
    let mut run = Run::start(writer, author, head.reason.as_deref(), Form::EXACT)?.count();
    run.is_dry = head.dry_run;
    // A load can be long, so its limit grows with its size, and it has no limit for the time.
    writer.limit_work(MAX_WORK + WORK_PER_BYTE * lines.bytes.len() as u64, None);
    if let Some(key) = key {
        let found = changes::find(writer, key, now, |answer| {
            if head.create.is_some() && changes::check_schema(author).is_err() {
                return Ok(false);
            }
            if let Some(has_rights) = writer.can_have_answer(answer) {
                return Ok(has_rights);
            }
            for (i, line) in lines.changes() {
                if !open(i, line)?.can_repeat_name(writer) {
                    return Ok(false);
                }
            }
            Ok(true)
        })?;
        if let Some(found) = found {
            return Ok(found);
        }
    }
    // As in `/v1/write`, the rights and the formats of all comparisons come first.
    let compared = || lines.changes().filter(|(_, line)| has_expected(line));
    if head.create.is_some() {
        // Before the name and the definition, so the answer tells nothing about other collections.
        changes::check_schema(author).map_err(|error| changes::at(error, 0))?;
        let create = new_collection(lines.first()).map_err(|reply| refuse(reply, 0))?;
        run.add_with_own(writer, 0, &create, &[], &JsonTexts::new())?;
    }
    for (i, line) in compared() {
        run.check(writer, i, &open(i, line)?)?;
    }
    let mut rest = lines.changes();
    while let Some((i, line)) = rest.next() {
        let mut change = open(i, line)?;
        let label = labels.take(&mut change).map_err(|error| changes::at(error, i))?;
        let own = labels.resolve(writer, &mut change).map_err(|error| changes::at(error, i))?;
        let texts = change.texts(writer, || Some(line));
        match run.add_with_own(writer, i, &change, &own, &texts) {
            Ok(Some(id)) => labels.add(i, &change, label, id),
            Ok(None) => {}
            Err(error) => {
                // Without a role, a client can write to all collections.
                if changes::is_old(&error) && author.sight.access.is_some() {
                    rest.try_for_each(|(i, line)| run.check_rest(writer, i, &open(i, line)?))?;
                }
                return Err(error);
            }
        }
    }
    let saved = run.end(writer)?;
    *roles_changed = saved.changed_roles;
    let answer = saved.answer;
    if let Some(key) = key {
        writer.keep_answer(key, now, answer.clone())?;
    }
    if lines.labels.labels > 0 && !head.dry_run {
        *refs = labels.json(writer, &lines.labels)?;
    }
    Ok(Once::New(answer))
}

fn has_expected(line: &[u8]) -> bool {
    has_name(line, b"\"expected\"")
}

/// Returns `false` only when the line has no member with this name, which comes with its quotes. A name
/// can also be written with `\u`, so each line with a backslash is a maybe.
pub fn has_name(line: &[u8], name: &[u8]) -> bool {
    line.contains(&b'\\') || line.windows(name.len()).any(|part| part == name)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    fn new() -> Lines {
        Lines::new(1000, 100)
    }

    fn code(result: Step<()>) -> &'static str {
        result.err().unwrap().extra.problem.unwrap().code.0
    }

    #[test]
    fn lines_can_arrive_in_parts_of_any_size() {
        let text = b"{}\n{\"a\": 1}\r\n[2]\n";
        for size in 1..=text.len() {
            for text in [&text[..], &text[..text.len() - 1]] {
                let mut lines = new();
                for part in text.chunks(size) {
                    lines.add(part).map_err(|_| "refused").unwrap();
                }
                lines.end().map_err(|_| "refused").unwrap();
                let changes: Vec<_> = lines.changes().collect();
                assert_eq!(changes, [(1, &b"{\"a\": 1}\r"[..]), (2, &b"[2]"[..])]);
            }
        }
    }

    #[test]
    fn the_first_wrong_line_stops_the_load() {
        assert_eq!(code(new().end()), "invalid_request");
        for text in ["\n", "[]\n", "{\"other\": 1}\n", "{}\n\n", "{}\n{\"a\": 1, \"a\": 2}\n"] {
            assert_eq!(code(new().add(text.as_bytes())), "invalid_request", "{text}");
        }
        let many = format!("[{}1]\n", "1,".repeat(99));
        // The first one has no end yet, and it is too long already.
        for text in [" ".repeat(1001), many] {
            let mut lines = new();
            lines.add(b"{}\n").map_err(|_| "refused").unwrap();
            assert_eq!(code(lines.add(text.as_bytes())), "request_too_large");
        }
    }
}
