//! One request from its head to its answer: the checks, the body, the memory and the log.

use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use honk_core::{MAX_FILE, Timestamp};
use http_body_util::BodyExt;
use hyper::body::{Body, Bytes, Incoming};
use hyper::header::{self, HeaderMap, HeaderName, HeaderValue};
use hyper::http::request::Parts;
use hyper::{Request, Response, StatusCode};
use tokio::sync::watch;

use super::api::{self, App};
use super::confirm::MOST_ROLE;
use super::errors::{self, Code, wants_values};
use super::guard;
use super::held::Held;
use super::limits::{self, Growing, Kind, Load, MAX_REQUEST, Place, SMALL_RESPONSE, User, network};
use super::load::{self, Lines};
use super::pictures::Gone;
use super::repeat::Key;
use super::role_check;
use super::route::{Memory, Reply, Route, Step};
use crate::changes::{Author, HasRights};
use crate::log;
use crate::mcp::{self, Client, StopOnDrop};
use crate::users::{Role, Signed};

/// The time for the body of a request.
const BODY_TIME: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 30 });
/// The time for the body of a request with a file.
const FILE_TIME: Duration = Duration::from_secs(120);
/// In this time, a body must bring [`MIN_PART`] or its end.
const PART_TIME: Duration = Duration::from_secs(10);
const MIN_PART: usize = 32 << 10;
/// In a long request, the server looks at the user again after this time.
const LOOK: Duration = Duration::from_secs(1);
/// What the server takes of a body that it refused, so that the client can read the answer.
const MAX_REST: usize = 32 << 20;
const REST_TIME: Duration = Duration::from_secs(5);
const REQUEST_ID: HeaderName = HeaderName::from_static("honk-request-id");
const API_VERSION: HeaderName = HeaderName::from_static("honk-api-version");
const REQUEST_CHECK: HeaderName = HeaderName::from_static("honk-request-check");
const REPLAYED: HeaderName = HeaderName::from_static("honk-replayed");
const FILE_SHA256: HeaderName = HeaderName::from_static("honk-file-sha256");

/// The two sides of a connection.
#[derive(Clone, Copy)]
pub struct Peer {
    pub from: IpAddr,
    /// The address of the server that the client used.
    pub local: Option<IpAddr>,
    /// The client uses the Unix socket.
    pub is_socket: bool,
}

/// A request whose client may make it.
pub struct Ready {
    pub parts: Parts,
    pub body: Bytes,
    /// The memory for the body.
    pub held: Option<Place>,
    /// The memory for a file.
    pub file: Option<Growing>,
    /// The body of a load and the memory for it.
    pub load: Option<(Lines, Load)>,
    pub user: Option<Arc<User>>,
    pub client: Option<Client>,
    /// The key of a write.
    pub key: Option<Key>,
    pub gone: Gone,
}

/// What the log and the answer need, also after an error.
#[derive(Default)]
struct Seen {
    name: Option<String>,
    user: Option<Arc<User>>,
    /// The log gets one line for many of these.
    is_silent: bool,
}

/// 32 random hexadecimal digits. They tell a client nothing about the time or about other requests.
pub fn random_id() -> String {
    let mut bytes = [0; 16];
    // Without random bytes, all names are the same. That tells a client nothing too.
    let _ = SystemRandom::new().fill(&mut bytes);
    format!("{:032x}", u128::from_be_bytes(bytes))
}

/// The value that a client chose for this request, and that its answer must repeat. With it, the client
/// sees when an answer belongs to another request. An error means that the value has a wrong form.
fn request_check(headers: &HeaderMap) -> Result<Option<HeaderValue>, ()> {
    let mut values = headers.get_all(REQUEST_CHECK).iter();
    let Some(value) = values.next() else { return Ok(None) };
    let is_digit = |byte: &u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    if values.next().is_some() || value.len() != 32 || !value.as_bytes().iter().all(is_digit) {
        return Err(());
    }
    // A clone would keep the head of the request in the memory.
    HeaderValue::from_bytes(value.as_bytes()).map(Some).map_err(drop)
}

/// Checks and runs one request, and writes one line to the log.
pub async fn answer(
    app: Arc<App>,
    peer: Peer,
    request: Request<Incoming>,
) -> Response<Held<Place>> {
    let start = Instant::now();
    let id = random_id();
    let route = Route::find(request.method(), request.uri().path());
    let (parts, body) = request.into_parts();
    let with_values = wants_values(&parts.headers);
    let request_check = request_check(&parts.headers).ok().flatten();
    // Such a client sends the body only when the server starts to read it.
    let is_waiting = parts.headers.contains_key(header::EXPECT);
    let (mut seen, mut body) = (Seen::default(), Some(body));
    let reply = match route {
        Some(route) => check_and_run(&app, route, peer, parts, &mut body, &mut seen).await,
        None => Err(Reply::error(Code::NOT_FOUND, "there is nothing at this address")),
    };
    let mut reply = reply.unwrap_or_else(|reply| reply);
    let is_late = reply.status == StatusCode::REQUEST_TIMEOUT;
    if let Some(body) = body.filter(|body| !(is_waiting || is_late || body.is_end_stream())) {
        tokio::spawn(take_rest(body));
    }
    let mut place = None;
    let memory = std::mem::take(&mut reply.extra.memory);
    if let Memory::Has(has) = memory {
        place = Some(has);
    } else if reply.body.len() > SMALL_RESPONSE {
        if let Some(user) = &seen.user {
            place = app.limits.take_bytes(user, Kind::Responses, reply.body.len()).await;
        }
        if place.is_none() {
            match memory {
                // The data is on the disk, so the client must get this answer. It stays in the
                // memory of its request.
                Memory::Saved(has) => place = Some(has),
                _ => reply = Reply::busy(),
            }
        }
    }
    let code = reply.extra.problem.as_ref().map(|problem| problem.code.0);
    if let Some(problem) = &reply.extra.problem {
        reply.body = problem.json(with_values).into();
    }
    let name = route.map_or("other", |route| route.rules().0);
    let time = start.elapsed();
    app.metrics.add(name, reply.status.as_u16(), time);
    if !seen.is_silent {
        // The log has no text that the client chose.
        log::line(&serde_json::json!({
            "time": Timestamp::now().to_string(),
            "id": id,
            "from": if peer.is_socket { "socket".into() } else { peer.from.to_canonical().to_string() },
            "route": name,
            "status": reply.status.as_u16(),
            "code": code,
            "ms": (time.as_secs_f64() * 1e5).round() / 100.0,
            "token": seen.name,
            "bytes": reply.body.len(),
        }));
    }
    let body = match reply.extra.lines.take() {
        Some(lines) => Held::lines(lines),
        None => Held::new(reply.body, place),
    };
    let mut response = Response::new(body);
    *response.status_mut() = reply.status;
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, reply.kind);
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(API_VERSION, HeaderValue::from_static("1"));
    if let Ok(id) = HeaderValue::try_from(id) {
        headers.insert(REQUEST_ID, id);
    }
    if let Some(value) = request_check {
        headers.insert(REQUEST_CHECK, value);
    }
    if reply.extra.is_replay {
        headers.insert(REPLAYED, HeaderValue::from_static("yes"));
    }
    if let Some(name) = reply.extra.file_name {
        headers.insert(header::CONTENT_DISPOSITION, name);
        let policy = HeaderValue::from_static("default-src 'none'; sandbox");
        headers.insert(header::CONTENT_SECURITY_POLICY, policy);
    }
    if let Some(hash) = reply.extra.file_hash {
        headers.insert(FILE_SHA256, hash);
    }
    if reply.status == StatusCode::UNAUTHORIZED {
        headers.insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
    }
    if let Some(wait) = reply.extra.wait {
        let seconds = wait.as_secs_f64().ceil().max(1.0) as u64;
        headers.insert(header::RETRY_AFTER, seconds.into());
    }
    response
}

async fn check_and_run(
    app: &Arc<App>,
    route: Route,
    peer: Peer,
    parts: Parts,
    body: &mut Option<Incoming>,
    seen: &mut Seen,
) -> Step<Reply> {
    let (_, method, role) = route.rules();
    // Without this check, a page in a browser could reach the server under a name of its own.
    let is_known = if peer.is_socket {
        guard::is_socket_host(&parts.uri, &parts.headers)
    } else {
        app.hosts.allow(&parts.uri, &parts.headers, peer.local)
    };
    if (role.is_some() || route == Route::Join) && !is_known {
        let reply = Reply::error(Code::WRONG_HOST, "the server does not know this host name");
        return Err(reply.hint(
            "use the address of the server, such as http://127.0.0.1:7600. The owner can permit a \
             name: honk serve --host NAME",
        ));
    }
    if parts.method != method {
        return Err(Reply::error(Code::METHOD, &format!("use {method}")));
    }
    // Only a browser sends an origin. No page of a browser has a reason to be here.
    if parts.headers.contains_key(header::ORIGIN) {
        return Err(Reply::error(Code::FORBIDDEN, "a web page cannot use this server"));
    }
    if route == Route::Join {
        let (reply, name) = app.join(peer, body).await?;
        seen.name = Some(name);
        return Ok(reply);
    }
    // The library drops this function when the client goes away.
    let cancel = Arc::<AtomicBool>::default();
    let _stop = StopOnDrop(Arc::clone(&cancel));
    let (_here, gone) = watch::channel(());
    let mut client = None;
    let mut request_place = None;
    if let Some(needed) = role {
        let token = login(app, peer.from, &parts, seen)?;
        let role = role_of(&parts, &token)?;
        let user = app.limits.user(&token.id, role == Role::Admin);
        seen.name = Some(token.name.clone());
        seen.user = Some(Arc::clone(&user));
        // Each token can ask what it is, and each person can sign and renew the own keys.
        let is_for_all = matches!(route, Route::Info | Route::Sign | Route::Renew);
        if !role.permits(needed) && !is_for_all {
            let message = format!("this needs a token with the role {needed:?}").to_lowercase();
            return Err(Reply::error(Code::FORBIDDEN, &message));
        }
        if let Some(wait) = app.limits.count(&user) {
            let message = "this token sends too many requests";
            return Err(Reply::error(Code::RATE_LIMITED, message).wait(wait));
        }
        match route {
            // A wrong address must not cost the upload of a file.
            Route::GetFile => drop(api::address(&parts)?),
            Route::PutFile => drop(api::target(&parts)?),
            _ if parts.uri.query().is_some() => {
                // The text can be a secret, so it is not in the answer.
                let message = "this address has no parameters after a question mark";
                return Err(Reply::error(Code::INVALID_REQUEST, message));
            }
            _ => {}
        }
        request_place = app.limits.take(&user, Kind::Requests, 1).await;
        if request_place.is_none() {
            return Err(Reply::busy());
        }
        let is_owner = role == Role::Admin;
        let sight = token.sight();
        let stops = vec![Arc::clone(&cancel), Arc::clone(&app.is_stopping)];
        let name = token.name.clone();
        let (token, schema_turn) = (Arc::new(token), user.schema_turn.clone());
        let has_rights: HasRights = {
            let (app, token) = (Arc::clone(app), Arc::clone(&token));
            Arc::new(move || app.has_rights(&token))
        };
        let author = Author {
            name,
            is_owner,
            can_set_rules: false,
            sight,
            stops,
            has_rights: Some(has_rights),
        };
        let (token, meanings) = (Some(token), user.meanings.clone());
        client = Some(Client { author, role, token, cancel, schema_turn, meanings });
    }
    if request_check(&parts.headers).is_err() {
        let message =
            "Honk-Request-Check must be there one time, with 32 of the characters 0-9 and a-f";
        return Err(Reply::error(Code::INVALID_REQUEST, message));
    }
    let token = client.as_ref().and_then(|client| client.token.as_deref());
    let key = Key::read(&parts.headers, route, token, app.db.answer_life().is_some())?;
    let has_key = key.is_some();
    let access = client.as_ref().and_then(|client| client.author.sight.access.clone());
    let checked = role_check::check(app, route, access, key.as_ref(), body).await;
    checked.map_err(|reply| can_be_saved(reply, route, has_key))?;
    let user = seen.user.clone();
    let mut ready = Ready {
        parts,
        body: Bytes::new(),
        held: None,
        file: None,
        load: None,
        user,
        client,
        key,
        gone,
    };
    if let (Route::Load, Some(user), Some(arriving)) = (route, &ready.user, body.as_mut()) {
        let (lines, place) =
            load::read(app, user, arriving).await.map_err(Reply::without_values)?;
        *body = None;
        let open = app.limits.take_bytes(user, Kind::Open, lines.open()).await;
        ready.held = Some(open.ok_or_else(Reply::busy)?);
        ready.load = Some((lines, place));
    } else {
        let user = ready.user.as_deref();
        (ready.body, ready.held, ready.file) = read_body(app, route, body, user).await?;
    }
    let user = ready.client.as_ref().and_then(|client| client.token.clone());
    let cancel = ready.client.as_ref().map(|client| Arc::clone(&client.cancel));
    // A client that goes away must not stop a request halfway: its place would be free too early.
    let mut task = {
        let app = Arc::clone(app);
        tokio::spawn(async move {
            let _request_place = request_place;
            app.run(route, ready).await
        })
    };
    let has_rights = || user.as_ref().is_none_or(|user| app.has_rights(user));
    let reply = loop {
        match tokio::time::timeout(LOOK, &mut task).await {
            Ok(done) => break done.unwrap_or_else(|_| Err(Reply::crashed())),
            // A long query of a user that is gone stops. A write stops too, or it is saved.
            Err(_) if !has_rights() => {
                cancel.iter().for_each(|cancel| cancel.store(true, Ordering::Relaxed));
            }
            Err(_) => {}
        }
    };
    // The client of a write must learn what was saved. All others get no data of before.
    let is_write = matches!(route, Route::Write | Route::Load | Route::PutFile | Route::Mcp);
    // A person can take away a right of their own, or renew the key of this request.
    let is_own = matches!(route, Route::ChangeUsers | Route::Renew);
    if !is_write && !is_own && !has_rights() {
        return Err(Reply::other_rights());
    }
    reply.map_err(|reply| can_be_saved(reply, route, has_key))
}

/// Tells the client of a write what to do after an error of the server.
fn can_be_saved(reply: Reply, route: Route, has_key: bool) -> Reply {
    let is_write = matches!(route, Route::Write | Route::Load | Route::PutFile | Route::Mcp);
    if is_write && reply.status == StatusCode::INTERNAL_SERVER_ERROR {
        return reply.hint(if has_key {
            "a write can be saved or not: send it again with the same Idempotency-Key"
        } else {
            "a write can be saved or not: look at the data before you repeat it"
        });
    }
    reply
}

/// Finds the token of a request. Many wrong ones from one network must wait.
fn login(app: &Arc<App>, from: IpAddr, parts: &Parts, seen: &mut Seen) -> Step<Signed> {
    let mut values = parts.headers.get_all(header::AUTHORIZATION).iter();
    // With two of them, a proxy and this server could look at different ones.
    let value = values.next().filter(|_| values.next().is_none());
    let secret = value.and_then(|value| value.to_str().ok()).and_then(|value| {
        let (scheme, secret) = value.split_once(' ')?;
        scheme.eq_ignore_ascii_case("bearer").then_some(secret.trim())
    });
    let found = secret.and_then(|secret| {
        app.users.find(secret).unwrap_or_else(|error| {
            log::error(&format!("{error:#}"));
            None
        })
    });
    if let Some(token) = found {
        keep_day(app, &token);
        return Ok(token);
    }
    if let Some(wait) = app.logins.failed(network(from), Instant::now()) {
        seen.is_silent = true;
        return Err(Reply::error(Code::RATE_LIMITED, "too many wrong tokens").wait(wait));
    }
    let message = "send one valid token: Authorization: Bearer hnk_...";
    Err(Reply::error(Code::UNAUTHORIZED, message))
}

/// The role for this request: the one of the token, or less when the client wants that.
fn role_of(parts: &Parts, token: &Signed) -> Step<Role> {
    let mut values = parts.headers.get_all(MOST_ROLE).iter();
    let Some(value) = values.next() else { return Ok(token.role) };
    if value.as_bytes() != b"write" || values.next().is_some() {
        let message = "Honk-Most can be there one time, with the value write";
        return Err(Reply::error(Code::INVALID_REQUEST, message));
    }
    Ok(if token.role == Role::Admin { Role::Write } else { token.role })
}

/// Writes the day of the first request of a day into the file of the users. The request does not wait,
/// and all requests together use one thread for it.
fn keep_day(app: &Arc<App>, token: &Signed) {
    if !app.users.note_day(token, Instant::now()) {
        return;
    }
    let app = Arc::clone(app);
    tokio::task::spawn_blocking(move || {
        if let Err(error) = app.users.save_days() {
            log::error(&format!("cannot save the day of a user, next try in a minute: {error:#}"));
        }
    });
}

/// Reads the body, and reserves its place in the memory. The body stays in `slot` when the server
/// does not take all of it.
async fn read_body(
    app: &App,
    route: Route,
    slot: &mut Option<Incoming>,
    user: Option<&User>,
) -> Step<(Bytes, Option<Place>, Option<Growing>)> {
    let Some(body) = slot.as_mut() else { return Err(Reply::crashed()) };
    // Without this check, a client without a token could take the memory for all requests.
    let Some(user) = user.filter(|_| route.has_body()) else {
        if body.is_end_stream() {
            return Ok((Bytes::new(), None, None));
        }
        return Err(Reply::error(Code::REQUEST_TOO_LARGE, "this request has no body"));
    };
    let is_file = route == Route::PutFile;
    let (max, time) = match route {
        Route::PutFile => (MAX_FILE, FILE_TIME),
        Route::Mcp => (mcp::MAX_MESSAGE, BODY_TIME),
        _ => (app.limits.request_bytes, BODY_TIME),
    };
    let too_large = || {
        let message = format!("a request can have {} MiB", max >> 20);
        let reply = Reply::error(Code::REQUEST_TOO_LARGE, &message);
        if max < MAX_REQUEST && route != Route::Mcp {
            return reply.hint(&format!(
                "send it in parts of at most {max} bytes. With --memory 512 or more, the server \
                 takes {} MiB",
                MAX_REQUEST >> 20
            ));
        }
        if route != Route::Mcp {
            return reply;
        }
        reply.hint(
            "write fewer records in one call. A larger file or many records go through /v1/file \
             and /v1/write",
        )
    };
    let size = body.size_hint();
    if size.lower() > max as u64 {
        return Err(too_large());
    }
    let most = size.upper().map_or(max, |n| n.min(max as u64) as usize);
    let mut memory = Growing::new(is_file, most);
    // The system gives the memory of this list only when the bytes arrive.
    let mut bytes = Vec::with_capacity(size.exact().map_or(0, |n| n as usize));
    let mut end = tokio::time::Instant::now() + time;
    let mut part_end = tokio::time::Instant::now() + PART_TIME;
    let mut part_start = 0;
    loop {
        let frame = tokio::time::timeout_at(part_end.min(end), body.frame()).await;
        let Some(frame) = frame.map_err(|_| late())? else { break };
        let broken = |_| Reply::error(Code::INVALID_REQUEST, "the body is not complete");
        let Ok(data) = frame.map_err(broken)?.into_data() else { continue };
        let len = bytes.len() + data.len();
        if len > most {
            return Err(too_large());
        }
        let wait = tokio::time::Instant::now();
        if !app.limits.grow(user, &mut memory, len).await {
            return Err(Reply::busy());
        }
        // The client is not late when it waited for the server.
        let now = tokio::time::Instant::now();
        end += now - wait;
        part_end += now - wait;
        bytes.extend_from_slice(&data);
        if len - part_start >= MIN_PART {
            (part_start, part_end) = (len, now + PART_TIME);
        }
    }
    *slot = None;
    if is_file {
        return Ok((bytes.into(), None, Some(memory)));
    }
    // Only a complete request gets the memory that its JSON needs.
    let size = if route == Route::Mcp {
        limits::open_size(2 * bytes.len(), 2 * errors::check_agent(&bytes)?)
    } else {
        let values = errors::check_request(&bytes, app.limits.request_values)?;
        limits::open_size(bytes.len(), values)
    };
    let open = app.limits.take_bytes(user, Kind::Open, size).await;
    Ok((bytes.into(), Some(open.ok_or_else(Reply::busy)?), None))
}

fn late() -> Reply {
    Reply::error(Code::REQUEST_TIMEOUT, "the request did not arrive in time")
}

/// A client that still sends does not see the answer when the connection closes.
async fn take_rest(mut body: Incoming) {
    let all = async {
        let mut left = MAX_REST;
        while let Some(Ok(frame)) = body.frame().await {
            let size = frame.data_ref().map_or(0, Bytes::len);
            let Some(rest) = left.checked_sub(size) else { break };
            left = rest;
        }
    };
    let _ = tokio::time::timeout(REST_TIME, all).await;
}
