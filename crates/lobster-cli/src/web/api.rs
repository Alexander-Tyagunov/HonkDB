//! The requests of the page: who can make them, and what they do.

use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use http_body_util::{BodyExt, Limited};
use hyper::body::{Body, Bytes, Incoming};
use hyper::header::{self, HeaderMap, HeaderName, HeaderValue};
use hyper::{Request, Response, StatusCode};
use lobster_core::Timestamp;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value as Json, json};
use tokio::sync::OwnedSemaphorePermit;

use super::accounts::{self, Accounts, Change, unhex};
use super::errors;
use super::guard::{Site, origin, proof};
use super::lane::Lane;
use super::memory::Memory;
use super::password;
use super::places::Place;
use super::proofs::Signature;
use super::route::{Reply, Route, Step};
use super::secret::{Password, ServerToken};
use super::sessions::{Sessions, Signed};
use super::throttle::{Throttle, Who, browser_of, known_browser};
use super::upstream::{Call, Upstream};
use crate::log;
use crate::names;
use crate::serve::held::Held;
use crate::token::random;

const JSON: &str = "application/json";
const BODY_TIME: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 30 });
const MOST_ROWS: u64 = 10_000;
/// What a person can change from the page. The owner does the rest with the `lobster` command, so a
/// stolen session cannot remove the history or change who sees what.
const CHANGES: [&str; 12] = [
    "create_collection",
    "create_index",
    "set_rules",
    "set_computed",
    "set_unique_together",
    "set_checks",
    "set_currency",
    "set_choices",
    "insert",
    "update",
    "delete",
    "undo",
];
const WRONG: &str = "The name or the password is not correct.";

pub struct App {
    pub site: Site,
    accounts: Arc<Accounts>,
    pub sessions: Sessions,
    upstream: Upstream,
    memory: Memory,
    throttle: Throttle,
    /// Strangers cannot take the places of browsers that signed in before.
    strangers: Lane,
    known: Lane,
}

impl App {
    pub fn new(site: Site, accounts: Accounts, upstream: Upstream, memory: Memory) -> Self {
        Self {
            site,
            accounts: Arc::new(accounts),
            sessions: Sessions::default(),
            upstream,
            memory,
            throttle: Throttle::default(),
            strangers: Lane::new(),
            known: Lane::new(),
        }
    }

    async fn sign_in(&self, headers: &HeaderMap, body: &[u8]) -> Step<Reply> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            name: String,
            password: Password,
            /// The public key of the browser: a point of the curve P-256.
            browser: String,
        }
        let Args { name, password, browser } = parse(body)?;
        let public = unhex(&browser).filter(|key| key.len() == 65).ok_or_else(not_valid)?;
        let name = accounts::plain(&name);
        // No account can have these, so this answer says nothing about the accounts.
        if name.is_empty() || name.len() > 64 || password.len() > password::MOST {
            return Err(Reply::error(StatusCode::UNAUTHORIZED, WRONG));
        }
        let key = self.accounts.browser_key().map_err(|error| defect(&error))?;
        let cookie = self.site.browser(headers).filter(|_| !key.is_empty());
        let (who, lane) = match cookie.and_then(|cookie| browser_of(&key, &name, cookie)) {
            Some(id) => (Who::Browser(id), &self.known),
            None => (Who::Name(name.clone()), &self.strangers),
        };
        let (accounts, asked) = (Arc::clone(&self.accounts), name.clone());
        let work = move || {
            let opened = accounts.open(&asked, &password)?;
            if let Some((version, token)) = &opened
                && let Err(error) = accounts.tidy(&asked, version, token)
            {
                log::error(&format!("an old token of an account is still valid: {error:#}"));
            }
            anyhow::Ok(opened)
        };
        let opened = lane.check(&self.throttle, &who, work).await?;
        let Some((version, token)) = opened.map_err(|error| defect(&error))? else {
            return Err(Reply::error(StatusCode::UNAUTHORIZED, WRONG));
        };
        self.throttle.succeed(&who);
        self.look(&token).await?;
        let issued = self.sessions.start(&name, version, token, public);
        let issued = issued.map_err(|error| defect(&error))?;
        let id = random::<16>().map_err(|error| defect(&error))?;
        let mut reply = Reply::json(&json!({ "name": name, "proof": issued.proof }));
        reply.cookies.extend(self.site.session_cookie(&issued.cookie));
        reply.cookies.extend(self.site.browser_cookie(&known_browser(&key, &name, &id)));
        Ok(reply)
    }

    /// A page starts with this request. Without a session, the browser removes old keys, and
    /// workers from another program that had this port. Another page with a session is not
    /// concerned: it has the same cookie, so there is a session.
    fn challenge(&self, headers: &HeaderMap) -> Step<Reply> {
        let cookie = self.site.session(headers);
        let text = cookie.map_or(Ok(None), |cookie| self.sessions.challenge(cookie));
        match text.map_err(|error| defect(&error))? {
            Some(text) => Ok(Reply::json(&json!({ "challenge": text }))),
            None => Err(Reply { clears: true, ..Reply::signed_out() }),
        }
    }

    fn resume(&self, headers: &HeaderMap, body: &[u8]) -> Step<Reply> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            challenge: String,
            signature: String,
        }
        let Args { challenge, signature } = parse(body)?;
        let signature = unhex(&signature).ok_or_else(not_valid)?;
        let cookie = self.site.session(headers).ok_or_else(Reply::signed_out)?;
        let proof = {
            let origin = origin(headers);
            let signed = Signature { origin, challenge: &challenge, signature: &signature };
            self.sessions.resume(cookie, &signed)
        };
        let proof = proof.map_err(|error| defect(&error))?.ok_or_else(Reply::signed_out)?;
        Ok(Reply::json(&json!({ "proof": proof })))
    }

    /// Asks the server if a token is good, and refuses a token of an admin.
    async fn look(&self, token: &ServerToken) -> Step<()> {
        let answer = self.upstream.send(Call::Look, token, b"", &self.memory, &|| true).await;
        let answer = answer.map_err(|error| no_server(&error))?.ok_or_else(Reply::signed_out)?;
        let refuse = |message| Err(Reply::error(StatusCode::UNAUTHORIZED, message));
        match answer.status {
            StatusCode::FORBIDDEN => Ok(()),
            StatusCode::OK => {
                refuse("This account has the role admin. A browser cannot use this role.")
            }
            StatusCode::UNAUTHORIZED => {
                refuse("The database server does not accept this account any more.")
            }
            _ => Err(errors::of_server(&answer)),
        }
    }

    /// Finds the session with the cookie and the proof of a request.
    fn of_page(&self, headers: &HeaderMap) -> Option<Signed> {
        self.sessions.find(self.site.session(headers)?, proof(headers)?)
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
        let version = self.accounts.version(&signed.name).map_err(|error| defect(&error))?;
        if version.as_ref() != Some(&signed.version) {
            self.sessions.end(&signed.id);
            return Err(Reply::signed_out());
        }
        if signed.needs_look {
            if let Err(reply) = self.look(&signed.token).await {
                if reply.status == StatusCode::UNAUTHORIZED {
                    self.sessions.end(&signed.id);
                }
                return Err(reply);
            }
            self.sessions.looked(&signed.id);
        }
        Ok(signed)
    }

    /// Looks again at the session of a request that took some time. A sign-out, a new password or a
    /// removed account can come while the body arrives, while a connection opens, or while the
    /// database server works.
    fn is_still_signed(&self, headers: &HeaderMap, signed: &Signed) -> bool {
        self.of_page(headers).is_some_and(|found| found.id == signed.id)
            && self.accounts.version(&signed.name).ok().flatten().as_ref() == Some(&signed.version)
    }

    async fn change_password(&self, signed: &Signed, body: &[u8]) -> Step<Reply> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            old: Password,
            new: Password,
        }
        let Args { old, new } = parse(body)?;
        password::check(&signed.name, &new)
            .map_err(|error| Reply::error(StatusCode::BAD_REQUEST, &error.to_string()))?;
        // A stolen session must not find the password by guessing.
        let who = Who::Browser(signed.id.clone());
        let (accounts, name) = (Arc::clone(&self.accounts), signed.name.clone());
        let work = move || accounts.change_password(&name, &old, &new);
        let changed = self.known.check(&self.throttle, &who, work).await?;
        let is_complete = match changed.map_err(|error| defect(&error))? {
            Change::Wrong => {
                let message = "The old password is not correct.";
                return Err(Reply::error(StatusCode::BAD_REQUEST, message));
            }
            Change::Done => true,
            Change::OldTokenStays(error) => {
                log::error(&format!("an old token of an account is still valid: {error:#}"));
                false
            }
        };
        self.throttle.succeed(&who);
        // Also this one: the person signs in with the new password.
        self.sessions.end_all(&signed.name);
        let mut reply = Reply {
            clears: true,
            ..Reply::json(&json!({ "changed": true, "complete": is_complete }))
        };
        reply.cookies.extend(self.site.no_session());
        Ok(reply)
    }

    /// Sends a request to the server with the token of the person.
    async fn call(&self, call: Call, from: &From, body: &[u8]) -> Step<Reply> {
        let From { headers, signed } = from;
        let may_go = || self.is_still_signed(headers, signed);
        let answer = self.upstream.send(call, &signed.token, body, &self.memory, &may_go).await;
        let answer = answer.map_err(|error| no_server(&error))?.ok_or_else(Reply::signed_out)?;
        // A write is done, so the page must get its result. Data must not go to an old session.
        if call != Call::Write && !may_go() {
            return Err(Reply::signed_out());
        }
        if answer.status == StatusCode::OK {
            let kind = if call == Call::Describe { "text/plain; charset=utf-8" } else { JSON };
            let reply = Reply::new(answer.status, kind, answer.body);
            return Ok(Reply { held: Some(answer.held), ..reply });
        }
        if answer.status == StatusCode::UNAUTHORIZED {
            self.sessions.end(&signed.id);
        }
        Err(errors::of_server(&answer))
    }

    async fn run(self: Arc<Self>, route: Route, from: From, body: Bytes) -> Step<Reply> {
        let From { headers, signed } = &from;
        if !self.is_still_signed(headers, signed) {
            return Err(Reply::signed_out());
        }
        match route {
            Route::Me => Ok(Reply::json(&json!({ "name": signed.name }))),
            Route::ChangePassword => self.change_password(signed, &body).await,
            Route::Describe => self.call(Call::Describe, &from, b"").await,
            Route::Query => {
                let mut query = object(&body)?;
                let rows = query.get("max_rows").and_then(Json::as_u64).unwrap_or(1000);
                query["max_rows"] = rows.min(MOST_ROWS).into();
                self.call(Call::Query, &from, query.to_string().as_bytes()).await
            }
            Route::History => {
                self.call(Call::History, &from, object(&body)?.to_string().as_bytes()).await
            }
            Route::Write => {
                let changes = allowed(&body)?;
                self.call(Call::Write, &from, changes.to_string().as_bytes()).await
            }
            // They do not use the account, so they never come here.
            Route::Page(_) | Route::SignIn | Route::Challenge | Route::Resume | Route::SignOut => {
                Err(nothing())
            }
        }
    }
}

/// A request with data: its session, and the headers that prove it.
struct From {
    headers: HeaderMap,
    signed: Signed,
}

/// Refuses each change that is not in the list. The server gets the text that this function read,
/// and not the original, so that both see the same changes.
fn allowed(body: &[u8]) -> Step<Json> {
    let changes = object(body)?;
    let list = changes.get("changes").and_then(Json::as_array).ok_or_else(not_valid)?;
    let op = |change: &Json| change.get("op").and_then(Json::as_str).map(str::to_owned);
    if !list.iter().all(|change| op(change).is_some_and(|op| CHANGES.contains(&op.as_str()))) {
        let message = "The web app cannot make this change. Use the lobster command.";
        return Err(Reply::error(StatusCode::FORBIDDEN, message));
    }
    Ok(changes)
}

fn object(body: &[u8]) -> Step<Json> {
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
fn parse<T: DeserializeOwned>(body: &[u8]) -> Step<T> {
    serde_json::from_slice(body).map_err(|_| not_valid())
}

fn not_valid() -> Reply {
    Reply::error(StatusCode::BAD_REQUEST, "The request is not JSON of the expected form.")
}

fn nothing() -> Reply {
    Reply::error(StatusCode::NOT_FOUND, "There is nothing at this address.")
}

/// The reason goes to the log of the owner, and not to the browser.
pub fn broken(reason: &str) -> Reply {
    log::error(reason);
    let message = "The web server cannot do this now. Its log has the reason.";
    Reply::error(StatusCode::INTERNAL_SERVER_ERROR, message)
}

fn defect(error: &anyhow::Error) -> Reply {
    broken(&format!("{error:#}"))
}

fn no_server(error: &anyhow::Error) -> Reply {
    log::error(&format!("no answer from the database server: {error:#}"));
    let message = "The web server cannot reach the database server. Its log has the reason.";
    Reply::error(StatusCode::BAD_GATEWAY, message)
}

/// Checks and runs one request, and writes one line to the log.
pub async fn answer(
    app: Arc<App>,
    from: IpAddr,
    place: Arc<Place>,
    request: Request<Incoming>,
) -> Response<Held<OwnedSemaphorePermit>> {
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
        "bytes": reply.body.len(),
    }));
    let mut response = Response::new(Held::new(reply.body, reply.held));
    *response.status_mut() = reply.status;
    let headers = response.headers_mut();
    app.site.protect(headers);
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(reply.kind));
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
    app.site.check(&parts)?;
    // A query string can end in a history or a log, so there is none.
    let route = route.filter(|_| parts.uri.query().is_none()).ok_or_else(nothing)?;
    if !matches!(route, Route::Page(_)) {
        app.site.check_cookies(&parts).inspect_err(|_| app.end_all_of(&parts.headers))?;
    }
    match route {
        // It asks neither the accounts nor the database server: a person can always sign out.
        Route::SignOut => {
            let signed = app.of_page(&parts.headers).ok_or_else(Reply::signed_out)?;
            app.sessions.end(&signed.id);
            *user = Some(signed.name);
            let mut reply = Reply::json(&json!({ "signed_out": true }));
            reply.clears = true;
            reply.cookies.extend(app.site.no_session());
            Ok(reply)
        }
        Route::Page(page) => {
            if !body.is_end_stream() {
                return Err(too_large(0));
            }
            let tag = page.tag();
            let is_same = parts.headers.get(header::IF_NONE_MATCH).is_some_and(|old| old == tag);
            let (status, content) = if is_same {
                (StatusCode::NOT_MODIFIED, &b""[..])
            } else {
                (StatusCode::OK, page.content)
            };
            Ok(Reply { tag: Some(tag), ..Reply::new(status, page.kind, content) })
        }
        Route::SignIn => {
            let body = read(app, route, body).await?;
            let (app, works) = (Arc::clone(app), place.work());
            // A client that goes away must not stop a check halfway.
            let task = async move {
                let _works = works;
                app.sign_in(&parts.headers, &body).await
            };
            tokio::spawn(task).await.unwrap_or_else(|_| Err(broken("a request stopped")))
        }
        Route::Challenge => app.challenge(&parts.headers),
        Route::Resume => app.resume(&parts.headers, &read(app, route, body).await?),
        _ => {
            // Only a person who is signed in can make the server read more than a sign-in.
            let signed = app.signed(&parts.headers).await?;
            place.is_signed_in();
            *user = Some(signed.name.clone());
            let body = read(app, route, body).await?;
            let task = tokio::spawn(Arc::clone(app).run(
                route,
                From { headers: parts.headers, signed },
                body,
            ));
            task.await.unwrap_or_else(|_| Err(broken("a request stopped")))
        }
    }
}

async fn read(app: &App, route: Route, body: Incoming) -> Step<Bytes> {
    let most = route.most();
    let size = body.size_hint();
    if size.lower() > most as u64 {
        return Err(too_large(most));
    }
    let reserve = size.upper().map_or(most, |upper| upper.min(most as u64) as usize);
    let _held = app.memory.request(reserve).await.ok_or_else(Reply::busy)?;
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
