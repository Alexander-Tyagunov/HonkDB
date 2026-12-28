//! The requests of the page: who can make them, and what they do.

use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use honk_core::Timestamp;
use http_body_util::{BodyExt, Limited};
use hyper::body::{Body, Bytes, Incoming};
use hyper::header::{self, HeaderMap, HeaderName, HeaderValue};
use hyper::{Request, Response, StatusCode};
use serde::de::DeserializeOwned;
use serde_json::{Value as Json, json};

use super::accounts::Accounts;
use super::builds::Builds;
use super::clock::Clock;
use super::content::Content;
use super::databases::Databases;
use super::errors;
use super::files::LIMITS;
use super::guard::{Site, is_from, proof};
use super::home::link::Link;
use super::lane::Lane;
use super::listen::Service;
use super::memory::{Full, Memory, Room};
use super::pages::Page;
use super::places::Place;
use super::route::{Reply, Route, Step};
use super::sessions::{Sessions, Signed, session_value};
use super::throttle::Throttle;
use super::upload::{Files, receive};
use super::upstream::{Call, NoAnswer, Upstream};
use super::wanted::{Gone, wait};
use crate::log;
use crate::names;
use crate::serve::held::Held;

pub const JSON: &str = "application/json";
const BODY_TIME: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 30 });
const MOST_ROWS: u64 = 10_000;
/// What a person can change from the page. The owner does the rest with the `honk` command, so a
/// stolen session cannot remove the history or change who sees what.
const CHANGES: [&str; 16] = [
    "create_collection",
    "add_fields",
    "rename_field",
    "rename_collection",
    "create_index",
    "set_rules",
    "set_computed",
    "set_unique_together",
    "set_checks",
    "set_currency",
    "set_choices",
    "set_numbers",
    "insert",
    "update",
    "delete",
    "undo",
];

pub struct App {
    pub site: Site,
    pub accounts: Arc<Accounts>,
    pub sessions: Arc<Sessions>,
    pub upstream: Upstream,
    pub memory: Arc<Memory>,
    pub throttle: Throttle,
    /// Strangers cannot take the places of browsers that signed in before.
    pub strangers: Lane,
    pub known: Lane,
    pub files: Files,
    pub builds: Arc<Builds>,
    pub databases: Arc<Databases>,
    /// The start page that signs people in, when the command opened several databases.
    pub link: Option<Arc<Link>>,
}

impl App {
    pub fn new(
        site: Site,
        accounts: Accounts,
        upstream: Upstream,
        memory: Memory,
        files: Files,
        clock: Clock,
    ) -> Self {
        Self {
            site,
            accounts: Arc::new(accounts),
            sessions: Arc::new(Sessions::new(clock.clone())),
            upstream,
            memory: Arc::new(memory),
            throttle: Throttle::new(clock),
            strangers: Lane::new(),
            known: Lane::new(),
            files,
            builds: Arc::new(Builds::new()),
            databases: Arc::default(),
            link: None,
        }
    }

    /// Finds the session with the cookie and the proof of a request. The page must also name this
    /// session: a page with the data of one person must not read or write for another one.
    fn of_page(&self, headers: &HeaderMap) -> Option<Signed> {
        let cookie = self.site.session(headers)?;
        if !is_from(headers, &session_value(cookie)) {
            return None;
        }
        self.sessions.find(cookie, proof(headers)?)
    }

    /// Ends the session of a browser that loses its cookies. The page can send no request with it any
    /// more, also no sign-out, so the session must not stay here. The proof must be good: another
    /// program must not end the session of a person.
    fn end_all_of(&self, headers: &HeaderMap) {
        let Some(proof) = proof(headers) else { return };
        for cookie in self.site.all_sessions(headers) {
            if let Some(signed) = self.sessions.find(cookie, proof) {
                self.sessions.end(&signed.id);
            }
        }
    }

    /// Finds the session of a request. The account and the token must still be good.
    async fn signed(&self, headers: &HeaderMap) -> Step<Signed> {
        let signed = self.of_page(headers).ok_or_else(Reply::signed_out)?;
        self.keep(&signed).await?;
        Ok(signed)
    }

    /// Looks again at the session of a request that took some time. A sign-out, a new password or a
    /// removed account can come while the body arrives, while a connection opens, or while the
    /// database server works.
    pub fn is_still_signed(&self, headers: &HeaderMap, signed: &Signed) -> bool {
        self.of_page(headers).is_some_and(|found| found.id == signed.id)
            && self.accounts.version(&signed.name).ok().flatten().as_ref() == Some(&signed.version)
    }

    /// Sends a request to the server with the token of the person.
    pub async fn call(&self, call: Call, from: &From, body: &[u8]) -> Step<Reply> {
        self.call_in(self.memory.room(0), call, from, body).await
    }

    /// The same, with the memory of `room` for the answer.
    pub async fn call_in(
        &self,
        room: Room<'_>,
        call: Call,
        from: &From,
        body: &[u8],
    ) -> Step<Reply> {
        let From { headers, signed } = from;
        let may_go = || self.is_still_signed(headers, signed);
        let answer = self.upstream.send(call, &signed.token, body, room, &may_go).await;
        let answer =
            answer.map_err(|error| no_answer(call, &error))?.ok_or_else(Reply::signed_out)?;
        // A write is done, so the page must get its result. Data must not go to an old session.
        if !call.is_write() && !may_go() {
            return Err(Reply::signed_out());
        }
        if answer.status == StatusCode::OK {
            let kind = if call == Call::Describe { "text/plain; charset=utf-8" } else { JSON };
            let reply = Reply::new(answer.status, kind, answer.body);
            return Ok(Reply { held: Some(Box::new((answer.held, None))), ..reply });
        }
        if answer.status == StatusCode::UNAUTHORIZED {
            self.sessions.end(&signed.id);
        }
        Err(errors::of_server(&answer))
    }

    async fn run(
        self: Arc<Self>,
        route: Route,
        from: From,
        body: Bytes,
        gone: Gone,
    ) -> Step<Reply> {
        let From { headers, signed } = &from;
        if !self.is_still_signed(headers, signed) {
            return Err(Reply::signed_out());
        }
        match route {
            Route::Me => Ok(Self::describe(signed)),
            Route::Databases => Ok(Reply::json(&self.databases.json())),
            Route::ChangePassword => self.change_password(signed, &body).await,
            Route::Confirm => self.confirm(signed, &body).await,
            Route::Describe => self.call(Call::Describe, &from, b"").await,
            Route::Schema => self.call(Call::Schema, &from, b"").await,
            Route::SchemaChanges => {
                let info: Json = self.ask(Call::Info, &from, b"").await?;
                Ok(Reply::json(&json!({ "schema_changes": schema_changes(&info) })))
            }
            Route::Export => self.export(&from, &body, gone).await,
            Route::Plot => self.plot(&from, &body).await,
            Route::Limits => {
                Ok(Reply::json(&json!({ "file_bytes": self.file_bytes(&from).await? })))
            }
            Route::Query => {
                let mut query = object(&body)?;
                let rows = query.get("max_rows").and_then(Json::as_u64).unwrap_or(1000);
                query["max_rows"] = rows.min(MOST_ROWS).into();
                self.call(Call::Query, &from, query.to_string().as_bytes()).await
            }
            Route::Pattern => {
                self.call(Call::Pattern, &from, object(&body)?.to_string().as_bytes()).await
            }
            Route::History => {
                self.call(Call::History, &from, object(&body)?.to_string().as_bytes()).await
            }
            Route::Write => {
                let changes = allowed(&body)?;
                self.refuse_files(&from, &changes).await?;
                let call = Call::Write { is_dry: changes["dry_run"] == true };
                self.call(call, &from, changes.to_string().as_bytes()).await
            }
            Route::Views => self.call(Call::Views, &from, b"").await,
            Route::ChangeViews => {
                let change = object(&body)?;
                // A view goes out of the database like a file of an export, but nobody sees a download.
                if change["act"] == "publish" {
                    needs_password(signed, "Type your password again to publish.")?;
                }
                let call = Call::ChangeViews { is_dry: change["act"] == "preview" };
                self.call(call, &from, change.to_string().as_bytes()).await
            }
            // They do not use the account, or have another form, so they never come here.
            Route::Page(_)
            | Route::SignIn
            | Route::Enter
            | Route::Home
            | Route::Challenge
            | Route::Resume
            | Route::SignOut
            | Route::Import
            | Route::File
            | Route::FileChange => Err(nothing()),
        }
    }
}

impl Service for App {
    async fn answer(
        self: Arc<Self>,
        from: IpAddr,
        place: Arc<Place>,
        request: Request<Incoming>,
    ) -> Response<Content> {
        answer(self, from, place, request).await
    }

    fn end_all(&self) {
        self.sessions.clear();
    }
}

/// A request with data: its session, and the headers that prove it.
pub struct From {
    pub headers: HeaderMap,
    pub signed: Signed,
}

/// A stolen session must not take data out of the database.
pub fn needs_password(signed: &Signed, message: &str) -> Step<()> {
    if !signed.needs_password {
        return Ok(());
    }
    let (code, message) = match signed.sign_in {
        None => ("password_needed", message),
        // Only the start page can ask the person. A page of a database never asks for a password.
        Some(_) => {
            ("home_needed", "Your sign-in is older than 15 minutes. Allow this on the start page.")
        }
    };
    let body = json!({ "error": { "code": code, "message": message } });
    Err(Reply { body: body.to_string().into(), ..Reply::error(StatusCode::FORBIDDEN, message) })
}

/// The new changes of the structure that the database server knows and a page can send. The rest of
/// the answer, such as its token and its version, does not go to the browser.
pub fn schema_changes(info: &Json) -> Vec<&str> {
    let known = info["schema_changes"].as_array().into_iter().flatten().filter_map(Json::as_str);
    known.filter(|name| CHANGES.contains(name)).collect()
}

/// Refuses each change that is not in the list. The server gets the text that this function read,
/// and not the original, so that both see the same changes.
fn allowed(body: &[u8]) -> Step<Json> {
    let changes = object(body)?;
    let list = changes.get("changes").and_then(Json::as_array).ok_or_else(not_valid)?;
    let is_allowed = |change: &Json| {
        let op = change.get("op").and_then(Json::as_str);
        // Without numbers, anybody who can write could change and delete the numbered records. So only the
        // owner can stop them.
        let stops_numbers = op == Some("set_numbers") && !change["auto"].is_string();
        // Only the owner can use an old name again, and only with the command or the API.
        let reuses = change.get("reuse_names").is_some();
        op.is_some_and(|op| CHANGES.contains(&op)) && !stops_numbers && !reuses
    };
    if !list.iter().all(is_allowed) {
        let message = "The web app cannot make this change. Use the honk command.";
        return Err(Reply::error(StatusCode::FORBIDDEN, message));
    }
    Ok(changes)
}

pub fn object(body: &[u8]) -> Step<Json> {
    // The values need much more memory than their text, so this looks at their number first. It also
    // refuses a name that is there two times: this program and the server must read the same value.
    names::check(body).map_err(|error| {
        if names::is_too_large(&error) {
            let message = "The request has too many values. Send it in parts.";
            return Reply::error(StatusCode::PAYLOAD_TOO_LARGE, message);
        }
        not_valid()
    })?;
    let value: Json = parse(body)?;
    if value.is_object() { Ok(value) } else { Err(not_valid()) }
}

/// The error does not repeat the text, because it can have a password.
pub fn parse<T: DeserializeOwned>(body: &[u8]) -> Step<T> {
    serde_json::from_slice(body).map_err(|_| not_valid())
}

pub fn not_valid() -> Reply {
    Reply::error(StatusCode::BAD_REQUEST, "The request is not JSON of the expected form.")
}

pub fn nothing() -> Reply {
    Reply::error(StatusCode::NOT_FOUND, "There is nothing at this address.")
}

/// The reason goes to the log of the owner, and not to the browser.
pub fn broken(reason: &str) -> Reply {
    log::error(reason);
    let message = "The web server cannot do this now. Its log has the reason.";
    Reply::error(StatusCode::INTERNAL_SERVER_ERROR, message)
}

pub fn defect(error: &anyhow::Error) -> Reply {
    broken(&format!("{error:#}"))
}

/// The error of a call without an answer. A full memory is a reason to try again later. But a write is
/// done when its answer has no memory, so nobody may send it again.
pub fn no_answer(call: Call, error: &anyhow::Error) -> Reply {
    let is_busy = error.is::<Full>() && !call.is_write();
    if is_busy { Reply::busy() } else { no_server(error) }
}

/// The status is the same with [`NoAnswer`]: from 500 on, the page takes a change for perhaps saved.
pub fn no_server(error: &anyhow::Error) -> Reply {
    log::error(&format!("no answer from the database server: {error:#}"));
    let message = if error.is::<NoAnswer>() {
        "The answer did not arrive, so the change can be saved."
    } else {
        "The web server cannot reach the database server. Its log has the reason."
    };
    Reply::error(StatusCode::BAD_GATEWAY, message)
}

/// Checks and runs one request, and writes one line to the log.
async fn answer(
    app: Arc<App>,
    from: IpAddr,
    place: Arc<Place>,
    request: Request<Incoming>,
) -> Response<Content> {
    let start = Instant::now();
    let route = Route::find(request.method(), request.uri().path());
    let mut user = None;
    let reply = check_and_run(&app, route, &place, request, &mut user).await;
    let reply = reply.unwrap_or_else(|reply| reply);
    // The log has no text from the request: a person can type a password as the name.
    log::line(&json!({
        "time": Timestamp::now().to_string(),
        "from": from.to_canonical().to_string(),
        "route": route.map_or("other", Route::name),
        "status": reply.status.as_u16(),
        "ms": (start.elapsed().as_secs_f64() * 1e5).round() / 100.0,
        "account": user,
        "bytes": reply.file.as_ref().map_or(reply.body.len() as u64, |file| file.size),
    }));
    respond(&app.site, reply)
}

/// Makes the answer for the browser, with the protection for each page.
pub fn respond(site: &Site, reply: Reply) -> Response<Content> {
    let is_attachment = reply.is_attachment || reply.file.is_some();
    let content = match reply.file {
        Some(file) => Content::file(*file),
        None => Content::Held {
            held: Held::new(reply.body, reply.held),
            end: reply.end.map(|end| *end),
        },
    };
    let mut response = Response::new(content);
    *response.status_mut() = reply.status;
    let headers = response.headers_mut();
    site.protect(headers);
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(reply.kind));
    if is_attachment {
        // WEB-22: a browser never shows it as a page. The app gives the file its name.
        let value = HeaderValue::from_static("attachment");
        headers.insert(header::CONTENT_DISPOSITION, value);
    }
    // A browser can keep a page, but asks each time if its copy is still the current one.
    let cache = if reply.tag.is_some() { "no-cache" } else { "no-store" };
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    if let Some(tag) = reply.tag {
        headers.insert(header::ETAG, HeaderValue::from_static(tag));
    }
    if reply.clears {
        let name = HeaderName::from_static("clear-site-data");
        headers.insert(name, HeaderValue::from_static("\"storage\""));
    }
    for cookie in reply.cookies {
        headers.append(header::SET_COOKIE, cookie);
    }
    if let Some(seconds) = reply.wait {
        headers.insert(header::RETRY_AFTER, seconds.into());
    }
    response
}

async fn check_and_run(
    app: &Arc<App>,
    route: Option<Route>,
    place: &Arc<Place>,
    request: Request<Incoming>,
    user: &mut Option<String>,
) -> Step<Reply> {
    let (parts, body) = request.into_parts();
    app.site.check(&parts, route.map_or(JSON, Route::accepts))?;
    // A query string can end in a history or a log, so there is none.
    let route = route.filter(|_| parts.uri.query().is_none()).ok_or_else(nothing)?;
    if !matches!(route, Route::Page(_)) {
        app.site.check_cookies(&parts).inspect_err(|_| app.end_all_of(&parts.headers))?;
    }
    match route {
        // It asks neither the accounts nor the database server: a person can always sign out.
        Route::SignOut => {
            let signed = app.of_page(&parts.headers).ok_or_else(Reply::signed_out)?;
            if let (Some(link), Some(sign_in)) = (&app.link, &signed.sign_in)
                && !link.leave(sign_in).await
            {
                // The session stays, so that the page can try it again.
                return Err(broken("the start page did not confirm a sign-out"));
            }
            app.sessions.end(&signed.id);
            *user = Some(signed.name);
            let mut reply = Reply::json(&json!({ "signed_out": true }));
            reply.clears = true;
            reply.cookies.extend(app.site.no_session());
            Ok(reply)
        }
        Route::Page(page) => send_page(page, &parts.headers, &body),
        Route::Home => app.home().await,
        Route::SignIn if app.link.is_some() => {
            let message = "This page takes no password. Sign in at the start page.";
            Err(Reply::error(StatusCode::FORBIDDEN, message))
        }
        Route::Enter if app.link.is_none() => Err(nothing()),
        Route::SignIn | Route::Enter => {
            let body = read(app, route, body).await?;
            let (app, works) = (Arc::clone(app), place.work());
            // A client that goes away must not stop a check halfway.
            let task = async move {
                let _works = works;
                match route {
                    Route::Enter => app.enter(&body).await,
                    _ => app.sign_in(&parts.headers, &body).await,
                }
            };
            tokio::spawn(task).await.unwrap_or_else(|_| Err(broken("a request stopped")))
        }
        Route::Challenge => app.challenge(&parts.headers).await,
        Route::Resume => app.resume(&parts.headers, &read(app, route, body).await?),
        Route::Import => {
            let signed = app.signed(&parts.headers).await?;
            place.is_signed_in();
            *user = Some(signed.name.clone());
            let from = From { headers: parts.headers, signed };
            app.can_write(&from).await?;
            let turn = app.files.enter(&from.signed.name).await?;
            let (_waiting, gone) = wait();
            let upload = receive(body, LIMITS.file);
            let (job, file) = app.while_wanted(&from.signed, gone, upload).await?;
            let app = Arc::clone(app);
            // Nobody may stop a save halfway, so it has a task of its own.
            let (_waiting, gone) = wait();
            let task = tokio::spawn(async move {
                let _turn = turn;
                app.import(&from, job, file, gone).await
            });
            task.await.unwrap_or_else(|_| Err(broken("an import stopped")))
        }
        Route::File => {
            let signed = app.signed(&parts.headers).await?;
            place.is_signed_in();
            *user = Some(signed.name.clone());
            let body = read(app, route, body).await?;
            // It changes nothing, so it ends when the browser goes away.
            app.file(&From { headers: parts.headers, signed }, &body).await
        }
        Route::FileChange => {
            let signed = app.signed(&parts.headers).await?;
            place.is_signed_in();
            *user = Some(signed.name.clone());
            let from = From { headers: parts.headers, signed };
            app.can_write(&from).await?;
            let turn = app.files.enter(&from.signed.name).await?;
            let (_waiting, gone) = wait();
            let upload = async {
                // The database server would refuse a larger file only after all of it arrived here.
                let most = app.file_bytes(&from).await?;
                receive(body, most as u64).await
            };
            let (change, file) = app.while_wanted(&from.signed, gone, upload).await?;
            let app = Arc::clone(app);
            // Nobody may stop a save halfway.
            let task = tokio::spawn(async move {
                let _turn = turn;
                app.change_file(&from, change, file).await
            });
            task.await.unwrap_or_else(|_| Err(broken("a change of a file stopped")))
        }
        _ => {
            // Only a person who is signed in can make the server read more than a sign-in.
            let signed = app.signed(&parts.headers).await?;
            place.is_signed_in();
            *user = Some(signed.name.clone());
            let body = read(app, route, body).await?;
            let (_waiting, gone) = wait();
            let task = tokio::spawn(Arc::clone(app).run(
                route,
                From { headers: parts.headers, signed },
                body,
                gone,
            ));
            task.await.unwrap_or_else(|_| Err(broken("a request stopped")))
        }
    }
}

/// A file of the app, or the message that the copy of the browser is still the current one.
pub fn send_page(page: &'static Page, headers: &HeaderMap, body: &Incoming) -> Step<Reply> {
    if !body.is_end_stream() {
        return Err(too_large(0));
    }
    let tag = page.tag();
    let is_same = headers.get(header::IF_NONE_MATCH).is_some_and(|old| old == tag);
    let (status, content) =
        if is_same { (StatusCode::NOT_MODIFIED, &b""[..]) } else { (StatusCode::OK, page.content) };
    Ok(Reply { tag: Some(tag), ..Reply::new(status, page.kind, content) })
}

async fn read(app: &App, route: Route, body: Incoming) -> Step<Bytes> {
    body_of(&app.memory, route.most(), body).await
}

/// Reads a body of at most this number of bytes.
pub async fn body_of(memory: &Memory, most: usize, body: Incoming) -> Step<Bytes> {
    let size = body.size_hint();
    if size.lower() > most as u64 {
        return Err(too_large(most));
    }
    let reserve = size.upper().map_or(most, |upper| upper.min(most as u64) as usize);
    let _held = memory.request(reserve).await.ok_or_else(Reply::busy)?;
    let read = tokio::time::timeout(BODY_TIME, Limited::new(body, most).collect()).await;
    let read = read.map_err(|_| {
        Reply::error(StatusCode::REQUEST_TIMEOUT, "The request did not arrive in time.")
    })?;
    Ok(read.map_err(|_| too_large(most))?.to_bytes())
}

fn too_large(most: usize) -> Reply {
    let message = format!("This request can have at most {} KiB.", most >> 10);
    Reply::error(StatusCode::PAYLOAD_TOO_LARGE, &message)
}
