//! Attacks on a web server in this process, with a real database server behind it.
//!
//! The names WEB-01 to WEB-27 are the rules in `docs/security/rules.md`.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::collections::HashMap;
use std::env::consts::EXE_EXTENSION;
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use honk_core::{Database, History, Writer};
use serde_json::{Value as Json, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional};
use tokio::net::{TcpListener, TcpStream};
#[cfg(unix)]
use tokio::net::{UnixListener, UnixStream};
use tokio::task::JoinSet;

use self::dir::Dir;
use super::accounts::{self, Accounts};
use super::api::App;
use super::clock::Hands;
use super::guard::Site;
use super::identity::{SOCKET, Server};
use super::memory::Memory;
use super::ports::Ports;
use super::proofs::Browser;
use super::upload::{Files, Turn};
use super::upstream::Upstream;
use super::{MEMORY, serve};
#[cfg(windows)]
use crate::test_windows::{PermissionsExt, UnixListener, UnixStream};
use crate::token::{self, hex};
use crate::users;

mod answers;
mod databases;
#[cfg_attr(unix, path = "../../tests/common/dir.rs")]
#[cfg_attr(windows, path = "../../tests/common/dir_windows.rs")]
pub mod dir;
mod ends;
mod file_limits;
mod file_races;
mod files;
mod identity;
mod language;
#[cfg(unix)]
mod limits;
mod new_fields;
mod plots;
mod plots_of_files;
mod record_files;
mod rename;
mod requests;
mod review;
mod roles;
mod second_review;
mod sign_in;
#[cfg(unix)]
mod stops;
mod views;

const PASSWORD: &str = "correct horse battery";

const LABEL: &str = "0123456789abcdef0123456789abcdef";

struct Web {
    port: u16,
    app: Arc<App>,
    dir: Dir,
    db: PathBuf,
    app_accounts: Accounts,
    /// The database that the server has open. The owner changes it without the web.
    database: Database,
    /// The clock of the web server.
    hands: Hands,
    /// The database server answers a new connection after this number of milliseconds.
    delay: Arc<AtomicU32>,
    false_answer: Arc<FalseAnswer>,
    before_write: BeforeWrite,
    /// The servers stop with it.
    _tasks: JoinSet<()>,
}

/// An answer: the status, the head in lower case, and the body.
pub struct Answer {
    pub status: u16,
    pub headers: HashMap<String, Vec<String>>,
    pub body: String,
}

impl Answer {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|all| all.first()).map(String::as_str)
    }

    pub fn json(&self) -> Json {
        serde_json::from_str(&self.body).unwrap()
    }

    /// The name and the value of a cookie that the answer sets.
    fn cookie(&self, end: &str) -> Option<String> {
        let all = self.headers.get("set-cookie")?;
        let pair = |line: &String| line.split(';').next().unwrap().to_owned();
        all.iter().map(pair).find(|pair| pair.split('=').next().unwrap().ends_with(end))
    }
}

/// A person at a browser.
struct Person {
    browser: Browser,
    cookie: String,
    known: String,
    proof: String,
    /// The value that names the session.
    session: String,
}

impl Person {
    fn head(&self) -> String {
        format!("{}X-Honk-Proof: {}\r\n", self.named(), self.proof)
    }

    /// The cookie and the name of its session, without a proof.
    fn named(&self) -> String {
        format!("Cookie: {}\r\nX-Honk-Session: {}\r\n", self.cookie, self.session)
    }
}

impl Web {
    async fn start() -> Self {
        Self::start_with(program()).await
    }

    /// `program` reads and writes the files.
    async fn start_with(program: PathBuf) -> Self {
        Self::start_of(program, |_| Ok(())).await
    }

    /// `prepare` adds to the database before a server has it.
    async fn start_of(
        program: PathBuf,
        prepare: impl Fn(&mut Writer<'_>) -> honk_core::Result<()> + Send + Sync + 'static,
    ) -> Self {
        let dir = new_dir();
        let path = dir.join("shop.honk");
        let db = Database::create(&path).unwrap();
        db.change(move |writer| {
            let fields = json!([{ "name": "name", "type": "string", "required": true }]);
            writer.create_collection("items", serde_json::from_value(fields).unwrap())?;
            writer.set_history(Some(History { days: None }))?;
            prepare(writer)
        })
        .unwrap();
        for (name, role) in [("anna", "write"), ("bo", "read")] {
            accounts::add(&path, name, role, 1, PASSWORD).unwrap();
        }
        let mut tasks = JoinSet::new();
        let (send, ready) = tokio::sync::oneshot::channel();
        let behind = dir.join("server");
        let database = db.clone();
        tasks.spawn(crate::serve::run_for_test(db, path.clone(), behind.clone(), send));
        ready.await.unwrap();
        let socket = dir.join("run");
        let delay = Arc::new(AtomicU32::new(0));
        let false_answer = Arc::new(FalseAnswer::default());
        let before_write = BeforeWrite::default();
        let (wait, other) = (Arc::clone(&delay), Arc::clone(&false_answer));
        let first = Arc::clone(&before_write);
        tasks.spawn(bridge(listen(&socket), behind.join(SOCKET), wait, other, first));

        let ports = Ports::open(0).unwrap();
        let port = ports.port();
        let upstream = Upstream::new(Server::socket(socket).unwrap());
        let (site, memory) = (Site::new(port, Some(LABEL)), Memory::new(MEMORY));
        let (files, hands) = (Files::new(program), Hands::running());
        let app = App::new(site, Accounts::of(&path), upstream, memory, files, hands.clock());
        let app = Arc::new(app);
        let shared = Arc::clone(&app);
        tasks.spawn(async move {
            serve(ports, None, shared, std::future::pending()).await.unwrap();
        });
        let app_accounts = Accounts::of(&path);
        Self {
            port,
            app,
            app_accounts,
            database,
            hands,
            dir,
            db: path,
            delay,
            false_answer,
            before_write,
            _tasks: tasks,
        }
    }

    fn origin(&self) -> String {
        format!("http://{}", self.host())
    }

    fn host(&self) -> String {
        format!("{LABEL}.localhost:{}", self.port)
    }

    /// Sends exactly this text.
    async fn raw(&self, request: impl AsRef<[u8]>) -> Answer {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).await.unwrap();
        let mut bytes = Vec::new();
        // The server can answer and close before it has the complete request.
        let _ = stream.write_all(request.as_ref()).await;
        let _ = stream.read_to_end(&mut bytes).await;
        read(&bytes)
    }

    /// Sends what a browser sends from the page of the app.
    async fn post(&self, path: &str, head: &str, body: &str) -> Answer {
        let origin = self.origin();
        let head = format!("Origin: {origin}\r\nSec-Fetch-Site: same-origin\r\n{head}");
        self.raw(&request("POST", path, &self.host(), &head, body)).await
    }

    async fn call(&self, person: &Person, path: &str, body: &Json) -> Answer {
        self.post(path, &person.head(), &body.to_string()).await
    }

    async fn try_sign_in(&self, name: &str, password: &str, head: &str) -> (Answer, Browser) {
        let browser = Browser::new();
        let public = hex(&browser.public());
        let body = json!({ "name": name, "password": password, "browser": public });
        (self.post("/api/sign-in", head, &body.to_string()).await, browser)
    }

    async fn sign_in(&self, name: &str) -> Person {
        let (answer, browser) = self.try_sign_in(name, PASSWORD, "").await;
        assert_eq!(answer.status, 200, "{}", answer.body);
        Person {
            browser,
            cookie: answer.cookie(&self.port.to_string()).unwrap(),
            known: answer.cookie("-browser").unwrap(),
            proof: answer.json()["proof"].as_str().unwrap().to_owned(),
            session: answer.json()["session"].as_str().unwrap().to_owned(),
        }
    }

    async fn is_signed_in(&self, person: &Person) -> bool {
        let answer = self.call(person, "/api/me", &json!({})).await;
        assert!([200, 401].contains(&answer.status), "{}", answer.body);
        answer.status == 200
    }
}

pub fn request(method: &str, path: &str, host: &str, head: &str, body: &str) -> String {
    let is_file = ["/api/import", "/api/file-change"].contains(&path);
    let kind = if is_file { "octet-stream" } else { "json" };
    format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\
         Content-Type: application/{kind}\r\nContent-Length: {}\r\n{head}\r\n{body}",
        body.len()
    )
}

pub fn read(bytes: &[u8]) -> Answer {
    let text = String::from_utf8_lossy(bytes);
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or_default();
    let mut headers: HashMap<String, Vec<String>> = HashMap::new();
    for (name, value) in head.lines().skip(1).filter_map(|line| line.split_once(": ")) {
        headers.entry(name.to_lowercase()).or_default().push(value.to_owned());
    }
    let status = head.get(9..12).map_or(0, |status| status.parse().unwrap());
    Answer { status, headers, body: body.to_owned() }
}

/// Cargo puts the program in a directory above the tests. How far depends on the version of Cargo.
fn program() -> PathBuf {
    let test = std::env::current_exe().unwrap();
    let programs =
        test.ancestors().skip(2).map(|dir| dir.join("honk").with_extension(EXE_EXTENSION));
    programs
        .into_iter()
        .find(|path| path.is_file())
        .expect("run `cargo test` for the whole package")
}

pub fn new_dir() -> Dir {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let next = NEXT.fetch_add(1, Ordering::Relaxed);
    // The usual directory for tests has a path that is too long for a socket.
    let temp = if cfg!(unix) { "/tmp".into() } else { std::env::temp_dir() };
    Dir::new(temp.join(format!("honk-web-{}-{next}", std::process::id())))
}

/// Makes the directory and the socket as `honk serve` must make them.
pub fn listen(dir: &Path) -> UnixListener {
    fs::create_dir_all(dir).unwrap();
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
    UnixListener::bind(dir.join(SOCKET)).unwrap()
}

/// Runs one time, after the web server sent a write and before the database server gets it.
type BeforeWrite = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;

/// Passes each connection on to the socket of the server, so that a test can slow it down, give it a
/// false answer, or change something before a write.
async fn bridge(
    listener: UnixListener,
    to: PathBuf,
    delay: Arc<AtomicU32>,
    false_answer: Arc<FalseAnswer>,
    before_write: BeforeWrite,
) {
    loop {
        let (mut from, _) = listener.accept().await.unwrap();
        let delay = Duration::from_millis(delay.load(Ordering::Relaxed).into());
        let text = false_answer.text.lock().unwrap().clone();
        if let Some(text) = text {
            false_answer.count.fetch_add(1, Ordering::Relaxed);
            let mut bytes = [0; 4096];
            assert_ne!(from.read(&mut bytes).await.unwrap(), 0);
            from.write_all(with_check(&text, &bytes).as_bytes()).await.unwrap();
            // An end with bytes that nobody read could throw the answer away.
            tokio::spawn(async move { from.read_to_end(&mut Vec::new()).await });
            continue;
        }
        let (to, before_write) = (to.clone(), Arc::clone(&before_write));
        tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            let mut to = UnixStream::connect(to).await.unwrap();
            if before_write.lock().unwrap().is_some() {
                let mut bytes = [0; 4096];
                let size = from.read(&mut bytes).await.unwrap();
                // Each write has a new connection, so its head comes first.
                let is_write = ["PUT /v1/file?", "POST /v1/write "]
                    .iter()
                    .any(|start| bytes.starts_with(start.as_bytes()));
                let work = if is_write { before_write.lock().unwrap().take() } else { None };
                if let Some(work) = work {
                    work();
                }
                to.write_all(&bytes[..size]).await.unwrap();
            }
            let _ = copy_bidirectional(&mut from, &mut to).await;
        });
    }
}

/// Adds the two headers with which the server shows that an answer is for this request. An answer
/// that has one of them already stays as it is.
fn with_check(answer: &str, request: &[u8]) -> String {
    if answer.contains("Honk-") {
        return answer.to_owned();
    }
    let request = String::from_utf8_lossy(request);
    let check = request.split("Honk-Request-Check: ").nth(1).unwrap().get(..32).unwrap();
    let head = format!("\r\nHonk-Api-Version: 1\r\nHonk-Request-Check: {check}\r\n");
    answer.replacen("\r\n", &head, 1)
}

/// What a new connection gets in place of the answer of the database server.
#[derive(Default)]
struct FalseAnswer {
    text: Mutex<Option<String>>,
    /// The number of connections that got it.
    count: AtomicU32,
}
