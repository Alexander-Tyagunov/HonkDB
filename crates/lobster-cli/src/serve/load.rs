//! `/v1/load`: many records in one transaction. The body has one JSON value in each line.

use std::time::Duration;

use http_body_util::BodyExt;
use hyper::body::{Body, Incoming};
use lobster_core::{InputError, RequestKey, SavedAnswer, Timestamp, Writer};
use serde::Deserialize;
use serde_json::json;
use tokio::time::{Instant, timeout_at};

use super::api::App;
use super::errors::{self, Code, parse};
use super::limits::{Load, MAX_REQUEST, User, open_size};
use super::repeat::{self, Key};
use super::route::{Reply, Route, Step};
use crate::changes::{self, Author, Change, Once, Run};
use crate::values::Form;

/// The time for the body, and one second more for each [`PER_SECOND`] bytes that arrived.
const TIME: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 30 });
const PER_SECOND: usize = 512 << 10;
/// The time without a new byte.
const IDLE: Duration = Duration::from_secs(10);

/// The first line.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Head {
    #[serde(default)]
    dry_run: bool,
    reason: Option<String>,
}

/// The lines of a body. Each one is correct JSON.
#[derive(Default)]
pub struct Lines {
    bytes: Vec<u8>,
    head: Option<Head>,
    count: usize,
    /// The start of the last line, which can be incomplete.
    start: usize,
    /// The memory of the largest line when it is open, for [`super::limits::Kind::Open`].
    pub open: usize,
}

impl Lines {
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
        if self.bytes.len() - self.start > MAX_REQUEST { Err(self.too_long()) } else { Ok(()) }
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
        if line.len() > MAX_REQUEST {
            return Err(self.too_long());
        }
        self.count += 1;
        let count = self.count;
        let values = errors::check(line).map_err(|reply| reply.at(count))?;
        if count == 1 {
            self.head = Some(parse(line).map_err(|reply| reply.at(count))?);
        }
        self.open = self.open.max(open_size(line.len(), values));
        Ok(())
    }

    fn too_long(&self) -> Reply {
        let message = format!("a line can have {} MiB", MAX_REQUEST >> 20);
        Reply::error(Code::REQUEST_TOO_LARGE, &message).at(self.count + 1)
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
    let mut lines = Lines::default();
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
    if !app.limits.open_load(user, &mut place).await {
        return Err(Reply::busy());
    }
    Ok((lines, place))
}

/// Saves all lines or none of them. Only the line that runs now is open in the memory.
pub fn save(app: &App, lines: &Lines, author: &Author, key: Option<Key>) -> Step<Reply> {
    let Some(head) = &lines.head else { return Err(Reply::crashed()) };
    let key = key.filter(|_| !head.dry_run).map(|key| key.of(Route::Load, &lines.bytes));
    let new = lines.bytes.len().saturating_mul(4);
    if !app.is_known(key.as_ref())?
        && let Some(reason) = app.disk.refusal(&app.db, new)
    {
        return Err(Reply::error(Code::DISK_FULL, reason));
    }
    // The engine has its own errors, so an answer about a line waits here.
    let mut refused = None;
    let mut run =
        |writer: &mut Writer<'_>| run_all(lines, head, author, key.as_ref(), writer, &mut refused);
    let saved = if head.dry_run {
        app.db.dry_run_as(author.access.as_ref(), |_, writer| run(writer))
    } else {
        app.db.write().and_then(|mut writer| {
            let saved = run(&mut writer)?;
            if matches!(saved, Once::New(_)) {
                writer.commit()?;
            }
            Ok(saved)
        })
    };
    let saved = match (saved, refused) {
        (_, Some(reply)) => return Err(reply),
        (saved, None) => saved.map_err(|error| app.failed(error))?,
    };
    repeat::reply(saved, |saved| {
        let mut answer = json!({
            "committed": !head.dry_run,
            "inserted": saved.inserted,
            "updated": saved.updated,
            "deleted": saved.deleted,
        });
        if head.dry_run {
            answer["dry_run"] = true.into();
        } else if let Some(change) = saved.change.filter(|_| author.access.is_none()) {
            answer["change"] = change.into();
        }
        Reply::json(answer.to_string())
    })
}

fn run_all(
    lines: &Lines,
    head: &Head,
    author: &Author,
    key: Option<&RequestKey>,
    writer: &mut Writer<'_>,
    refused: &mut Option<Reply>,
) -> lobster_core::Result<Once<SavedAnswer>> {
    let mut open = |i: usize, line: &[u8]| -> lobster_core::Result<Change> {
        let change = parse::<Change>(line).and_then(|change| {
            if change.is_for_records() {
                return Ok(change);
            }
            let message = "a load can only insert, update and delete records";
            Err(Reply::error(Code::INVALID_REQUEST, message))
        });
        change.map_err(|reply| {
            *refused = Some(reply.at(i + 1));
            // Nobody sees this one.
            InputError::new("a line is not valid").into()
        })
    };
    let mut run = Run::start(writer, author, head.reason.as_deref(), Form::EXACT)?.count();
    run.is_dry = head.dry_run;
    // As in `/v1/write`, the rights and the formats of all comparisons come first.
    let compared = || lines.changes().filter(|(_, line)| has_expected(line));
    let now = Timestamp::now();
    if let Some(key) = key {
        let found = changes::find(writer, key, now, || {
            let mut in_order = compared().chain(lines.changes());
            in_order.try_for_each(|(i, line)| run.check_right(writer, i, &open(i, line)?))
        })?;
        if let Some(found) = found {
            return Ok(found);
        }
    }
    for (i, line) in compared() {
        run.check(writer, i, &open(i, line)?)?;
    }
    for (i, line) in lines.changes() {
        run.add(writer, i, &open(i, line)?)?;
    }
    let answer = run.end(writer)?.answer;
    if let Some(key) = key {
        writer.keep_answer(key, now, answer.clone())?;
    }
    Ok(Once::New(answer))
}

/// Returns `false` only when the line has no member `expected`. A name can also be written with
/// `\u`, so each line with a backslash is a maybe.
fn has_expected(line: &[u8]) -> bool {
    line.contains(&b'\\') || line.windows(10).any(|part| part == b"\"expected\"")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    fn code(result: Step<()>) -> &'static str {
        result.err().unwrap().extra.problem.unwrap().code.0
    }

    #[test]
    fn lines_can_arrive_in_parts_of_any_size() {
        let text = b"{}\n{\"a\": 1}\r\n[2]\n";
        for size in 1..=text.len() {
            for text in [&text[..], &text[..text.len() - 1]] {
                let mut lines = Lines::default();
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
        assert_eq!(code(Lines::default().end()), "invalid_request");
        for text in ["\n", "[]\n", "{\"other\": 1}\n", "{}\n\n", "{}\n{\"a\": 1, \"a\": 2}\n"] {
            assert_eq!(code(Lines::default().add(text.as_bytes())), "invalid_request", "{text}");
        }
        // It has no end yet, and it is too long already.
        let mut lines = Lines::default();
        lines.add(b"{}\n").map_err(|_| "refused").unwrap();
        assert_eq!(code(lines.add(&vec![b' '; MAX_REQUEST + 1])), "request_too_large");
    }
}
