//! The start page with real sign-ins and sessions, and without processes: a task carries the messages.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use honk_connections::Origin;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{TryRecvError, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value as Json, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::oneshot;
use tokio::task::JoinSet;
use zeroize::Zeroizing;

use super::link::{Link, Roles};
use super::message::{self, Down, Given, Up};
use super::page::{API, END_TIME, Home, Way};
use super::sign_ins::{self, SignIns};
use crate::token::{hash, hex, random};
use crate::web::clock::Hands;
use crate::web::databases::{Databases, Shown};
use crate::web::guard::Site;
use crate::web::listen;
use crate::web::ports::Ports;
use crate::web::proofs::Browser;
use crate::web::secret::ServerToken;
use crate::web::sessions::{IDLE, LONGEST, Sessions};
use crate::web::tests::{Answer, read, request};

mod ring;
mod users;

const LABEL: &str = "0123456789abcdef0123456789abcdef";
const NAMES: [&str; 2] = ["shop", "office"];

/// The process of a database.
struct Db {
    link: Arc<Link>,
    sessions: Arc<Sessions>,
    /// It does not read and does not answer.
    hangs: Arc<AtomicBool>,
}

struct All {
    home: Arc<Home>,
    dbs: Vec<Db>,
    hands: Hands,
    port: u16,
    _tasks: JoinSet<()>,
}

/// A browser that is signed in at the start page.
struct Person {
    browser: Browser,
    cookie: String,
    head: String,
}

impl All {
    fn start() -> Self {
        Self::with([Way::Token, Way::Token], None)
    }

    /// With the ways to the users of the databases, and the roles in a file.
    fn with(ways: [Way; 2], roles: Option<&Arc<dyn Roles>>) -> Self {
        let hands = Hands::still();
        let ports = Ports::open(0).unwrap();
        let port = ports.port();
        let shown = |at: usize| Shown {
            name: NAMES[at].into(),
            origin: Origin::Local,
            address: Some(format!("http://{LABEL}.localhost:{}/", at + 1)),
        };
        let site = Site::new(port, Some(LABEL));
        let shown = ways.into_iter().enumerate().map(|(at, way)| (shown(at), way)).collect();
        let (home, sides) = Home::new(site, "web-view", "secret", shown, hands.clock());
        let mut tasks = JoinSet::new();
        let mut dbs = Vec::new();
        for (at, mut side) in sides.into_iter().enumerate() {
            let sessions = Arc::new(Sessions::new(hands.clock()));
            let (out, lines) = sync_channel::<String>(256);
            let lines = Mutex::new(lines);
            let password = Zeroizing::new(String::new());
            let databases = Arc::<Databases>::default();
            let (own, roles) = (Arc::clone(&sessions), roles.cloned());
            let link = Link::new("web-view".into(), password, out, own, databases, roles);
            let (link, hangs) = (Arc::new(link), Arc::new(AtomicBool::new(false)));
            dbs.push(Db { link: Arc::clone(&link), sessions, hangs: Arc::clone(&hangs) });
            let (home, kill) = (Arc::clone(&home), Arc::clone(&side.kill));
            tasks.spawn(async move {
                let carry = async {
                    loop {
                        tokio::task::yield_now().await;
                        if hangs.load(Ordering::SeqCst) {
                            continue;
                        }
                        while let Ok(message) = side.messages.try_recv() {
                            let line = message::line(&message).unwrap();
                            link.hear(Down::read(line.as_bytes()).unwrap()).unwrap();
                        }
                        let line = lines.lock().unwrap().try_recv();
                        match line {
                            Ok(line) => home.hear(at, Up::read(line.as_bytes()).unwrap()),
                            Err(TryRecvError::Empty) => {}
                            Err(TryRecvError::Disconnected) => return,
                        }
                    }
                };
                tokio::select! {
                    () = carry => {}
                    () = kill.notified() => {}
                }
                home.gone(at);
            });
        }
        let served = Arc::clone(&home);
        tasks.spawn(async move {
            listen::run(ports, None, &served, std::future::pending()).await.unwrap();
        });
        Self { home, dbs, hands, port, _tasks: tasks }
    }

    fn origin(&self) -> String {
        format!("http://{LABEL}.localhost:{}", self.port)
    }

    async fn raw(&self, text: &str) -> Answer {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).await.unwrap();
        stream.write_all(text.as_bytes()).await.unwrap();
        let mut bytes = Vec::new();
        let _ = stream.read_to_end(&mut bytes).await;
        read(&bytes)
    }

    async fn post(&self, path: &str, head: &str, body: &Json) -> Answer {
        let head = format!("Origin: {}\r\nSec-Fetch-Site: same-origin\r\n{head}", self.origin());
        let host = format!("{LABEL}.localhost:{}", self.port);
        self.raw(&request("POST", path, &host, &head, &body.to_string())).await
    }

    async fn sign_in(&self) -> Person {
        let browser = Browser::new();
        let public = hex(&browser.public());
        let body = json!({ "name": "web-view", "password": "secret", "browser": public });
        let answer = self.post("/api/sign-in", "", &body).await;
        assert_eq!(answer.status, 200, "{}", answer.body);
        let line = answer.header("set-cookie").unwrap();
        assert!(line.contains("; HttpOnly; SameSite=Strict"));
        let cookie = line.split(';').next().unwrap().to_owned();
        let text = |name: &str| answer.json()[name].as_str().unwrap().to_owned();
        let head = format!(
            "Cookie: {cookie}\r\nX-Honk-Session: {}\r\nX-Honk-Proof: {}\r\n",
            text("session"),
            text("proof")
        );
        Person { browser, cookie, head }
    }

    async fn open(&self, person: &Person, database: usize, flow: &str) -> Answer {
        self.post("/api/open", &person.head, &json!({ "database": database, "flow": flow })).await
    }

    /// The page of a database brings a code, as `App::enter` does it.
    async fn enter(&self, at: usize, code: &str, secret: &str) -> bool {
        let given = self.dbs[at].link.take(code.to_owned(), secret.to_owned()).await;
        given.is_some_and(|given| self.begin(at, &given))
    }

    fn begin(&self, at: usize, given: &Given) -> bool {
        let Db { link, sessions, .. } = &self.dbs[at];
        let token = ServerToken::new(Zeroizing::new("hnk_1".into())).unwrap();
        let start = || {
            let (version, rights) = ("1".into(), "write".into());
            sessions.start("web-view", version, rights, token, Vec::new(), Some(given)).unwrap()
        };
        link.start(given, start).is_some()
    }

    /// Opens a database for a person, as a browser does it.
    async fn visit(&self, person: &Person, at: usize) -> bool {
        let secret = new_secret();
        let answer = self.open(person, at, &hash(&secret)).await;
        assert_eq!(answer.status, 200, "{}", answer.body);
        let answer = answer.json();
        assert_eq!(answer["address"], format!("http://{LABEL}.localhost:{}/", at + 1));
        self.enter(at, answer["code"].as_str().unwrap(), &secret).await
    }

    /// The number of the sessions at each database.
    fn sessions(&self) -> [usize; 2] {
        [0, 1].map(|at| self.dbs[at].sessions.uses().len())
    }

    fn later(&self, seconds: u64) {
        self.hands.at(Duration::from_secs(seconds));
    }
}

fn new_secret() -> String {
    hex(&random::<32>().unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn one_sign_in_opens_each_database_and_one_sign_out_closes_all() {
    let all = All::start();
    let person = all.sign_in().await;
    assert!(all.visit(&person, 0).await && all.visit(&person, 1).await);
    assert_eq!(all.sessions(), [1, 1]);
    // At the start page.
    assert_eq!(all.post("/api/sign-out", &person.head, &json!({})).await.status, 200);
    assert_eq!(all.sessions(), [0, 0]);
    assert_eq!(all.post("/api/databases", &person.head, &json!({})).await.status, 401);
    // At the page of a database.
    let person = all.sign_in().await;
    let other = all.sign_in().await;
    assert!(all.visit(&person, 0).await && all.visit(&person, 1).await);
    let sign_in = all.dbs[0].sessions.uses().into_keys().next().unwrap();
    assert!(all.visit(&other, 1).await);
    assert!(all.dbs[0].link.leave(&sign_in).await);
    assert_eq!(all.sessions(), [0, 1], "the other browser stays");
    assert_eq!(all.open(&person, 0, &new_secret()).await.status, 401);
    assert_eq!(all.post("/api/databases", &other.head, &json!({})).await.status, 200);
    // A database cannot end a sign-in that it does not know.
    let sign_in = all.dbs[1].sessions.uses().into_keys().next().unwrap();
    assert!(all.dbs[0].link.leave(&sign_in).await);
    assert_eq!(all.sessions(), [0, 1]);
}

#[tokio::test(flavor = "multi_thread")]
async fn each_route_needs_its_page_and_its_session() {
    let all = All::start();
    let person = all.sign_in().await;
    let bodies = json!({ "database": 0, "flow": new_secret() });
    for path in API {
        let answer = all.post(path, "", &bodies).await;
        let expected = if path == "/api/sign-in" || path == "/api/resume" { 400 } else { 401 };
        assert_eq!(answer.status, expected, "{path}");
        // The cookie alone gives only a text to sign.
        let answer = all.post(path, &format!("Cookie: {}\r\n", person.cookie), &bodies).await;
        assert_eq!(answer.status == 200, path == "/api/challenge", "{path}");
        let host = format!("{LABEL}.localhost:{}", all.port);
        for (host, origin) in [
            (host.as_str(), "http://evil.example".to_owned()),
            (host.as_str(), all.origin().replace(&all.port.to_string(), "1")),
            ("localhost", all.origin()),
        ] {
            let head = format!("Origin: {origin}\r\n{}", person.head);
            let text = request("POST", path, host, &head, &bodies.to_string());
            assert!([403, 421].contains(&all.raw(&text).await.status), "{path} {host} {origin}");
        }
    }
    for wrong in [
        json!({}),
        json!({ "database": 2, "flow": new_secret() }),
        json!({ "database": -1, "flow": new_secret() }),
        json!({ "database": 0, "flow": "x" }),
        json!({ "database": 0, "flow": new_secret(), "address": "http://evil.example/" }),
    ] {
        assert_eq!(all.post("/api/open", &person.head, &wrong).await.status, 400, "{wrong}");
    }
    let public = hex(&person.browser.public());
    for (name, password) in [("web-view", "Secret"), ("web-view", ""), ("anna", "secret")] {
        let body = json!({ "name": name, "password": password, "browser": public });
        assert_eq!(all.post("/api/sign-in", "", &body).await.status, 401);
    }
    let get = async |path: &str| {
        all.raw(&request("GET", path, &format!("{LABEL}.localhost:{}", all.port), "", "")).await
    };
    for path in [
        "/",
        "/home.js",
        "/saved.js",
        "/connection.js",
        "/cloud.js",
        "/session.js",
        "/ui.js",
        "/app.css",
        "/inter.ttf",
        "/mark.svg",
    ] {
        let answer = get(path).await;
        assert_eq!(answer.status, 200, "{path}");
        assert_eq!(answer.header("cross-origin-opener-policy"), Some("same-origin"));
        assert_eq!(answer.header("referrer-policy"), Some("no-referrer"));
        assert_eq!(answer.header("x-frame-options"), Some("DENY"));
    }
    for path in ["/app.js", "/workspace.js", "/?a=1", "/api/databases"] {
        assert_eq!(get(path).await.status, 404, "{path}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_continues_only_with_the_key_of_its_browser() {
    let all = All::start();
    let person = all.sign_in().await;
    let cookie = format!("Cookie: {}\r\n", person.cookie);
    for (browser, status) in [(&Browser::new(), 401), (&person.browser, 200)] {
        let asked = all.post("/api/challenge", &cookie, &json!({})).await.json();
        let challenge = asked["challenge"].as_str().unwrap();
        let signature = hex(&browser.sign(&all.origin(), challenge));
        let body = json!({ "challenge": challenge, "signature": signature });
        assert_eq!(all.post("/api/resume", &cookie, &body).await.status, status);
        assert_eq!(all.post("/api/resume", &cookie, &body).await.status, 401, "one time");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn too_many_codes_must_wait() {
    let all = All::start();
    let person = all.sign_in().await;
    let status = async |at| all.open(&person, at, &new_secret()).await.status;
    assert_eq!((status(0).await, status(0).await, status(1).await), (200, 429, 200));
    for second in 1..=8 {
        all.later(second);
        assert_eq!(status(0).await, 200, "{second}");
    }
    all.later(20);
    assert_eq!(status(1).await, 429, "ten in a minute");
    all.later(61);
    assert_eq!(status(1).await, 200);
    // An end takes the oldest one when there are too many.
    let all = All::start();
    let first = all.sign_in().await;
    assert!(all.visit(&first, 0).await);
    for second in 0..sign_ins::MOST {
        all.later(second as u64 + 1);
        all.sign_in().await;
    }
    while all.sessions() != [0, 0] {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(all.post("/api/databases", &first.head, &json!({})).await.status, 401);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_use_of_one_page_keeps_all_open_and_the_time_ends_all() {
    let all = All::start();
    let person = all.sign_in().await;
    assert!(all.visit(&person, 0).await && all.visit(&person, 1).await);
    let sign_in = all.dbs[0].sessions.uses().into_keys().next().unwrap();
    let step = IDLE.as_secs() - 60;
    let mut at = 0;
    while at + step < LONGEST.as_secs() {
        at += step;
        all.later(at);
        // Only the page of the first database is in use.
        all.dbs[0].sessions.used_at(&sign_in, all.hands.clock().now());
        all.dbs[0].link.report();
        let now = all.hands.clock().now();
        while all.dbs[1].sessions.uses().get(&sign_in) != Some(&now) {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        all.home.sweep();
        all.dbs.iter().for_each(|db| db.sessions.sweep());
        assert_eq!(all.sessions(), [1, 1], "{at}");
    }
    // Each database ends its session by itself too, as old as the sign-in is.
    all.later(LONGEST.as_secs());
    all.dbs[0].sessions.sweep();
    assert_eq!(all.sessions(), [0, 1]);
    all.home.sweep();
    while all.sessions() != [0, 0] {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_late_report_of_a_use_does_not_come_too_late() {
    let all = All::start();
    let person = all.sign_in().await;
    assert!(all.visit(&person, 0).await);
    let sign_in = all.dbs[0].sessions.uses().into_keys().next().unwrap();
    all.later(IDLE.as_secs() - 1);
    all.dbs[0].sessions.used_at(&sign_in, all.hands.clock().now());
    all.later(IDLE.as_secs() + 3);
    all.home.sweep();
    // The proof of the page is too old by now, so this asks without it.
    let can_open = || {
        let (mut state, now) = all.home.lock();
        state.sign_ins.open(&sign_in, 1, &new_secret(), now).unwrap().is_ok()
    };
    assert!(!can_open(), "not without the report");
    all.dbs[0].link.report();
    while !can_open() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    all.later(2 * IDLE.as_secs() + 60);
    all.home.sweep();
    while all.sessions() != [0, 0] {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_database_that_hangs_is_stopped_at_a_sign_out() {
    let all = All::start();
    let person = all.sign_in().await;
    assert!(all.visit(&person, 0).await && all.visit(&person, 1).await);
    all.dbs[1].hangs.store(true, Ordering::SeqCst);
    let start = Instant::now();
    assert_eq!(all.post("/api/sign-out", &person.head, &json!({})).await.status, 200);
    assert!(start.elapsed() >= END_TIME, "it had its time");
    let person = all.sign_in().await;
    let list = all.post("/api/databases", &person.head, &json!({})).await.json();
    assert_eq!(list["databases"][1]["address"], Json::Null);
    assert!(list["databases"][0]["address"].is_string());
    assert_eq!(all.open(&person, 1, &new_secret()).await.status, 409);
    assert!(all.visit(&person, 0).await, "the other database goes on");
}

/// After its end, another program can have its port and show a false sign-in.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_goes_only_to_a_start_page_that_answers_now() {
    let all = All::start();
    let link = &all.dbs[1].link;
    assert_eq!(link.home().await, Some((format!("{}/", all.origin()), 1)));
    all.dbs[1].hangs.store(true, Ordering::SeqCst);
    assert_eq!(link.home().await, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_export_needs_a_yes_at_the_start_page() {
    let all = All::start();
    let person = all.sign_in().await;
    let ask =
        async |at: usize| all.post("/api/confirm", &person.head, &json!({ "database": at })).await;
    assert_eq!(ask(0).await.status, 400, "no session there");
    let secret = new_secret();
    let code =
        all.open(&person, 0, &hash(&secret)).await.json()["code"].as_str().unwrap().to_owned();
    let given = all.dbs[0].link.take(code, secret).await.unwrap();
    let token = ServerToken::new(Zeroizing::new("hnk_1".into())).unwrap();
    let sessions = &all.dbs[0].sessions;
    let issued = sessions
        .start("web-view", "1".into(), "write".into(), token, Vec::new(), Some(&given))
        .unwrap();
    let needs = || sessions.peek(&issued.cookie).unwrap().needs_password;
    assert!(!needs());
    // The time is short in tests.
    all.later(10);
    assert!(needs());
    assert_eq!(ask(0).await.status, 200);
    while needs() {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
}

/// The lock: a code that is used during a sign-out gives no session that stays.
#[tokio::test(flavor = "multi_thread")]
async fn a_code_and_a_sign_out_at_the_same_time_leave_no_session() {
    let all = Arc::new(All::start());
    let mut entered = 0;
    for round in 0..200_u32 {
        let person = all.sign_in().await;
        let secret = new_secret();
        let answer = all.open(&person, 0, &hash(&secret)).await.json();
        let code = answer["code"].as_str().unwrap().to_owned();
        let (go, going) = oneshot::channel::<()>();
        let other = Arc::clone(&all);
        let enters = tokio::spawn(async move {
            going.await.unwrap();
            other.enter(0, &code, &secret).await
        });
        go.send(()).unwrap();
        tokio::time::sleep(Duration::from_micros((round % 20 * 25).into())).await;
        assert_eq!(all.post("/api/sign-out", &person.head, &json!({})).await.status, 200);
        entered += usize::from(enters.await.unwrap());
        assert_eq!(all.sessions(), [0, 0], "{round}");
    }
    println!("{entered} of 200 sessions started before the sign-out");
}

/// What `one-login-model.py` says about a code, written without the program: it opens a session for its own
/// database, with the secret of its own tab, one time, for 30 seconds, and only before the end of its sign-in.
#[derive(Default)]
struct Model {
    now: u64,
    /// The start and the end of each sign-in.
    people: Vec<(u64, bool)>,
    codes: Vec<ModelCode>,
    /// The person and the database.
    sessions: Vec<(usize, usize)>,
}

struct ModelCode {
    person: usize,
    database: usize,
    tab: usize,
    start: u64,
    is_used: bool,
}

/// Compares the program with the model for all ways of five steps, and for long random ones.
#[tokio::test]
async fn the_program_and_the_model_agree() {
    let mut ways: Vec<Vec<usize>> = vec![vec![]];
    for _ in 0..5 {
        let longer = |way: &Vec<usize>| {
            (0..STEPS).map(|step| [way.as_slice(), &[step]].concat()).collect::<Vec<_>>()
        };
        ways = ways.iter().flat_map(longer).collect();
    }
    let mut number = 7_u64;
    ways.extend((0..3000).map(|_| {
        let next = |_| {
            number =
                number.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963);
            (number >> 33) as usize % STEPS
        };
        (0..60).map(next).collect()
    }));
    let secrets = [new_secret(), new_secret()];
    let mut sessions = 0;
    for way in &ways {
        sessions += walk(way, &secrets);
    }
    println!("{} ways, {sessions} sessions", ways.len());
    assert!(sessions > 1000);
}

const STEPS: usize = 11;

fn walk(way: &[usize], secrets: &[String; 2]) -> usize {
    let (mut real, mut model) = (SignIns::default(), Model::default());
    let hands = Hands::still();
    let clock = hands.clock();
    let (mut cookies, mut codes, mut ids) = (Vec::new(), Vec::new(), HashMap::new());
    let mut live: Vec<(String, usize)> = Vec::new();
    let mut count = 0;
    for &step in way {
        // Long enough for the wait between two codes.
        model.now += 7;
        hands.at(Duration::from_secs(model.now));
        let now = clock.now();
        match step {
            // A person signs in. There are at most two of them here.
            0 => {
                if model.people.len() < 2 {
                    let (issued, over) = real.start(Vec::new(), now).unwrap();
                    assert!(over.is_empty());
                    let id = real.find(&issued.cookie, &issued.proof, now).unwrap();
                    ids.insert(id.clone(), cookies.len());
                    cookies.push(id);
                    model.people.push((model.now, false));
                }
            }
            // The last person who signed in opens a database from a tab.
            1..=4 => {
                let (database, tab) = ((step - 1) / 2, (step - 1) % 2);
                let Some(id) = cookies.last() else { continue };
                let made = real.open(id, database, &hash(&secrets[tab]), now).unwrap();
                let person = cookies.len() - 1;
                let is_over = model.people[person].1;
                assert_eq!(made.is_ok(), !is_over, "{way:?}");
                if let Ok(code) = made {
                    codes.push(code);
                    let start = model.now;
                    model.codes.push(ModelCode { person, database, tab, start, is_used: false });
                }
            }
            // Somebody brings the last code, or the first one, to a database with the secret of a tab.
            5..=8 => {
                let (database, tab) = ((step - 5) / 2, (step - 5) % 2);
                let at = if model.now.is_multiple_of(2) { codes.len().wrapping_sub(1) } else { 0 };
                let Some(code) = codes.get(at) else { continue };
                let given = real.take(database, code, &secrets[tab], now);
                let known = &mut model.codes[at];
                let is_good = !known.is_used
                    && known.database == database
                    && known.tab == tab
                    && model.now - known.start < 30
                    && !model.people[known.person].1;
                // A try also uses a code.
                known.is_used = true;
                assert_eq!(given.is_some(), is_good, "{way:?}");
                if let Some(given) = given {
                    assert_eq!(ids[&given.sign_in], known.person, "{way:?}");
                    model.sessions.push((known.person, database));
                    live.push((given.sign_in, database));
                    count += 1;
                }
            }
            // The first or the last person signs out.
            _ => {
                let person = if step == 9 { 0 } else { cookies.len().wrapping_sub(1) };
                let Some(id) = cookies.get(person) else { continue };
                if let Some(over) = real.end(id) {
                    live.retain(|(id, database)| *id != over.id || !over.at.contains(database));
                }
                model.people[person].1 = true;
                model.sessions.retain(|(other, _)| *other != person);
            }
        }
        let found: Vec<_> = live.iter().map(|(id, database)| (ids[id], *database)).collect();
        assert_eq!(found, model.sessions, "{way:?}");
    }
    count
}
