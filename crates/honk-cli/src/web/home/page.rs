//! The start page itself: its requests, its sign-ins, and the databases behind it.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use aws_lc_rs::constant_time::verify_slices_are_equal;
use honk_core::Timestamp;
use hyper::body::Incoming;
use hyper::header::HeaderMap;
use hyper::http::request::Parts;
use hyper::{Method, Request, Response, StatusCode};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::{Notify, mpsc, watch};
use zeroize::Zeroizing;

use super::message::{Down, Given, Hidden, Up, is_secret};
use super::ring::{Joined, Tokens, locked};
use super::saved::Saved;
use super::sign_ins::{Over, SignIns};
use super::users::Asks;
use crate::log;
use crate::token::{hash, unhex};
use crate::web::api::{self, JSON, body_of, broken, defect, not_valid, nothing, parse, send_page};
use crate::web::clock::{Clock, Moment};
use crate::web::content::Content;
use crate::web::databases::{List, MOST, Shown};
use crate::web::guard::{Site, is_from, is_from_other, origin, proof};
use crate::web::listen::Service;
use crate::web::memory::Memory;
use crate::web::pages::Page;
use crate::web::places::Place;
use crate::web::proofs::Signature;
use crate::web::route::{Reply, Step};
use crate::web::secret::Password;
use crate::web::sessions::session_value;

/// The time for a database to end its sessions. After it, its process is stopped.
pub(super) const END_TIME: Duration = Duration::from_secs(2);
/// The time between two looks at old sign-ins.
const LOOK_AGAIN: Duration = Duration::from_secs(5);
/// The most messages that wait for one database. One that does not read is stopped.
const MOST_WAITING: usize = 256;
/// The rule of a new role can name many collections.
const MOST_BODY: usize = 64 << 10;
/// For the requests that are in the memory at one time.
const MEMORY: usize = 64 << 20;

static PAGES: [Page; 6] = [
    Page::new("/", "text/html; charset=utf-8", include_bytes!("../pages/home.html")),
    Page::new("/home.js", "text/javascript; charset=utf-8", include_bytes!("../pages/home.js")),
    Page::new("/users.js", "text/javascript; charset=utf-8", include_bytes!("../pages/users.js")),
    Page::new("/saved.js", "text/javascript; charset=utf-8", include_bytes!("../pages/saved.js")),
    Page::new(
        "/connection.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../pages/connection.js"),
    ),
    Page::new("/cloud.js", "text/javascript; charset=utf-8", include_bytes!("../pages/cloud.js")),
];
/// The files of the app that this page needs too. There is no other one here.
const SHARED: [&str; 5] = ["/session.js", "/ui.js", "/app.css", "/inter.ttf", "/mark.svg"];

pub struct Home {
    site: Site,
    name: String,
    /// The hash of the password from the private start file.
    password: String,
    memory: Memory,
    clock: Clock,
    state: Mutex<State>,
    /// It changes when a database confirmed an end.
    ended: watch::Sender<()>,
    /// See [`Home::with_ring`].
    pub(super) ring_turn: tokio::sync::Mutex<()>,
    /// The connections that the person saved. `None` when the command opened its databases itself.
    pub(super) saved: Option<Saved>,
}

pub(super) struct State {
    pub sign_ins: SignIns,
    pub databases: Vec<Database>,
    /// The tokens from the key ring, for each sign-in whose person typed its password.
    pub tokens: HashMap<String, Tokens>,
    /// The ends that a database did not confirm yet.
    ending: HashSet<(String, usize)>,
}

pub(super) struct Database {
    pub shown: Shown,
    /// It is `None` when the process is gone.
    pub out: Option<mpsc::Sender<Down>>,
    kill: Arc<Notify>,
    pub way: Way,
    pub asks: Asks,
    /// Names the saved connection.
    pub id: Option<String>,
}

/// How this page reaches the users of a database.
#[derive(Clone)]
pub enum Way {
    File(PathBuf),
    /// A server that this computer joined.
    Joined(Arc<Joined>),
    /// A server with only a token.
    Token,
}

/// What the owner of a process needs for it.
pub struct Side {
    /// The messages for its input.
    pub messages: mpsc::Receiver<Down>,
    /// The process must stop now, without a time to end its work.
    pub kill: Arc<Notify>,
}

impl Database {
    fn new(site: &Site, shown: Shown, way: Way, id: Option<String>) -> (Self, Side) {
        let (out, messages) = mpsc::channel(MOST_WAITING);
        let kill = Arc::new(Notify::new());
        let side = Side { messages, kill: Arc::clone(&kill) };
        let database = Self { shown, out: Some(out), kill, way, asks: Asks::default(), id };
        database.send(Down::Home(site.address()));
        (database, side)
    }

    pub fn send(&self, message: Down) {
        if self.out.as_ref().is_some_and(|out| out.try_send(message).is_err()) {
            self.kill.notify_one();
        }
    }
}

impl State {
    fn tell_list(&self) {
        let databases: Vec<_> = self.databases.iter().map(|one| one.shown.clone()).collect();
        for (here, database) in self.databases.iter().enumerate() {
            database.send(Down::List(List { here, databases: databases.clone() }));
        }
    }

    /// The databases from the key ring, with their places.
    pub fn joined(&self) -> Vec<(usize, Arc<Joined>)> {
        let of = |(at, database): (usize, &Database)| match &database.way {
            Way::Joined(joined) => Some((at, Arc::clone(joined))),
            _ => None,
        };
        self.databases.iter().enumerate().filter_map(of).collect()
    }

    pub fn token(&self, id: &str, database: usize) -> Option<Zeroizing<String>> {
        self.tokens.get(id)?.get(&database).cloned()
    }

    fn is_locked(&self, id: &str, database: usize) -> bool {
        let is_joined = matches!(self.databases[database].way, Way::Joined(_));
        is_joined && self.token(id, database).is_none()
    }

    fn end(&mut self, over: Vec<Over>) -> Vec<String> {
        for Over { id, at } in &over {
            self.tokens.remove(id);
            for &database in at {
                self.ending.insert((id.clone(), database));
                self.databases[database].send(Down::End { sign_in: id.clone() });
            }
        }
        over.into_iter().map(|over| over.id).collect()
    }
}

impl Home {
    /// `shown` has the databases, which all run. Each one gets a [`Side`].
    pub fn new(
        site: Site,
        name: &str,
        password: &str,
        shown: Vec<(Shown, Way)>,
        clock: Clock,
    ) -> (Arc<Self>, Vec<Side>) {
        let (mut databases, mut sides) = (Vec::new(), Vec::new());
        for (shown, way) in shown {
            let (database, side) = Database::new(&site, shown, way, None);
            databases.push(database);
            sides.push(side);
        }
        (Arc::new(Self::with(site, name, password, databases, clock, None)), sides)
    }

    /// The page starts without a database, and has the connections that the person saved.
    pub fn saving(site: Site, name: &str, password: &str, clock: Clock, saved: Saved) -> Arc<Self> {
        Arc::new(Self::with(site, name, password, Vec::new(), clock, Some(saved)))
    }

    fn with(
        site: Site,
        name: &str,
        password: &str,
        databases: Vec<Database>,
        clock: Clock,
        saved: Option<Saved>,
    ) -> Self {
        let state = State {
            sign_ins: SignIns::default(),
            databases,
            tokens: HashMap::new(),
            ending: HashSet::new(),
        };
        state.tell_list();
        Self {
            site,
            name: name.to_owned(),
            password: hash(password),
            memory: Memory::new(MEMORY),
            clock,
            state: Mutex::new(state),
            ended: watch::Sender::new(()),
            ring_turn: tokio::sync::Mutex::new(()),
            saved,
        }
    }

    /// Adds a database that runs now. An older process for the same connection ends first, and this one gets its
    /// place, so a page that is open finds it again.
    pub async fn put(
        &self,
        shown: Shown,
        way: Way,
        id: String,
    ) -> Result<(usize, Side), &'static str> {
        let mut changed = self.ended.subscribe();
        let (database, side) = Database::new(&self.site, shown, way, Some(id));
        loop {
            {
                let mut state = self.lock().0;
                let all = &mut state.databases;
                let same = all.iter().position(|one| one.id == database.id);
                let at = match same {
                    Some(at) if all[at].out.is_some() => {
                        all[at].kill.notify_one();
                        None
                    }
                    Some(at) => Some(at),
                    None if all.len() < MOST => Some(all.len()),
                    // The tokens of the key ring are for a place, so another database cannot have it.
                    None => Some(
                        all.iter()
                            .position(|one| one.out.is_none() && !matches!(one.way, Way::Joined(_)))
                            .ok_or("Too many databases are open. Start honk web-view again.")?,
                    ),
                };
                if let Some(at) = at {
                    if at == all.len() {
                        all.push(database);
                    } else {
                        all[at] = database;
                    }
                    state.tell_list();
                    return Ok((at, side));
                }
            }
            changed.changed().await.map_err(|_| "The start page ended.")?;
        }
    }

    /// The time comes after the lock, so it is never before a time in the list.
    pub(super) fn lock(&self) -> (MutexGuard<'_, State>, Moment) {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        (state, self.clock.now())
    }

    /// Ends old sign-ins, for ever.
    pub async fn look(self: Arc<Self>) {
        loop {
            tokio::time::sleep(LOOK_AGAIN).await;
            self.sweep();
        }
    }

    pub(super) fn sweep(self: &Arc<Self>) {
        let (mut state, now) = self.lock();
        let over = state.sign_ins.sweep(now);
        let ids = state.end(over);
        drop(state);
        self.check_ends(ids);
    }

    /// What a database says. The pipe tells which one it is.
    pub fn hear(self: &Arc<Self>, database: usize, message: Up) {
        let (mut state, now) = self.lock();
        match message {
            Up::Take { ask, code, secret } => {
                let given = state.sign_ins.take(database, &code, &secret, now).map(|given| {
                    let token = state.token(&given.sign_in, database).map(Hidden);
                    Given { token, ..given }
                });
                state.databases[database].send(Down::Taken { ask, given });
            }
            Up::Ping { ask } => state.databases[database].send(Down::Done { ask }),
            Up::Used { sign_in, at } => {
                for other in state.sign_ins.used(&sign_in, database, at, now) {
                    state.databases[other].send(Down::Used { sign_in: sign_in.clone(), at });
                }
            }
            Up::Ended { sign_in } => {
                state.ending.remove(&(sign_in, database));
                self.ended.send_replace(());
            }
            Up::Roles { ask, .. } | Up::RoleAdded { ask, .. } => {
                state.databases[database].asks.answer(ask, message);
            }
            Up::Leave { ask, sign_in } => {
                let is_there = state.sign_ins.is_at(&sign_in, database);
                let over = is_there.then(|| state.sign_ins.end(&sign_in)).flatten();
                state.end(over.into_iter().collect());
                drop(state);
                let home = Arc::clone(self);
                tokio::spawn(async move {
                    // Another page can have ended it a moment ago. This waits for that end too.
                    home.wait_for_end(&sign_in).await;
                    home.lock().0.databases[database].send(Down::Done { ask });
                });
            }
        }
    }

    /// The process of a database is gone, and its sessions with it.
    pub fn gone(&self, database: usize) {
        let mut state = self.lock().0;
        state.databases[database].shown.address = None;
        state.databases[database].out = None;
        state.databases[database].asks = Asks::default();
        state.sign_ins.forget(database);
        state.ending.retain(|(_, other)| *other != database);
        state.tell_list();
        drop(state);
        self.ended.send_replace(());
    }

    /// Stops the databases that do not confirm these ends.
    fn check_ends(self: &Arc<Self>, ids: Vec<String>) {
        for id in ids {
            let home = Arc::clone(self);
            tokio::spawn(async move { home.wait_for_end(&id).await });
        }
    }

    /// Waits until no session of a sign-in is left. A process that does not confirm it is stopped.
    async fn wait_for_end(&self, id: &str) {
        if tokio::time::timeout(END_TIME, self.is_ended(id)).await.is_ok() {
            return;
        }
        log::error("a database did not end its sessions, so its process is stopped");
        self.kill(id);
        self.is_ended(id).await;
    }

    /// Stops the processes that did not confirm the end of a sign-in.
    fn kill(&self, id: &str) {
        let state = self.lock().0;
        for (_, database) in state.ending.iter().filter(|(other, _)| other == id) {
            state.databases[*database].kill.notify_one();
        }
    }

    async fn is_ended(&self, id: &str) {
        let mut ended = self.ended.subscribe();
        while self.lock().0.ending.iter().any(|(other, _)| other == id) {
            if ended.changed().await.is_err() {
                return;
            }
        }
    }

    /// Finds the sign-in of a request with its cookie, its proof and the name of the session.
    fn signed(&self, headers: &HeaderMap) -> Option<String> {
        let cookie = self.site.session(headers)?;
        if !is_from(headers, &session_value(cookie)) {
            return None;
        }
        let (mut state, now) = self.lock();
        state.sign_ins.find(cookie, proof(headers)?, now)
    }

    fn sign_in(self: &Arc<Self>, body: &[u8]) -> Step<Reply> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            name: String,
            password: Password,
            browser: String,
        }
        let Args { name, password, browser } = parse(body)?;
        let public = unhex(&browser).filter(|key| key.len() == 65).ok_or_else(not_valid)?;
        // The password has 128 random bits, so nobody can guess it, and there is no wait after a wrong one.
        let hashed = hash(&password);
        let is_good = verify_slices_are_equal(hashed.as_bytes(), self.password.as_bytes()).is_ok();
        if !is_good || name != self.name {
            let message = "The name or the password is not correct.";
            return Err(Reply::error(StatusCode::UNAUTHORIZED, message));
        }
        let (mut state, now) = self.lock();
        let started = state.sign_ins.start(public, now);
        let (issued, over) = started.map_err(|error| defect(&error))?;
        let ids = state.end(over);
        drop(state);
        self.check_ends(ids);
        let session = session_value(&issued.cookie);
        let body = json!({ "name": name, "proof": issued.proof, "session": session });
        let mut reply = Reply::json(&body);
        reply.cookies.extend(self.site.session_cookie(&issued.cookie));
        Ok(reply)
    }

    fn challenge(&self, headers: &HeaderMap) -> Step<Reply> {
        let over = || Reply { clears: true, ..Reply::signed_out() };
        let cookie = self.site.session(headers).ok_or_else(over)?;
        let (mut state, now) = self.lock();
        let text = state.sign_ins.challenge(cookie, now).map_err(|error| defect(&error))?;
        let session = session_value(cookie);
        Ok(Reply::json(&json!({ "challenge": text.ok_or_else(over)?, "session": session })))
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
        let session = session_value(cookie);
        if is_from_other(headers, &session) {
            return Err(Reply::signed_out());
        }
        let origin = origin(headers);
        let signed = Signature { origin, challenge: &challenge, signature: &signature };
        let (mut state, now) = self.lock();
        let proof = state.sign_ins.resume(cookie, &signed, now).map_err(|error| defect(&error))?;
        let proof = proof.ok_or_else(Reply::signed_out)?;
        Ok(Reply::json(&json!({ "proof": proof, "session": session })))
    }

    /// Makes a code that leads the tab to a database. The address is from the list here, and never from the
    /// request.
    fn open(&self, id: &str, body: &[u8]) -> Step<Reply> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            database: usize,
            flow: String,
        }
        let Args { database, flow } = parse(body)?;
        if !is_secret(&flow) {
            return Err(not_valid());
        }
        let (mut state, now) = self.lock();
        let shown = state.databases.get(database).ok_or_else(not_valid)?.shown.clone();
        let address = shown.address.ok_or_else(|| stopped(&shown.name))?;
        if state.is_locked(id, database) {
            return Err(locked());
        }
        let made = state.sign_ins.open(id, database, &flow, now);
        let code = made
            .map_err(|error| defect(&error))?
            .map_err(|wait| Reply::wait(wait.as_secs() as u32 + 1, "The page opened too often."))?;
        Ok(Reply::json(&json!({ "address": address, "code": code })))
    }

    /// The person permits exports from one database for some time.
    fn confirm(&self, id: &str, body: &[u8]) -> Step<Reply> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            database: usize,
        }
        let Args { database } = parse(body)?;
        let (state, now) = self.lock();
        if !state.sign_ins.is_at(id, database) {
            let message = "This database is not open with this sign-in.";
            return Err(Reply::error(StatusCode::BAD_REQUEST, message));
        }
        state.databases[database].send(Down::Confirmed { sign_in: id.to_owned(), at: now });
        Ok(Reply::json(&json!({ "confirmed": true })))
    }

    fn list(&self) -> Reply {
        let state = self.lock().0;
        let all: Vec<_> = state.databases.iter().map(|database| &database.shown).collect();
        Reply::json(&json!({ "databases": all, "saves": self.saved.is_some() }))
    }

    /// Takes a sign-in away with its codes, and tells its databases.
    fn end(&self, id: &str) {
        let mut state = self.lock().0;
        let over = state.sign_ins.end(id);
        state.end(over.into_iter().collect());
    }

    async fn sign_out(self: &Arc<Self>, id: String) -> Step<Reply> {
        self.end(&id);
        let home = Arc::clone(self);
        // Also when the browser goes away.
        let ends = tokio::spawn(async move { home.wait_for_end(&id).await });
        ends.await.map_err(|_| broken("a sign-out stopped"))?;
        let mut reply = Reply { clears: true, ..Reply::json(&json!({ "signed_out": true })) };
        reply.cookies.extend(self.site.no_session());
        Ok(reply)
    }

    /// Ends the sign-in of a browser that loses its cookies, see `App::end_all_of`.
    fn end_all_of(self: &Arc<Self>, headers: &HeaderMap) {
        let Some(proof) = proof(headers) else { return };
        let (mut state, now) = self.lock();
        let mut over = Vec::new();
        for cookie in self.site.all_sessions(headers) {
            if let Some(id) = state.sign_ins.find(cookie, proof, now) {
                over.extend(state.sign_ins.end(&id));
            }
        }
        let ids = state.end(over);
        drop(state);
        self.check_ends(ids);
    }

    async fn run(self: &Arc<Self>, place: &Place, request: Request<Incoming>) -> Step<Reply> {
        let (parts, body) = request.into_parts();
        self.site.check(&parts, JSON)?;
        let Parts { headers, method, uri, .. } = &parts;
        if uri.query().is_some() {
            return Err(nothing());
        }
        if method == Method::GET {
            return send_page(find(uri.path()).ok_or_else(nothing)?, headers, &body);
        }
        if method != Method::POST || !API.contains(&uri.path()) {
            return Err(nothing());
        }
        self.site.check_cookies(&parts).inspect_err(|_| self.end_all_of(headers))?;
        let read = || body_of(&self.memory, MOST_BODY, body);
        match uri.path() {
            "/api/sign-in" => return self.sign_in(&read().await?),
            "/api/challenge" => return self.challenge(headers),
            "/api/resume" => return self.resume(headers, &read().await?),
            _ => {}
        }
        // The body can come slowly, and the sign-in can end during this.
        let signed = || self.signed(headers).ok_or_else(Reply::signed_out);
        signed()?;
        place.is_signed_in();
        let body = read().await?;
        let id = signed()?;
        match uri.path() {
            "/api/open" => self.open(&id, &body),
            "/api/confirm" => self.confirm(&id, &body),
            "/api/databases" => Ok(self.list()),
            "/api/unlock" => self.unlock(&id, &body).await,
            "/api/users" => self.users(&id, &body).await,
            "/api/change-user" => self.change_user(&body).await,
            "/api/add-role" => self.add_role(&body).await,
            "/api/sign-out" => self.sign_out(id).await,
            "/api/saved" => self.saved().await,
            "/api/connection" => self.connection(&body).await,
            "/api/account" => self.account(&body).await,
            "/api/servers" => self.servers(&body).await,
            "/api/project" => self.project(&body).await,
            "/api/progress" => self.progress(&body),
            "/api/connect" => self.connect(&body).await,
            "/api/save" => self.save(&body).await,
            "/api/forget" => self.forget(&body).await,
            _ => Err(nothing()),
        }
    }
}

pub(super) const API: [&str; 20] = [
    "/api/sign-in",
    "/api/challenge",
    "/api/resume",
    "/api/open",
    "/api/confirm",
    "/api/databases",
    "/api/unlock",
    "/api/users",
    "/api/change-user",
    "/api/add-role",
    "/api/sign-out",
    "/api/saved",
    "/api/connection",
    "/api/account",
    "/api/servers",
    "/api/project",
    "/api/progress",
    "/api/connect",
    "/api/save",
    "/api/forget",
];

fn find(path: &str) -> Option<&'static Page> {
    let own = PAGES.iter().find(|page| page.path == path);
    own.or_else(|| SHARED.contains(&path).then(|| Page::find(path)).flatten())
}

pub(super) fn stopped(name: &str) -> Reply {
    let message = format!("{name} stopped. Start honk web-view again to open it.");
    Reply::error(StatusCode::CONFLICT, &message)
}

impl Service for Home {
    async fn answer(
        self: Arc<Self>,
        from: IpAddr,
        place: Arc<Place>,
        request: Request<Incoming>,
    ) -> Response<Content> {
        let start = Instant::now();
        let path = API.iter().find(|path| **path == request.uri().path());
        let route = path.map_or("page", |path| &path["/api/".len()..]);
        let reply = self.run(&place, request).await.unwrap_or_else(|reply| reply);
        log::line(&json!({
            "time": Timestamp::now().to_string(),
            "from": from.to_canonical().to_string(),
            "page": "start",
            "route": route,
            "status": reply.status.as_u16(),
            "ms": (start.elapsed().as_secs_f64() * 1e5).round() / 100.0,
        }));
        api::respond(&self.site, reply)
    }

    fn end_all(&self) {
        let mut state = self.lock().0;
        let over = state.sign_ins.end_all();
        state.end(over);
    }
}
