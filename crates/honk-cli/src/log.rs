//! The log: one line of JSON for each event, on the standard error.
//!
//! One thread writes the lines. When nobody reads the log, new lines are lost and the server
//! continues.

use std::io::Write;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread;
use std::time::Duration;

use serde_json::Value as Json;

const MAX_WAITING: usize = 4096;

enum Message {
    Line(String),
    /// Answers when all earlier lines are out.
    Flush(SyncSender<()>),
}

static WRITER: OnceLock<SyncSender<Message>> = OnceLock::new();
/// Only a number to show, so the order of other memory does not matter.
static LOST: AtomicU64 = AtomicU64::new(0);

pub fn line(line: &Json) {
    if writer().try_send(Message::Line(line.to_string())).is_err() {
        LOST.fetch_add(1, Ordering::Relaxed);
    }
}

pub fn error(message: &str) {
    line(&serde_json::json!({ "event": "error", "message": message }));
}

/// The number of lines that nobody read.
pub fn lost() -> u64 {
    LOST.load(Ordering::Relaxed)
}

/// Waits for the lines before the program ends, but not for long.
pub fn flush() {
    let (done, is_done) = sync_channel(1);
    if writer().try_send(Message::Flush(done)).is_ok() {
        let _ = is_done.recv_timeout(Duration::from_secs(2));
    }
}

fn writer() -> &'static SyncSender<Message> {
    WRITER.get_or_init(|| {
        let (sender, receiver) = sync_channel(MAX_WAITING);
        thread::spawn(move || write_all(&receiver));
        sender
    })
}

fn write_all(messages: &Receiver<Message>) {
    for message in messages {
        match message {
            // Without a standard error, there is no place to report this.
            Message::Line(line) => {
                drop(writeln!(std::io::stderr(), "{}", crate::term::clean(&line)));
            }
            Message::Flush(done) => drop(done.send(())),
        }
    }
}
