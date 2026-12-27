//! `/v1/export`: all rows of a query as lines, while the query runs.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use hyper::body::Bytes;
use hyper::{StatusCode, header::HeaderValue};
use lobster_core::{
    Column, Error, ErrorCode, InputError, QueryOptions, Result, RowSink, Value, write_columns,
};
use tokio::runtime::Handle;
use tokio::sync::mpsc::{Receiver, Sender, channel};
use tokio::time::timeout;

use super::api::App;
use super::limits::{Kind, User};
use super::request::Ready;
use super::route::{Reply, Step};
use crate::mcp::StopOnDrop;

/// The bytes that go to the client together.
const PART: usize = 32 << 10;
/// The export ends when the client takes nothing in this time.
const IDLE: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 30 });
/// The export keeps its snapshot, and so the old pages, for this time at most.
const TIME: Duration = Duration::from_secs(600);
/// There can be three rows in the memory: one here and two on their way.
const MAX_ROW: usize = 8 << 20;
/// How often a waiting export looks if its client is still there.
const LOOK: Duration = Duration::from_millis(100);

/// The lines that are not at the client yet. The query stops when nobody has this any more.
pub struct Lines {
    pub parts: Receiver<Step<Bytes>>,
    /// The first part. It was the sign that the query works.
    pub first: Option<Bytes>,
    _stop: StopOnDrop,
}

/// Makes lines from the rows and waits for the client.
struct Sink {
    columns: Vec<Column>,
    text: String,
    rows: u64,
    is_started: bool,
    /// The client took nothing for too long, or it is gone.
    is_broken: bool,
    parts: Sender<Step<Bytes>>,
    runtime: Handle,
    /// Whether the user still has the rights from the start.
    has_rights: Box<dyn Fn() -> bool + Send>,
}

impl Sink {
    /// The user can lose a right during the export, so there is a look before each part.
    fn send(&mut self) -> Result<()> {
        if !(self.has_rights)() {
            return Err(other_rights());
        }
        self.pass()
    }

    fn pass(&mut self) -> Result<()> {
        let part = Bytes::from(std::mem::take(&mut self.text));
        self.is_started = true;
        // The clock needs the runtime from the start, so this is inside of `async`.
        let sent = self.runtime.block_on(async { timeout(IDLE, self.parts.send(Ok(part))).await });
        if matches!(sent, Ok(Ok(()))) {
            return Ok(());
        }
        self.is_broken = true;
        Err(InputError::new("the client does not take the rows").code(ErrorCode::Canceled).into())
    }
}

fn other_rights() -> Error {
    let error = InputError::new("the rights of this user changed during the export");
    error.code(ErrorCode::NotAllowed).into()
}

impl RowSink for Sink {
    fn columns(&mut self, columns: &[Column]) -> Result<()> {
        self.columns = columns.to_vec();
        self.text.push('{');
        write_columns(columns, &mut self.text);
        self.text.push_str("}\n");
        Ok(())
    }

    fn row(&mut self, row: Vec<Value<'static>>) -> Result<()> {
        let start = self.text.len();
        for (value, column) in row.iter().zip(&self.columns) {
            self.text.push(if self.text.len() == start { '[' } else { ',' });
            value.write_exact_json(&column.ty, &mut self.text);
            if self.text.len() - start > MAX_ROW {
                self.text.truncate(start);
                let error = InputError::new("a row is larger than 8 MiB");
                return Err(error.code(ErrorCode::QueryTooLarge).into());
            }
        }
        self.text.push_str("]\n");
        self.rows += 1;
        if self.text.len() < PART { Ok(()) } else { self.send() }
    }
}

impl App {
    /// Answers when the first part is there, so an error before it has its own status.
    pub(super) async fn export(self: Arc<Self>, ready: Ready, user: &User) -> Step<Reply> {
        let Ready { body, held, client, .. } = ready;
        let Some(client) = client else { return Err(Reply::crashed()) };
        let export = self.limits.take(user, Kind::Exports, 1).await.ok_or_else(Reply::busy)?;
        let (sender, mut parts) = channel(1);
        let cancel = Arc::<AtomicBool>::default();
        let stop = StopOnDrop(Arc::clone(&cancel));
        let is_gone = Arc::clone(&client.cancel);
        let sink = Sink {
            columns: Vec::new(),
            text: String::new(),
            rows: 0,
            is_started: false,
            is_broken: false,
            parts: sender,
            runtime: Handle::current(),
            has_rights: {
                let (app, user) = (Arc::clone(&self), client.token.clone());
                Box::new(move || user.as_ref().is_some_and(|user| app.has_rights(user)))
            },
        };
        let app = Arc::clone(&self);
        let job = move || {
            let _held = (held, export);
            // The patterns of a role need time to build, and this time is a part of the limit.
            let start = Instant::now();
            match app.asked(&body, &client, None) {
                Ok((view, text, options)) => {
                    let options = QueryOptions {
                        cancel: Some(cancel),
                        max_rows: usize::MAX,
                        max_memory: app.limits.query_memory / 2,
                        timeout: Some(TIME),
                        started: Some(start),
                        ..options
                    };
                    app.write_lines(sink, |sink| view.query_into(&text, &options, sink).map(drop));
                }
                Err(reply) => drop(sink.parts.blocking_send(Err(reply))),
            }
        };
        let pool = self.limits.pool.clone();
        tokio::spawn(async move { pool.run(job).await });
        let first = loop {
            match timeout(LOOK, parts.recv()).await {
                Ok(first) => break first.unwrap_or_else(|| Err(Reply::crashed()))?,
                Err(_) if is_gone.load(Ordering::Relaxed) => return Err(Reply::busy()),
                Err(_) => {}
            }
        };
        let mut reply = Reply::new(StatusCode::OK, "", "");
        reply.kind = HeaderValue::from_static("application/x-ndjson");
        reply.extra.lines = Some(Lines { parts, first: Some(first), _stop: stop });
        Ok(reply)
    }

    fn write_lines(&self, mut sink: Sink, run: impl FnOnce(&mut Sink) -> Result<()>) {
        let mut result = run(&mut sink);
        if !(sink.has_rights)() {
            // The rows that wait here do not go out any more.
            sink.text.clear();
            result = Err(other_rights());
        }
        let result = result.map_err(|error| self.failed(error));
        match result {
            Ok(()) => {
                sink.text.push_str(&format!("{{\"end\":true,\"rows\":{}}}\n", sink.rows));
            }
            Err(reply) if !sink.is_started => {
                let _ = sink.parts.blocking_send(Err(reply));
                return;
            }
            Err(reply) => {
                // The status is at the client already.
                let problem = reply.extra.problem.as_ref().map(|problem| problem.json(false));
                sink.text.push_str(&problem.unwrap_or_default());
                sink.text.push('\n');
            }
        }
        if !sink.is_broken {
            // When the client is gone now, nobody needs the last line.
            let _ = sink.pass();
        }
    }
}
