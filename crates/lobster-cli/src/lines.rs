//! Standard input and output for `lobster mcp`. Each line is one message. A line with too many
//! values, or with a name two times in an object, gets an error before the library reads it.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value as Json, json};
use tokio::io::{
    AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader, DuplexStream,
    duplex,
};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep, timeout};

use crate::names;

/// `/mcp` has the same limits.
const MAX_LINE: usize = crate::mcp::MAX_MESSAGE;
const BUFFER: usize = 64 << 10;
/// The pictures that can be in the memory for a client that does not read them.
const MOST_PICTURES: usize = 4;
/// The time without an answer after which the client has all of them.
const PAUSE: Duration = Duration::from_millis(100);
/// A picture waits for its place. After this time, it gets an error.
const WAIT: Duration = Duration::from_secs(10);
const LOOK_AGAIN: Duration = Duration::from_millis(20);
/// Only an answer with a picture has this. A text has a `\` before each quote.
const PICTURE: &[u8] = b"\"type\":\"image\"";

/// Counts the pictures that the client did not read yet. The library keeps them without a limit, and does
/// not tell which answer it throws away.
///
/// A clone counts the same pictures.
#[derive(Clone, Default)]
pub struct Unread(Arc<Mutex<Counts>>);

#[derive(Default)]
struct Counts {
    /// The calls that make a picture now.
    making: usize,
    /// The pictures that the library has, or that the writer did not finish.
    made: usize,
    is_writing: bool,
    /// The end of the last picture or line.
    last: Option<Instant>,
}

/// The place of a call that makes a picture. It is free after the drop.
pub struct Making(Unread);

impl Unread {
    fn counts(&self) -> MutexGuard<'_, Counts> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits for a place, but not for long.
    pub async fn enter(&self) -> Option<Making> {
        let place = async {
            loop {
                if let Some(place) = self.try_enter() {
                    return place;
                }
                sleep(LOOK_AGAIN).await;
            }
        };
        timeout(WAIT, place).await.ok()
    }

    fn try_enter(&self) -> Option<Making> {
        let mut counts = self.counts();
        // The library throws the answer of a cancelled call away, and it never comes to the writer. So after a
        // pause, there is nothing left.
        if !counts.is_writing && counts.last.is_none_or(|last| last.elapsed() >= PAUSE) {
            counts.made = 0;
        }
        if counts.making + counts.made >= MOST_PICTURES {
            return None;
        }
        counts.making += 1;
        Some(Making(self.clone()))
    }

    fn start(&self) {
        self.counts().is_writing = true;
    }

    fn end(&self, line: &[u8]) {
        let has_picture = line.windows(PICTURE.len()).any(|part| part == PICTURE);
        let mut counts = self.counts();
        counts.made = counts.made.saturating_sub(usize::from(has_picture));
        counts.is_writing = false;
        counts.last = Some(Instant::now());
    }
}

impl Making {
    /// The picture is ready, and goes to the library.
    pub fn keep(self) {
        let mut counts = self.0.counts();
        counts.made += 1;
        counts.last = Some(Instant::now());
    }
}

impl Drop for Making {
    fn drop(&mut self) {
        self.0.counts().making -= 1;
    }
}

/// Ends the input for the library, which then finishes the calls that it has and sends their answers.
///
/// A clone is the same stop.
#[derive(Clone)]
pub struct Stop(Arc<watch::Sender<bool>>);

impl Default for Stop {
    fn default() -> Self {
        Self(Arc::new(watch::Sender::new(false)))
    }
}

impl Stop {
    pub fn set(&self) {
        self.0.send_replace(true);
    }

    pub fn is_set(&self) -> bool {
        *self.0.borrow()
    }

    async fn wait(self) {
        let mut state = self.0.subscribe();
        // `self` has the sender, so this only ends after `set`.
        drop(state.wait_for(|is_set| *is_set).await);
    }
}

/// The two ends for the library, and the task that writes. Wait for it after the library stops, so
/// that the client gets each answer.
pub fn checked(
    input: impl AsyncRead + Send + Unpin + 'static,
    output: impl AsyncWrite + Send + Unpin + 'static,
    unread: Unread,
    stop: Stop,
) -> (DuplexStream, DuplexStream, JoinHandle<()>) {
    let (to_library, from_client) = duplex(BUFFER);
    let (to_client, from_library) = duplex(BUFFER);
    let (send, errors) = mpsc::channel(16);
    let all = read(BufReader::new(input), to_library, send);
    tokio::spawn(async move {
        tokio::select! {
            () = all => {}
            () = stop.wait() => {}
        }
    });
    let writer = tokio::spawn(write(BufReader::new(from_library), errors, output, unread));
    (from_client, to_client, writer)
}

async fn read(
    mut input: BufReader<impl AsyncRead + Unpin>,
    mut to_library: DuplexStream,
    errors: mpsc::Sender<String>,
) {
    let mut line = Vec::new();
    loop {
        line.clear();
        line.shrink_to(BUFFER);
        // One byte more tells that the line is too long.
        let mut part = (&mut input).take(MAX_LINE as u64 + 1);
        match part.read_until(b'\n', &mut line).await {
            Ok(1..) => {}
            Ok(0) | Err(_) => return,
        }
        let is_too_long = line.len() > MAX_LINE;
        if is_too_long && !line.ends_with(b"\n") && !skip_line(&mut input).await {
            return;
        }
        let refused = if is_too_long {
            let why = format!(
                "it can have at most {} MiB. Write fewer records in one call, and save a larger \
                 file with `lobster file put`",
                MAX_LINE >> 20
            );
            Some(refusal(&[], &why))
        } else if line.trim_ascii().is_empty() {
            None
        } else {
            match names::check(&line) {
                Ok(..=names::MAX_AGENT_VALUES) => None,
                Ok(_) => {
                    let max = names::MAX_AGENT_VALUES;
                    Some(refusal(&line, &format!("too many values: one message can have {max}")))
                }
                Err(error) => Some(refusal(&line, &error.to_string())),
            }
        };
        let is_open = match refused {
            Some(error) => errors.send(error).await.is_ok(),
            None => {
                let packed = crate::mcp::pack(&line);
                to_library.write_all(packed.as_deref().unwrap_or(&line)).await.is_ok()
            }
        };
        if !is_open {
            return;
        }
    }
}

/// Reads the rest of a line and keeps nothing of it. Returns `false` at the end of the input.
async fn skip_line(input: &mut BufReader<impl AsyncRead + Unpin>) -> bool {
    loop {
        let Ok(part) = input.fill_buf().await else { return false };
        if part.is_empty() {
            return false;
        }
        let end = part.iter().position(|byte| *byte == b'\n');
        let used = end.map_or(part.len(), |end| end + 1);
        input.consume(used);
        if end.is_some() {
            return true;
        }
    }
}

/// An error with the id of the message, when it has one, so the client does not wait for an answer.
fn refusal(line: &[u8], why: &str) -> String {
    #[derive(Deserialize)]
    struct Message {
        id: Json,
    }
    // This keeps only the id. A list or an object is not one.
    let id = serde_json::from_slice(line).map_or(Json::Null, |message: Message| message.id);
    let id = if id.is_string() || id.is_number() { id } else { Json::Null };
    let error = json!({ "code": -32600, "message": format!("the message is refused: {why}") });
    json!({ "jsonrpc": "2.0", "id": id, "error": error }).to_string() + "\n"
}

/// Writes complete lines, so an error never lands inside an answer of the library.
async fn write(
    mut from_library: BufReader<DuplexStream>,
    mut errors: mpsc::Receiver<String>,
    mut output: impl AsyncWrite + Unpin,
    unread: Unread,
) {
    let mut line = Vec::new();
    let mut has_errors = true;
    loop {
        tokio::select! {
            has_more = async {
                from_library.fill_buf().await.is_ok_and(|part| !part.is_empty())
            } => {
                if !has_more {
                    break;
                }
                unread.start();
                if from_library.read_until(b'\n', &mut line).await.is_err() {
                    break;
                }
                if output.write_all(&line).await.is_err() || output.flush().await.is_err() {
                    return;
                }
                unread.end(&line);
                line.clear();
                line.shrink_to(BUFFER);
            }
            error = errors.recv(), if has_errors => match error {
                Some(error) => {
                    unread.start();
                    let is_open = output.write_all(error.as_bytes()).await.is_ok();
                    if !is_open || output.flush().await.is_err() {
                        return;
                    }
                    unread.end(b"");
                }
                None => has_errors = false,
            },
        }
    }
    while let Ok(error) = errors.try_recv() {
        if output.write_all(error.as_bytes()).await.is_err() {
            return;
        }
    }
    let _ = output.flush().await;
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    /// The client reads nothing, so four pictures stay in the memory, and the fifth one waits.
    #[tokio::test(start_paused = true)]
    async fn a_client_that_does_not_read_gets_only_four_pictures() {
        let unread = Unread::default();
        let (_input, server) = duplex(BUFFER);
        let (output, mut answers) = duplex(16);
        let (_from_client, mut to_client, _writer) =
            checked(server, output, unread.clone(), Stop::default());
        for _ in 0..MOST_PICTURES {
            unread.enter().await.unwrap().keep();
        }
        let line = br#"{"result":{"content":[{"type":"image","data":"abc"}]}}"#;
        let size = MOST_PICTURES * (line.len() + 1);
        for _ in 0..MOST_PICTURES {
            to_client.write_all(line).await.unwrap();
            to_client.write_all(b"\n").await.unwrap();
        }
        let start = Instant::now();
        assert!(unread.enter().await.is_none(), "a fifth picture");
        assert!(start.elapsed() >= WAIT);

        // The end of the first line makes one place, also without a pause.
        let mut first = vec![0; line.len() + 1];
        answers.read_exact(&mut first).await.unwrap();
        let place = unread.enter().await.unwrap();
        assert!(unread.try_enter().is_none());
        drop(place);
        let mut rest = vec![0; size - first.len()];
        answers.read_exact(&mut rest).await.unwrap();
        sleep(PAUSE).await;
        let all: Vec<_> = (0..MOST_PICTURES).map(|_| unread.try_enter().unwrap()).collect();
        assert!(unread.try_enter().is_none());
        drop(all);
    }

    /// The library throws the answer of a cancelled call away, so no line comes for it.
    #[tokio::test(start_paused = true)]
    async fn a_cancelled_picture_gives_its_place_back() {
        let unread = Unread::default();
        // These end before their picture is ready.
        for _ in 0..2 * MOST_PICTURES {
            drop(unread.try_enter().unwrap());
        }
        for _ in 0..MOST_PICTURES {
            unread.try_enter().unwrap().keep();
        }
        assert!(unread.try_enter().is_none());
        let start = Instant::now();
        let slow = unread.enter().await.unwrap();
        assert!(start.elapsed() < 2 * PAUSE, "{:?}", start.elapsed());
        // A long work is no pause of the writer: its place stays used.
        sleep(10 * PAUSE).await;
        let others: Vec<_> = (1..MOST_PICTURES).map(|_| unread.try_enter().unwrap()).collect();
        assert!(unread.try_enter().is_none());
        drop((slow, others));
    }

    #[tokio::test]
    async fn a_refused_line_gets_an_error_and_the_next_one_goes_on() {
        let list = |n: usize| format!("[{}1]", "1,".repeat(n - 1));
        let good = r#"{"jsonrpc":"2.0","id":9,"method":"ping"}"#;
        let input = [
            format!(r#"{{"id":1,"params":{}}}"#, list(names::MAX_LIST + 1)),
            format!(r#"{{"params":{}1{},"id":"two"}}"#, "[".repeat(5000), "]".repeat(5000)),
            r#"{"id":3,"params":{"a":1,"a":2}}"#.to_owned(),
            r#"{"id":4,"id":5}"#.to_owned(),
            "not JSON".to_owned(),
            "x".repeat(MAX_LINE + 1),
            String::new(),
            good.to_owned(),
        ]
        .join("\n");
        let (mut client, server) = duplex(BUFFER);
        let (output, answers) = duplex(1 << 20);
        let (from_client, mut to_client, writer) =
            checked(server, output, Unread::default(), Stop::default());
        let send = tokio::spawn(async move { client.write_all(input.as_bytes()).await.unwrap() });
        let mut seen = String::new();
        BufReader::new(from_client).read_to_string(&mut seen).await.unwrap();
        assert_eq!(seen.trim(), good);
        send.await.unwrap();
        to_client.write_all(b"{\"answer\":1}\n").await.unwrap();
        drop(to_client);
        writer.await.unwrap();

        let mut text = String::new();
        BufReader::new(answers).read_to_string(&mut text).await.unwrap();
        let lines: Vec<Json> =
            text.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(lines.iter().filter(|line| line["answer"] == 1).count(), 1);
        let errors: Vec<_> = lines.iter().filter(|line| line["error"]["code"] == -32600).collect();
        let ids: Vec<_> = errors.iter().map(|line| line["id"].clone()).collect();
        assert_eq!(ids, [json!(1), json!("two"), json!(3), Json::Null, Json::Null, Json::Null]);
        for (error, why) in errors.iter().zip(["100000", "64", "", "", "", "1 MiB"]) {
            assert!(error["error"]["message"].as_str().unwrap().contains(why), "{error}");
        }
    }
}
