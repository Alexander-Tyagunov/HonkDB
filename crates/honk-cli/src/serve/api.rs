//! What each address of the server does.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use aws_lc_rs::hmac;
use aws_lc_rs::rand::SystemRandom;
use honk_core::{
    Database, Error, ErrorCode, Known, QueryOptions, RequestKey, Sight, Snapshot, Timestamp, Zone,
};
use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::header::{self, HeaderValue};
use hyper::http::request::Parts;
use hyper::{Request, StatusCode};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::{StreamableHttpServerConfig, StreamableHttpService};
use serde::Deserialize;
use tokio::sync::{Semaphore, watch};

use super::State;
use super::backups::Backups;
use super::clock::Clock;
use super::confirm::Values;
use super::errors::{self, Code, Problem, parse};
use super::guard::{Hosts, Logins};
use super::limits::{Kind, Limits, MAX_RESPONSE, Meanings, Turn};
use super::load;
use super::metrics::Metrics;
use super::people::JOINS;
use super::pictures::Room;
use super::place::{self, Disk};
use super::repeat;
use super::request::{Ready, random_id};
use super::route::{Memory, Reply, Route, Step};
use super::rules;
use super::schema;
use crate::changes::{Changes, Once};
use crate::files::{self, disposition};
use crate::history;
use crate::lines::{Stop, Unread};
use crate::mcp::Client;
use crate::mcp::docs::WebAddress;
use crate::users::{self, Role, Signed, Users};
use crate::values::Form;
use crate::{describe, log, mcp, notes, owner, pattern};

const DEFAULT_ROWS: usize = 1000;
/// The most time for the rules of a backup. Only slow patterns on many records need so much.
const BACKUP_RULES: Duration = Duration::from_secs(30 * 60);
pub(super) const MAX_ROWS: usize = 100_000;
/// The memory for the answer to an agent. A tool gives about 40,000 bytes, and each quote needs two in
/// the message. A longer answer, such as an error with a long `id`, takes its memory at the end.
const AGENT_ANSWER: usize = 256 << 10;
const TOOL_ERROR: &[u8] = b"\"isError\":true";

pub struct App {
    pub(super) db: Database,
    path: PathBuf,
    pub(super) disk: Disk,
    pub(super) users: Users,
    pub(super) logins: Logins,
    /// The places for clients that nobody knows yet.
    pub(super) joins: Arc<Semaphore>,
    pub(super) values: Values,
    pub hosts: Hosts,
    /// Another one after each start.
    pub(super) instance: String,
    /// Makes the sign of a change, and the version of the schema for a role. It is never in a file.
    state_key: Option<hmac::Key>,
    pub limits: Limits,
    pub(super) metrics: Metrics,
    backups: Option<Backups>,
    mcp: StreamableHttpService<mcp::Server, LocalSessionManager>,
    pub state: watch::Sender<State>,
    /// The result of the last look at the disk. It is one independent value, so the order of
    /// other memory does not matter.
    pub is_ready: AtomicBool,
    /// Long changes stop when this is `true`.
    pub is_stopping: Arc<AtomicBool>,
    pub(super) clock: Clock,
    #[cfg(unix)]
    pub(super) views: Option<super::views::Board>,
}

impl App {
    pub fn new(
        db: Database,
        path: PathBuf,
        users: Users,
        limits: Limits,
        backups: Option<Backups>,
        web: Option<WebAddress>,
    ) -> Self {
        let mut disk = Disk::new(path.clone());
        if let Some(bytes) = limits.disk_reserve {
            disk.reserve = bytes;
        }
        let server = mcp::Server {
            db: db.clone(),
            allow_writes: false,
            sight: Sight::ALL,
            web,
            max_memory: limits.query_memory,
            schema_memory: limits.schema_memory,
            max_time: limits.query_time,
            disk: disk.clone(),
            pool: limits.pool.clone(),
            quota: mcp::Quota::new(mcp::MAX_WAITING),
            schema_turn: Turn::default(),
            meanings: Meanings::default(),
            unread: Unread::default(),
            stop: Stop::default(),
        };
        // `check_and_run` looks at the host and refuses all requests with an origin.
        let config = StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true)
            .with_sse_keep_alive(None)
            .with_max_request_body_bytes(mcp::MAX_REST)
            .disable_allowed_hosts();
        let mcp = StreamableHttpService::new(move || Ok(server.clone()), Arc::default(), config);
        let metrics = Metrics::default();
        if let Some(at) = backups.as_ref().and_then(|backups| backups.newest(&stem(&path))) {
            metrics.backup_done(at);
        }
        let state = watch::Sender::new(State::Running);
        let is_ready = AtomicBool::new(true);
        Self {
            db,
            path,
            disk,
            users,
            logins: Logins::default(),
            joins: Arc::new(Semaphore::new(JOINS)),
            values: Values::default(),
            hosts: Hosts::default(),
            instance: random_id(),
            state_key: hmac::Key::generate(hmac::HMAC_SHA256, &SystemRandom::new()).ok(),
            limits,
            metrics,
            backups,
            mcp,
            state,
            is_ready,
            is_stopping: Arc::default(),
            clock: Clock::default(),
            #[cfg(unix)]
            views: None,
        }
    }

    /// Says if a user still has its key and the rights from the start of its request.
    pub(super) fn has_rights(&self, user: &Signed) -> bool {
        self.users.has(user).unwrap_or_else(|error| {
            log::error(&format!("{error:#}"));
            false
        })
    }

    pub fn can_read(&self) -> bool {
        self.db.read().is_ok()
    }

    pub(super) fn failed(&self, error: Error) -> Reply {
        let is_stopping = self.is_stopping.load(Ordering::Relaxed);
        match error {
            // The client did not cancel it, and it can try again after the start.
            Error::Input(input) if input.code == ErrorCode::Canceled && is_stopping => {
                Reply::busy()
            }
            Error::Input(input) => Reply::problem(Problem::of(input)),
            // The text can name files and pages, which are for the owner and not for the client.
            error => {
                log::error(&error.to_string());
                // When the outcome is unknown, no answer can say that nothing was saved.
                let is_unknown = self.stop_after_failed_sync();
                match place::full_disk(&error) {
                    Some(message) if !is_unknown => Reply::error(Code::DISK_FULL, message),
                    _ => {
                        Reply::error(Code::INTERNAL, "the server cannot use its file, see its log")
                    }
                }
            }
        }
    }

    /// As [`Self::failed`], but the owner also learns that a damaged file stopped the write.
    fn failed_write(&self, error: Error, is_owner: bool) -> Reply {
        let damage = owner::damaged(&error).filter(|_| is_owner);
        let reply = self.failed(error);
        match damage {
            Some(text) => Reply::error(Code::INTERNAL, &text).hint(owner::DAMAGE_HELP),
            None => reply,
        }
    }

    /// Returns `true` when the file knows the key of a write. Such a write needs no place on the
    /// disk. The write looks again in its own transaction.
    pub(super) fn is_known(&self, key: Option<&RequestKey>) -> Step<bool> {
        let Some(key) = key else { return Ok(false) };
        let known = self.db.read().and_then(|view| view.known(key, self.clock.now()));
        Ok(known.map_err(|error| self.failed(error))? != Known::New)
    }

    /// Returns `true` when the outcome of a commit is unknown. The server then stops.
    pub(super) fn stop_after_failed_sync(&self) -> bool {
        let is_unknown = place::is_unknown(&self.db);
        if is_unknown {
            self.state.send_replace(State::Failed);
        }
        is_unknown
    }

    /// Runs a function that waits for the disk or uses a processor for long. `held` is free when
    /// the function ends, also when the client is gone.
    pub(super) async fn blocking(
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

    /// Answers a request that passed all checks.
    pub async fn run(self: Arc<Self>, route: Route, ready: Ready) -> Step<Reply> {
        if let (Route::Export, Some(user)) = (route, ready.user.clone()) {
            return self.export(ready, &user).await;
        }
        #[cfg(unix)]
        if route == Route::ChangeViews {
            return self.change_views(ready).await;
        }
        let Ready { parts, body, held, file, load: lines, user, client, key, gone } = ready;
        match route {
            Route::Health => return Ok(Reply::text("ok\n")),
            Route::Ready => {
                let is_running = *self.state.borrow() == State::Running;
                let is_ready = is_running && self.is_ready.load(Ordering::Relaxed);
                return if is_ready { Ok(Reply::text("ok\n")) } else { Err(Reply::busy()) };
            }
            _ => {}
        }
        // Without a client there is no answer, so nobody gets all of the data by mistake.
        let (Some(user), Some(client)) = (user, client) else { return Err(Reply::crashed()) };
        let take = async |kind| self.limits.take(&user, kind, 1).await.ok_or_else(Reply::busy);
        let sight = client.author.sight.clone();
        match route {
            #[cfg(unix)]
            Route::Views => self.list_views(&client).await,
            #[cfg(unix)]
            Route::ChangeViews => Err(Reply::crashed()),
            Route::Health | Route::Ready | Route::Export | Route::Join => Err(Reply::crashed()),
            Route::Sign => self.sign_value(&client),
            Route::Renew => self.renew(&parts, &client, body).await,
            Route::Users => self.users().await,
            Route::ChangeUsers => self.change_users(&parts, &client, body).await,
            Route::Info => Ok(self.info(&client)),
            Route::Metrics => {
                self.blocking((), |app| {
                    let space = place::free_space(&app.path);
                    Ok(Reply::text(app.metrics.text(&app.db.usage(), space)))
                })
                .await
            }
            Route::Describe => {
                let is_owner = client.author.is_owner;
                self.blocking(take(Kind::Queries).await?, move |app| {
                    let text = app
                        .db
                        .read_for(&sight)
                        .and_then(|snapshot| describe::text(&snapshot, is_owner));
                    text.map(Reply::text).map_err(|error| app.failed(error))
                })
                .await
            }
            Route::Schema => {
                self.blocking(take(Kind::Queries).await?, move |app| {
                    let view = app.db.read_for(&sight);
                    let key = app.state_key.as_ref();
                    let text = view.and_then(|view| schema::text(&view, &client, key));
                    let text = text.map_err(|error| app.failed(error))?;
                    if text.len() > MAX_RESPONSE {
                        let message = "the schema is larger than 16 MiB";
                        return Err(Reply::error(Code::RESULT_TOO_LARGE, message));
                    }
                    Ok(Reply::json(text))
                })
                .await
            }
            Route::Rules => {
                self.blocking(take(Kind::Queries).await?, move |app| {
                    let view = app.db.read_for(&sight);
                    let text = view.and_then(|view| rules::text(&view, &client));
                    text.map(Reply::json).map_err(|error| app.failed(error))
                })
                .await
            }
            Route::Query => {
                let place = take(Kind::Queries).await?;
                let app = Arc::clone(&self);
                let query = move || {
                    let _held = (held, place);
                    app.query(&body, &client)
                };
                self.limits.pool.run(query).await.unwrap_or_else(|| Err(Reply::crashed()))
            }
            Route::Pattern => {
                let place = take(Kind::Queries).await?;
                let app = Arc::clone(&self);
                let work = move || {
                    let _held = (held, place);
                    app.pattern(&body, &client)
                };
                self.limits.pool.run(work).await.unwrap_or_else(|| Err(Reply::crashed()))
            }
            Route::Recall => {
                let place = take(Kind::Queries).await?;
                let app = Arc::clone(&self);
                let recall = move || {
                    let _held = (held, place);
                    let request: notes::Request = parse(&body)?;
                    let found = app.db.read_for(&sight).and_then(|view| request.find(&view));
                    let found = found.map_err(|error| app.failed(error))?;
                    Ok(Reply::json(notes::answer(&found, Form::EXACT)))
                };
                self.limits.pool.run(recall).await.unwrap_or_else(|| Err(Reply::crashed()))
            }
            Route::Content => {
                let place = take(Kind::Queries).await?;
                let app = Arc::clone(&self);
                let read = move || {
                    let _held = (held, place);
                    let ask: honk_content::Ask = parse(&body)?;
                    let options = QueryOptions {
                        cancel: Some(Arc::clone(&client.cancel)),
                        max_memory: app.limits.query_memory,
                        timeout: Some(app.limits.query_time),
                        ..QueryOptions::default()
                    };
                    let found = app
                        .db
                        .read_for(&sight)
                        .and_then(|view| honk_content::answer(&view, &ask, MAX_RESPONSE, &options));
                    Ok(Reply::json(found.map_err(|error| app.failed(error))?.to_string()))
                };
                self.limits.pool.run(read).await.unwrap_or_else(|| Err(Reply::crashed()))
            }
            Route::Write => {
                let is_signed = self.is_signed(&parts, &client, &body)?;
                let place = take(Kind::Writes).await?;
                self.blocking(place, move |app| {
                    let mut client = client;
                    client.author.can_set_rules = is_signed;
                    let changes = parse::<Changes>(&body)?.with_text(body.clone());
                    let mut changes = changes.with_memory(app.limits.schema_memory);
                    let key = key.map(|key| key.of(route, &body));
                    // A repeated write changes nothing, so it gets its answer whatever happened since.
                    let is_known = app.is_known(key.as_ref())?;
                    if !is_known {
                        app.check_roles(&changes, &client)?;
                    }
                    if !changes.only_remove()
                        && !is_known
                        && let Some(reason) = app.disk.refusal(&app.db, body.len())
                    {
                        return Err(Reply::error(Code::DISK_FULL, reason));
                    }
                    let _turn = match changes.needs_turn() {
                        true => Some(client.schema_turn.wait().ok_or_else(Reply::busy)?),
                        false => None,
                    };
                    let is_owner = client.author.is_owner;
                    let needs = changes.needs_vectors(&app.db, &client.author);
                    if needs.map_err(|error| app.failed_write(error, is_owner))? {
                        let _place = client.meanings.wait().ok_or_else(Reply::busy)?;
                        let added = changes.add_vectors(&client.author);
                        added.map_err(|error| app.failed_write(error, is_owner))?;
                    }
                    let is_saved = !changes.is_dry_run();
                    let (db, author, form) = (&app.db, client.author, Form::EXACT);
                    let saved = match key {
                        Some(key) => {
                            let clock = app.clock.clone();
                            changes.save_once(db, author, form, key, move || clock.now())
                        }
                        None => changes.save_as(db, author, form).map(Once::New),
                    };
                    let saved = saved.map_err(|error| app.failed_write(error, is_owner))?;
                    let reply = repeat::reply(saved, Reply::json)?;
                    Ok(match held {
                        Some(held) if is_saved => reply.memory(Memory::Saved(held)),
                        _ => reply,
                    })
                })
                .await
            }
            Route::Load => {
                let Some((lines, memory)) = lines else { return Err(Reply::crashed()) };
                self.blocking((held, memory, take(Kind::Writes).await?), move |app| {
                    load::save(app, lines, &client.author, key).map_err(Reply::without_values)
                })
                .await
            }
            Route::History => {
                let is_owner = client.author.is_owner;
                self.blocking((held, take(Kind::Queries).await?), move |app| {
                    let request: history::Request = parse(&body)?;
                    let view = app.db.read_for(&sight);
                    let answer =
                        view.and_then(|view| request.answer_as(&view, Form::EXACT, is_owner));
                    answer.map(Reply::json).map_err(|error| app.failed(error))
                })
                .await
            }
            Route::Backup => {
                let Ok(place) = Arc::clone(&self.limits.backups).try_acquire_owned() else {
                    return Err(Reply::error(Code::BACKUP_RUNNING, "a backup runs already"));
                };
                self.blocking(place, Self::backup).await
            }
            Route::GetFile => {
                let transfer = take(Kind::Transfers).await?;
                let places = (take(Kind::Files).await?, take(Kind::Queries).await?);
                self.blocking(places, move |app| {
                    let place = address(&parts)?;
                    let view = app.db.read_for(&sight);
                    let file = view.and_then(|view| place.read(&view));
                    let (file, content) = file.map_err(|error| app.failed(error))?;
                    let name = HeaderValue::try_from(disposition(file.name()));
                    let name = name.map_err(|_| Reply::crashed())?;
                    // The type comes from the person who wrote the file, so a browser does not get it.
                    let mut reply = Reply::new(StatusCode::OK, "application/octet-stream", content);
                    reply.extra.file_name = Some(name);
                    reply.extra.file_hash = HeaderValue::try_from(file.sha256_text()).ok();
                    Ok(reply.memory(Memory::Has(transfer)))
                })
                .await
            }
            Route::PutFile => {
                // It can wait for another writer, so it takes no place from the reads.
                let places = (file, take(Kind::Files).await?, take(Kind::Writes).await?);
                self.blocking(places, move |app| {
                    let target = target(&parts)?;
                    let file = files::from_request(&parts.headers, &body);
                    let file = file.map_err(|error| Reply::problem(Problem::of_head(error)))?;
                    drop(body);
                    if let Some(reason) = app.disk.refusal(&app.db, app.limits.new_file_bytes()) {
                        return Err(Reply::error(Code::DISK_FULL, reason));
                    }
                    let has_role = client.author.sight.access.is_some();
                    let change = target.save(&app.db, file, client.author);
                    let change = change.map_err(|error| app.failed(error))?;
                    let mut answer = serde_json::json!({ "committed": true });
                    if let Some(change) = change.filter(|_| !has_role) {
                        answer["change"] = change.into();
                    }
                    Ok(Reply::json(answer.to_string()))
                })
                .await
            }
            Route::Mcp => {
                let (rest, arguments) = mcp::split(body).map_err(|error| errors::wrong(&error))?;
                let is_write = arguments.is_write;
                // A write can wait long for another one, so it takes the memory for its answer after
                // its work, as in `/v1/write`. A query takes it first, because the others need its
                // place while it waits for the memory.
                let memory = match is_write {
                    true => None,
                    false => {
                        let memory =
                            self.limits.take_bytes(&user, Kind::Responses, AGENT_ANSWER).await;
                        Some(memory.ok_or_else(Reply::busy)?)
                    }
                };
                let held = Arc::new(held);
                let place = take(if is_write { Kind::Writes } else { Kind::Queries }).await?;
                let places = mcp::Held::new((Arc::clone(&held), place));
                if rest.len() > mcp::MAX_REST {
                    let max = mcp::MAX_REST >> 10;
                    let message = format!("a message without its arguments can have {max} KiB");
                    return Err(Reply::error(Code::REQUEST_TOO_LARGE, &message));
                }
                let Some(token) = client.token.clone() else { return Err(Reply::crashed()) };
                let mut request = Request::from_parts(parts, Full::new(rest));
                request.extensions_mut().insert(client);
                request.extensions_mut().insert(arguments);
                request.extensions_mut().insert(places);
                let owner = Arc::clone(&token);
                let room = Room::new(Arc::clone(&self), Arc::clone(&user), token, gone, memory);
                request.extensions_mut().insert(room.clone());
                let reply = self.mcp(request).await;
                if let Some(memory) = room.memory() {
                    return Ok(reply.memory(Memory::Has(memory)));
                }
                // The library makes a text of each error, so look at the store itself. That waits
                // for the current commit.
                let is_error = reply.body.windows(TOOL_ERROR.len()).any(|part| part == TOOL_ERROR);
                if !is_write && !is_error && !self.has_rights(&owner) {
                    return Err(Reply::other_rights());
                }
                if is_error {
                    let app = Arc::clone(&self);
                    let check = tokio::task::spawn_blocking(move || app.stop_after_failed_sync());
                    let _ = check.await;
                }
                // The work is done, so this is the last owner of the memory for the body.
                let held = Arc::into_inner(held).flatten().filter(|_| is_write);
                let has_enough = reply.body.len() <= AGENT_ANSWER;
                Ok(match (room.small().filter(|_| has_enough), held) {
                    (Some(memory), _) => reply.memory(Memory::Has(memory)),
                    (None, Some(held)) => reply.memory(Memory::Saved(held)),
                    (None, None) => reply,
                })
            }
        }
    }

    /// Refuses to remove a role that a user has. Another role with this name would give the user its
    /// records.
    fn check_roles(&self, changes: &Changes, client: &Client) -> Step<()> {
        if !client.author.can_set_rules || !changes.set_roles() {
            return Ok(());
        }
        let view = self.db.read().map_err(|error| self.failed(error))?;
        for role in changes.removed_roles(view.catalog()) {
            let own = users::with_role(self.users.db(), &role);
            let own = own.map_err(|error| self.refused(&error))?;
            if !own.is_empty() {
                let message = format!("users have the role '{role}': {}", own.join(", "));
                return Err(Reply::error(Code::ROLE_IN_USE, &message)
                    .hint("remove these users or give them another role first"));
            }
        }
        Ok(())
    }

    async fn mcp(&self, request: Request<Full<Bytes>>) -> Reply {
        let (parts, answer) = self.mcp.handle(request).await.into_parts();
        let Ok(answer) = answer.collect().await;
        let kind = parts.headers.get(header::CONTENT_TYPE).cloned();
        let mut reply = Reply::new(parts.status, "text/plain", answer.to_bytes());
        reply.kind = kind.unwrap_or(reply.kind);
        reply
    }

    /// Reads the body of a query. Without `rows`, the number of rows is not a member of it.
    pub(super) fn asked(
        &self,
        body: &[u8],
        client: &Client,
        rows: Option<usize>,
    ) -> Step<(Snapshot, String, QueryOptions)> {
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
        if rows.is_none() && args.max_rows.is_some() {
            let message = "max_rows is only for /v1/query: use take in the query";
            return Err(Reply::error(Code::INVALID_REQUEST, message));
        }
        let zone = args.zone.map(|name| Zone::find(&name)).transpose();
        let zone = zone.map_err(|error| self.failed(error.into()))?;
        // The patterns of a role need time to build, and this time is a part of the limit.
        let start = Instant::now();
        let view = self.db.read_for(&client.author.sight).map_err(|error| self.failed(error))?;
        let params = mcp::params(&args.params, zone, &view);
        let options = QueryOptions {
            zone,
            params: params.map_err(|error| self.failed(error))?,
            cancel: Some(Arc::clone(&client.cancel)),
            max_rows: args.max_rows.or(rows).unwrap_or(usize::MAX).min(MAX_ROWS),
            max_memory: self.limits.query_memory,
            timeout: Some(self.limits.query_time),
            started: Some(start),
            can_read_history: client.role.permits(Role::Write),
        };
        Ok((view, args.query, options))
    }

    fn query(&self, body: &[u8], client: &Client) -> Step<Reply> {
        let (view, text, options) = self.asked(body, client, Some(DEFAULT_ROWS))?;
        let result = view.query(&text, &options);
        let mut result = result.map_err(|error| self.failed(error))?;
        let state = result.versions.take().and_then(|all| self.sign_of(&text, &all));
        let mut answer = result.into_exact_json_within(MAX_RESPONSE).ok_or_else(|| {
            let message = "the result is larger than 16 MiB: select fewer fields or rows";
            Reply::error(Code::RESULT_TOO_LARGE, message)
        })?;
        if let Some(state) = state {
            answer.pop();
            answer.push_str(&format!(",\"state\":\"{state}\"}}"));
        }
        Ok(Reply::json(answer))
    }

    /// Explains and tries a pattern. Without a column, it does not use the database.
    fn pattern(&self, body: &[u8], client: &Client) -> Step<Reply> {
        let request: pattern::Request = parse(body)?;
        let options = QueryOptions {
            cancel: Some(Arc::clone(&client.cancel)),
            max_memory: self.limits.query_memory,
            timeout: Some(self.limits.query_time),
            ..QueryOptions::default()
        };
        let view = || self.db.read_for(&client.author.sight);
        let answer = request.answer(view, &options).map_err(|error| self.failed(error))?;
        Ok(Reply::json(answer.to_string()))
    }

    /// A text that is another one when the query reads other data. A client cannot calculate it, or
    /// it would tell how much others write.
    fn sign_of(&self, query: &str, versions: &[u64]) -> Option<String> {
        let mut context = hmac::Context::with_key(self.state_key.as_ref()?);
        // The count comes first, so no text can stand for a number.
        context.update(&(versions.len() as u64).to_be_bytes());
        for version in versions {
            context.update(&version.to_be_bytes());
        }
        context.update(query.as_bytes());
        let tag = context.sign();
        Some(tag.as_ref()[..16].iter().map(|byte| format!("{byte:02x}")).collect())
    }

    /// The server makes the name, so a client cannot choose a place on the disk.
    fn backup(&self) -> Step<Reply> {
        let Some(backups) = &self.backups else {
            let message = "the server has no directory for backups, start it with --backup-dir";
            return Err(Reply::error(Code::NO_BACKUP_DIR, message));
        };
        let dir = backups.dir();
        // When the database is on the same disk, a full one would also stop its commits.
        let needed = self.db.usage().bytes / 4 * 5;
        if place::free_space(dir).is_some_and(|free| free < needed) {
            let message = "the disk has not enough free space for a backup";
            return Err(Reply::error(Code::DISK_FULL, message));
        }
        let time = Timestamp::now().to_string();
        let time: String = time.chars().filter(char::is_ascii_alphanumeric).collect();
        let name = format!("{}-{time}.honk", stem(&self.path));
        let report =
            self.db.backup_within(dir.join(&name), Some(BACKUP_RULES), |copy| backups.finish(copy));
        let report = report.map_err(|error| self.failed(error))?;
        self.metrics.backup_done(SystemTime::now());
        backups.remember(&stem(&self.path));
        let answer = serde_json::json!({ "file": name, "records": report.records });
        Ok(Reply::json(answer.to_string()))
    }
}

/// Where to read a file.
pub(super) fn address(parts: &Parts) -> Step<files::Place> {
    let place = files::Place::parse(parts.uri.query().unwrap_or_default());
    place.map_err(|error| Reply::problem(Problem::of_head(error)))
}

/// Where to save a file, and which one it can replace.
pub(super) fn target(parts: &Parts) -> Step<files::Target> {
    let target = files::Target::parse(parts.uri.query().unwrap_or_default(), &parts.headers);
    target.map_err(|error| Reply::problem(Problem::of_head(error)))
}

fn stem(path: &Path) -> String {
    path.file_stem().map_or_else(|| "database".into(), |name| name.to_string_lossy().into_owned())
}
