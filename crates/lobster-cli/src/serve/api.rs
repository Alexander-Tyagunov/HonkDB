//! The requests: who can make them, what they do, and what the client gets.

use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Body, Bytes, Incoming};
use hyper::header::{self, HeaderValue};
use hyper::http::request::Parts;
use hyper::{Request, Response, StatusCode};
use lobster_core::{Access, Database, Error, MAX_FILE, QueryOptions, StoreError, Timestamp, Zone};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::{StreamableHttpServerConfig, StreamableHttpService};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use tokio::sync::{OwnedSemaphorePermit, watch};

use super::State;
use super::held::Held;
use super::limits::{self, Limits, MAX_REQUEST, MAX_RESPONSE};
use super::metrics::Metrics;
use super::place::{self, Disk};
use super::route::{Reply, Route, Step};
use crate::changes::Author;
use crate::changes::Changes;
use crate::files::{Address, disposition};
use crate::history;
use crate::mcp::{Client, StopOnDrop};
use crate::token::{Role, Token, Tokens};
use crate::{describe, error_json, log, mcp};

const DEFAULT_ROWS: usize = 1000;
const MAX_ROWS: usize = 100_000;
/// The time for the body of a request.
const BODY_TIME: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 30 });
/// The time for the body of a request with a file.
const FILE_TIME: Duration = Duration::from_secs(120);
const TOOL_ERROR: &[u8] = b"\"isError\":true";

pub struct App {
    pub(super) db: Database,
    path: PathBuf,
    pub(super) disk: Disk,
    tokens: Tokens,
    pub limits: Limits,
    pub(super) metrics: Metrics,
    backup_dir: Option<PathBuf>,
    mcp: StreamableHttpService<mcp::Server, LocalSessionManager>,
    pub state: watch::Sender<State>,
    /// The result of the last look at the disk. It is one independent value, so the order of
    /// other memory does not matter.
    pub is_ready: AtomicBool,
}

impl App {
    pub fn new(
        db: Database,
        path: PathBuf,
        tokens: Tokens,
        limits: Limits,
        backup_dir: Option<PathBuf>,
    ) -> Self {
        let mut disk = Disk::new(path.clone());
        if let Some(bytes) = limits.disk_reserve {
            disk.reserve = bytes;
        }
        let server = mcp::Server {
            db: db.clone(),
            allow_writes: false,
            access: None,
            max_memory: limits.query_memory,
            max_time: limits.query_time,
            disk: disk.clone(),
            pool: limits.pool.clone(),
        };
        // Each request has a token, which a browser on another page does not add. Thus the name of
        // the host is not a protection here. `check_and_run` refuses all requests with an origin.
        let config = StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true)
            .with_sse_keep_alive(None)
            .with_max_request_body_bytes(MAX_REQUEST)
            .disable_allowed_hosts();
        let mcp = StreamableHttpService::new(move || Ok(server.clone()), Arc::default(), config);
        let metrics = Metrics::default();
        if let Some(at) = backup_dir.as_deref().and_then(|dir| newest_backup(dir, &path)) {
            metrics.backup_done(at);
        }
        let state = watch::Sender::new(State::Running);
        let is_ready = AtomicBool::new(true);
        Self { db, path, disk, tokens, limits, metrics, backup_dir, mcp, state, is_ready }
    }

    pub fn can_read(&self) -> bool {
        self.db.read().is_ok()
    }

    fn failed(&self, error: &Error) -> Reply {
        match error {
            Error::Input(input) => {
                Reply::new(StatusCode::BAD_REQUEST, "application/json", error_json(input))
            }
            // The text can name files and pages, which are for the owner and not for the client.
            error => {
                log::error(&error.to_string());
                self.stop_after_failed_sync();
                if let Some(message) = place::full_disk(error) {
                    return Reply::error(StatusCode::INSUFFICIENT_STORAGE, message);
                }
                Reply::error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "the server cannot use its file, see its log",
                )
            }
        }
    }

    pub(super) fn stop_after_failed_sync(&self) {
        if matches!(self.db.write(), Err(Error::Store(StoreError::CommitUnknown))) {
            self.state.send_replace(State::Failed);
        }
    }

    fn allow(&self, parts: &Parts, needed: Role) -> Step<Token> {
        let value = parts.headers.get(header::AUTHORIZATION).and_then(|value| value.to_str().ok());
        let secret = value.and_then(|value| {
            let (scheme, secret) = value.split_once(' ')?;
            scheme.eq_ignore_ascii_case("bearer").then_some(secret.trim())
        });
        let found = secret.and_then(|secret| {
            self.tokens.find(secret).unwrap_or_else(|error| {
                log::error(&format!("{error:#}"));
                None
            })
        });
        let Some(token) = found else {
            let message = "send a valid token: Authorization: Bearer lob_...";
            return Err(Reply::error(StatusCode::UNAUTHORIZED, message));
        };
        if token.role < needed {
            let message = format!("this needs a token with the role {needed:?}").to_lowercase();
            return Err(Reply::error(StatusCode::FORBIDDEN, &message));
        }
        Ok(token)
    }

    /// Reads the body, and reserves its place in the memory.
    async fn read_body(&self, route: Route, body: Incoming) -> Step<(Bytes, OwnedSemaphorePermit)> {
        // Without this check, a client without a token could take the memory for all requests.
        let has_body = matches!(
            route,
            Route::Query | Route::Write | Route::History | Route::PutFile | Route::Mcp
        );
        if !has_body && !body.is_end_stream() {
            let message = "this request has no body";
            return Err(Reply::error(StatusCode::PAYLOAD_TOO_LARGE, message));
        }
        let is_file = route == Route::PutFile;
        let max = if is_file { MAX_FILE } else { MAX_REQUEST };
        let too_large = || {
            let message = format!("a request can have {} MiB", max >> 20);
            Reply::error(StatusCode::PAYLOAD_TOO_LARGE, &message)
        };
        let size = body.size_hint();
        if size.lower() > max as u64 {
            return Err(too_large());
        }
        // Without a length in the head, reserve the maximum.
        let most = size.upper().map_or(max, |n| n.min(max as u64) as usize);
        let (held, time) = if is_file {
            (limits::place(&self.limits.files).await, FILE_TIME)
        } else {
            (self.limits.request(most).await, BODY_TIME)
        };
        let held = held.ok_or_else(Reply::busy)?;
        let read = tokio::time::timeout(time, Limited::new(body, most).collect()).await;
        let read = read.map_err(|_| {
            Reply::error(StatusCode::REQUEST_TIMEOUT, "the request did not arrive in time")
        })?;
        Ok((read.map_err(|_| too_large())?.to_bytes(), held))
    }

    /// Runs a function that waits for the disk or uses a processor for long. `held` is free when
    /// the function ends, also when the client is gone.
    async fn blocking(
        self: &Arc<Self>,
        held: impl Send + 'static,
        work: impl FnOnce(&Self) -> Step<Reply> + Send + 'static,
    ) -> Step<Reply> {
        let app = Arc::clone(self);
        let task = tokio::task::spawn_blocking(move || {
            let _held = held;
            work(&app)
        });
        task.await.unwrap_or_else(|_| Err(Reply::crashed()))
    }

    async fn run(
        self: Arc<Self>,
        route: Route,
        parts: Parts,
        (body, held): (Bytes, OwnedSemaphorePermit),
    ) -> Step<Reply> {
        match route {
            Route::Health => Ok(Reply::text("ok\n")),
            Route::Ready => {
                let is_running = *self.state.borrow() == State::Running;
                let is_ready = is_running && self.is_ready.load(Ordering::Relaxed);
                if is_ready { Ok(Reply::text("ok\n")) } else { Err(Reply::busy()) }
            }
            Route::Metrics => {
                self.blocking(held, |app| {
                    let space = place::free_space(&app.path);
                    Ok(Reply::text(app.metrics.text(&app.db.usage(), space)))
                })
                .await
            }
            Route::Describe => {
                let access = access(&parts)?;
                self.blocking(held, move |app| {
                    let text = app
                        .db
                        .read_as(access.as_ref())
                        .and_then(|snapshot| describe::text(&snapshot));
                    text.map(Reply::text).map_err(|error| app.failed(&error))
                })
                .await
            }
            Route::Query => {
                let place = limits::place(&self.limits.queries).await.ok_or_else(Reply::busy)?;
                let app = Arc::clone(&self);
                let client = parts.extensions.get::<Client>().cloned();
                let client = client.ok_or_else(Reply::crashed)?;
                let query = move || {
                    let _held = (held, place);
                    app.query(&body, &client)
                };
                self.limits.pool.run(query).await.unwrap_or_else(|| Err(Reply::crashed()))
            }
            Route::Write => {
                let place = limits::place(&self.limits.writes).await.ok_or_else(Reply::busy)?;
                let author = parts.extensions.get::<Client>().map(|client| client.author.clone());
                let author = author.ok_or_else(Reply::crashed)?;
                self.blocking((held, place), move |app| {
                    let changes: Changes = parse(&body)?;
                    if !changes.only_remove()
                        && let Some(reason) = app.disk.refusal(&app.db, body.len())
                    {
                        return Err(Reply::error(StatusCode::INSUFFICIENT_STORAGE, reason));
                    }
                    changes
                        .save(&app.db, author)
                        .map(Reply::json)
                        .map_err(|error| app.failed(&error))
                })
                .await
            }
            Route::History => {
                let place = limits::place(&self.limits.queries).await.ok_or_else(Reply::busy)?;
                let access = access(&parts)?;
                self.blocking((held, place), move |app| {
                    let request: history::Request = parse(&body)?;
                    let answer = app
                        .db
                        .read_as(access.as_ref())
                        .and_then(|snapshot| request.answer(&snapshot));
                    answer.map(Reply::json).map_err(|error| app.failed(&error))
                })
                .await
            }
            Route::Backup => {
                let Ok(place) = Arc::clone(&self.limits.backups).try_acquire_owned() else {
                    return Err(Reply::error(StatusCode::CONFLICT, "a backup runs already"));
                };
                self.blocking((held, place), Self::backup).await
            }
            Route::GetFile => {
                let file_place = limits::place(&self.limits.files).await;
                let file_place = file_place.ok_or_else(Reply::busy)?;
                let place = limits::place(&self.limits.queries).await.ok_or_else(Reply::busy)?;
                let access = access(&parts)?;
                self.blocking((held, place), move |app| {
                    let address = Address::parse(parts.uri.query().unwrap_or_default());
                    let file = address
                        .and_then(|address| address.place.read(&app.db.read_as(access.as_ref())?));
                    let (file, content) = file.map_err(|error| app.failed(&error))?;
                    let name = HeaderValue::try_from(disposition(file.name()));
                    let name = name.map_err(|_| Reply::crashed())?;
                    // The type comes from the person who wrote the file, so a browser does not get it.
                    let mut reply = Reply::new(StatusCode::OK, "application/octet-stream", content);
                    reply.file = Some(Box::new((name, file_place)));
                    Ok(reply)
                })
                .await
            }
            Route::PutFile => {
                let place = limits::place(&self.limits.queries).await.ok_or_else(Reply::busy)?;
                let author = parts.extensions.get::<Client>().map(|client| client.author.clone());
                let author = author.ok_or_else(Reply::crashed)?;
                self.blocking((held, place), move |app| {
                    if let Some(reason) = app.disk.refusal(&app.db, app.limits.new_file_bytes()) {
                        return Err(Reply::error(StatusCode::INSUFFICIENT_STORAGE, reason));
                    }
                    let address = Address::parse(parts.uri.query().unwrap_or_default());
                    let change = address.and_then(|address| {
                        let file = address.file(&body)?;
                        drop(body);
                        address.place.save(&app.db, file, author)
                    });
                    let change = change.map_err(|error| app.failed(&error))?;
                    let answer = serde_json::json!({ "committed": true, "change": change });
                    Ok(Reply::json(answer.to_string()))
                })
                .await
            }
            Route::Mcp => {
                let _place = limits::place(&self.limits.queries).await.ok_or_else(Reply::busy)?;
                let reply = self.mcp(Request::from_parts(parts, Full::new(body))).await;
                // The library makes a text of each error, so look at the store itself. That waits
                // for the current commit.
                if reply.body.windows(TOOL_ERROR.len()).any(|part| part == TOOL_ERROR) {
                    let app = Arc::clone(&self);
                    let check = tokio::task::spawn_blocking(move || app.stop_after_failed_sync());
                    let _ = check.await;
                }
                Ok(reply)
            }
        }
    }

    async fn mcp(&self, request: Request<Full<Bytes>>) -> Reply {
        let (parts, answer) = self.mcp.handle(request).await.into_parts();
        let Ok(answer) = answer.collect().await;
        let kind = parts.headers.get(header::CONTENT_TYPE).cloned();
        Reply {
            status: parts.status,
            kind: kind.unwrap_or(HeaderValue::from_static("text/plain")),
            body: answer.to_bytes(),
            file: None,
        }
    }

    fn query(&self, body: &[u8], client: &Client) -> Step<Reply> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            query: String,
            max_rows: Option<usize>,
            zone: Option<String>,
            #[serde(default)]
            params: serde_json::Map<String, serde_json::Value>,
        }
        let args: Args = parse(body)?;
        let zone = args.zone.map(|name| Zone::find(&name)).transpose();
        let zone = zone.map_err(|error| self.failed(&error.into()))?;
        let access = client.author.access.as_ref();
        let view = self.db.read_as(access).map_err(|error| self.failed(&error))?;
        let params = mcp::params(&args.params, zone, &view);
        let options = QueryOptions {
            zone,
            params: params.map_err(|error| self.failed(&error))?,
            cancel: Some(Arc::clone(&client.cancel)),
            max_rows: args.max_rows.unwrap_or(DEFAULT_ROWS).min(MAX_ROWS),
            max_memory: self.limits.query_memory,
            timeout: Some(self.limits.query_time),
            can_read_history: client.role >= Role::Write,
        };
        let result = view.query(&args.query, &options);
        let result = result.map_err(|error| self.failed(&error))?;
        result.into_json_within(MAX_RESPONSE).map(Reply::json).ok_or_else(|| {
            let message = "the result is larger than 16 MiB: select fewer fields or rows";
            Reply::error(StatusCode::BAD_REQUEST, message)
        })
    }

    /// The server makes the name, so a client cannot choose a place on the disk.
    fn backup(&self) -> Step<Reply> {
        let Some(dir) = &self.backup_dir else {
            let message = "the server has no directory for backups, start it with --backup-dir";
            return Err(Reply::error(StatusCode::CONFLICT, message));
        };
        // When the database is on the same disk, a full one would also stop its commits.
        let needed = self.db.usage().bytes / 4 * 5;
        if place::free_space(dir).is_some_and(|free| free < needed) {
            let message = "the disk has not enough free space for a backup";
            return Err(Reply::error(StatusCode::INSUFFICIENT_STORAGE, message));
        }
        let time = Timestamp::now().to_string();
        let time: String = time.chars().filter(char::is_ascii_alphanumeric).collect();
        let name = format!("{}-{time}.lobster", stem(&self.path));
        let report = self.db.backup(dir.join(&name)).map_err(|error| self.failed(&error))?;
        self.metrics.backup_done(SystemTime::now());
        let answer = serde_json::json!({ "file": name, "records": report.records });
        Ok(Reply::json(answer.to_string()))
    }
}

/// The role that limits the client. Without a client there is no answer, so nobody gets all of the
/// data by mistake.
fn access(parts: &Parts) -> Step<Option<Access>> {
    let client = parts.extensions.get::<Client>().ok_or_else(Reply::crashed)?;
    Ok(client.author.access.clone())
}

fn parse<T: DeserializeOwned>(body: &[u8]) -> Step<T> {
    serde_json::from_slice(body).map_err(|error| {
        Reply::error(StatusCode::BAD_REQUEST, &format!("the request is not valid: {error}"))
    })
}

fn stem(path: &Path) -> String {
    path.file_stem().map_or_else(|| "database".into(), |name| name.to_string_lossy().into_owned())
}

fn newest_backup(dir: &Path, db: &Path) -> Option<SystemTime> {
    let start = format!("{}-", stem(db));
    let files = std::fs::read_dir(dir).ok()?.filter_map(Result::ok);
    let ours = files.filter(|file| {
        let name = file.file_name();
        let name = name.to_string_lossy();
        // A backup that is not complete has another end.
        name.starts_with(&start) && name.ends_with(".lobster")
    });
    ours.filter_map(|file| file.metadata().ok()?.modified().ok()).max()
}

/// Checks and runs one request, and writes one line to the log.
pub async fn answer(app: Arc<App>, from: IpAddr, request: Request<Incoming>) -> Response<Held> {
    let start = Instant::now();
    let route = Route::find(request.method(), request.uri().path());
    let mut user = None;
    let reply = match route {
        Some(route) => check_and_run(&app, route, request, &mut user).await,
        None => Err(Reply::error(StatusCode::NOT_FOUND, "there is nothing at this address")),
    };
    let mut reply = reply.unwrap_or_else(|reply| reply);
    let bytes = reply.body.len();
    let (name_of_file, mut held) = match reply.file.take().map(|file| *file) {
        Some((name, place)) => (Some(name), Some(place)),
        None => (None, app.limits.response(bytes).await),
    };
    if held.is_none() {
        reply = Reply::busy();
        held = app.limits.response(reply.body.len()).await;
    }
    let name = route.map_or("other", |route| route.rules().0);
    let time = start.elapsed();
    app.metrics.add(name, reply.status.as_u16(), time);
    // The log has no text that the client chose.
    log::line(&serde_json::json!({
        "time": Timestamp::now().to_string(),
        "from": from.to_canonical().to_string(),
        "route": name,
        "status": reply.status.as_u16(),
        "ms": (time.as_secs_f64() * 1e5).round() / 100.0,
        "token": user,
        "bytes": reply.body.len(),
    }));
    let mut response = Response::new(Held::new(reply.body, held));
    *response.status_mut() = reply.status;
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, reply.kind);
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    if let Some(name) = name_of_file {
        headers.insert(header::CONTENT_DISPOSITION, name);
        let policy = HeaderValue::from_static("default-src 'none'; sandbox");
        headers.insert(header::CONTENT_SECURITY_POLICY, policy);
    }
    if reply.status == StatusCode::UNAUTHORIZED {
        headers.insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
    }
    if reply.status == StatusCode::SERVICE_UNAVAILABLE {
        headers.insert(header::RETRY_AFTER, HeaderValue::from_static("5"));
    }
    response
}

async fn check_and_run(
    app: &Arc<App>,
    route: Route,
    request: Request<Incoming>,
    user: &mut Option<String>,
) -> Step<Reply> {
    let (_, method, role) = route.rules();
    if request.method() != method {
        return Err(Reply::error(StatusCode::METHOD_NOT_ALLOWED, &format!("use {method}")));
    }
    // Only a browser sends an origin. No page of a browser has a reason to be here.
    if request.headers().contains_key(header::ORIGIN) {
        return Err(Reply::error(StatusCode::FORBIDDEN, "a web page cannot use this server"));
    }
    let (mut parts, body) = request.into_parts();
    // The library drops this function when the client goes away.
    let cancel = Arc::<AtomicBool>::default();
    let _stop = StopOnDrop(Arc::clone(&cancel));
    if let Some(role) = role {
        let token = app.allow(&parts, role)?;
        let is_owner = token.role == Role::Admin;
        let author = Author { name: token.name.clone(), is_owner, access: token.access() };
        parts.extensions.insert(Client { author, role: token.role, cancel });
        *user = Some(token.name);
    }
    let body = app.read_body(route, body).await?;
    // A client that goes away must not stop a request halfway: its place would be free too early.
    let task = tokio::spawn(Arc::clone(app).run(route, parts, body));
    task.await.unwrap_or_else(|_| Err(Reply::crashed()))
}
