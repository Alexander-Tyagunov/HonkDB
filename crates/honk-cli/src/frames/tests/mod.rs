//! Attacks on the program for frames, with a real database server behind it.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::collections::BTreeSet;
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use honk_core::{Database, Field, Role, Type, Writer};
use serde_json::{Value as Json, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
#[cfg(unix)]
use tokio::net::{UnixListener, UnixStream};
use tokio::task::{AbortHandle, JoinSet};

use super::api::App;
use super::commands::{self, Origin};
use super::definition::{Folder, Id};
use super::pause;
use crate::serve::socket::Socket;
#[cfg(windows)]
use crate::test_windows::{PermissionsExt, UnixListener, UnixStream};
use crate::users;
use crate::web::identity::SOCKET;
use crate::web::memory::Memory;
use crate::web::ports::Ports;
use crate::web::tests::dir::Dir;
use crate::web::tests::{Answer, listen, new_dir, read, request};

mod added;
mod attacks;
mod check;
mod computed;
mod data;
mod files;
mod frames_of_files;
mod notes;
mod patterns;
mod readings;
mod renamed;
mod secrets;

const WEBSITE: &str = "https://shop.example";
/// It is in each hidden record.
const HIDDEN: &str = "secret";
const READS: &str = "read orders where region != \"secret\"";
/// More than the time in which the program finds a lost token or a lost server.
const LONG: Duration = Duration::from_secs(5);

/// Everything that clients sent to the database server.
type Seen = Arc<Mutex<Vec<u8>>>;

struct Frames {
    port: u16,
    dir: Dir,
    db: Database,
    path: PathBuf,
    folder: Folder,
    app: Arc<App>,
    program: AbortHandle,
    seen: Seen,
    proxy: AbortHandle,
    tasks: JoinSet<()>,
}

/// A published frame, and what the server of its website has.
#[derive(Clone)]
struct Published {
    id: Id,
    key: String,
}

fn insert(writer: &mut Writer<'_>, region: &str, count: usize) -> honk_core::Result<()> {
    for total in 0..count {
        let order = json!({ "region": region, "total": total, "weight": total * 2 });
        writer.insert_json("orders", order.as_object().unwrap())?;
    }
    Ok(())
}

fn roles(rule: &str) -> Vec<Role> {
    vec![Role { name: "viewer".into(), rule: rule.into() }]
}

/// The number of orders in each region.
fn bars() -> Json {
    plot("bars", Some("region"))
}

fn plot(kind: &str, x: Option<&str>) -> Json {
    // Only bars can have another order than their groups.
    let is_bars = ["bars", "grouped", "stacked", "shares"].contains(&kind);
    let order = if is_bars { "largest" } else { "natural" };
    json!({
        "kind": "plot", "of": { "collection": "orders" }, "has_blocks": false,
        "plot": {
            "kind": kind, "x": x, "y": null, "bucket": null, "split": null, "measure": "count",
            "field": null, "order": order, "limit": null,
        },
    })
}

fn records() -> Json {
    json!({
        "kind": "records", "collection": "orders", "axes": ["total", "weight", "id"],
        "color": "region", "layout": "space",
    })
}

fn prepared(title: &str, shows: &Json) -> Json {
    json!({
        "format": 1, "title": title, "website": WEBSITE, "refresh_minutes": 60,
        "is_rounded": false, "shows": shows,
    })
}

impl Frames {
    /// The regions have 10, 8 and 6 orders, and a hidden one has 20.
    async fn start() -> Self {
        Self::start_with(&[("north", 10), ("south", 8), ("west", 6)]).await
    }

    async fn start_with(regions: &'static [(&'static str, usize)]) -> Self {
        let dir = new_dir();
        let path = dir.join("shop.honk");
        let db = Database::create(&path).unwrap();
        db.change(move |writer| {
            let fields = vec![
                Field::new("region", Type::String),
                Field::new("total", Type::Int),
                Field::new("weight", Type::Int),
            ];
            writer.create_collection("orders", fields)?;
            for (region, count) in regions {
                insert(writer, region, *count)?;
            }
            insert(writer, HIDDEN, 20)?;
            writer.set_roles(roles(READS))
        })
        .unwrap();
        let mut tasks = JoinSet::new();
        let (send, ready) = tokio::sync::oneshot::channel();
        let behind = dir.join("server");
        tasks.spawn(crate::serve::run_for_test(db.clone(), path.clone(), behind, send));
        ready.await.unwrap();
        let seen = Seen::default();
        let proxy = tasks.spawn(proxy(listen(&dir.join("run")), dir.join("server"), seen.clone()));
        let folder = Folder::open(&dir.join("frames")).unwrap();
        fs::create_dir(dir.join("downloads")).unwrap();
        let (port, app, program) = start_program(&folder, &mut tasks).await;
        Self { port, dir, db, path, folder, app, program, seen, proxy, tasks }
    }

    /// The program for frames ends and starts again, with nothing in its memory.
    async fn restart(&mut self) {
        self.program.abort();
        // Only one program can have the socket.
        until("the program does not end", async || self.program.is_finished()).await;
        (self.port, self.app, self.program) = start_program(&self.folder, &mut self.tasks).await;
    }

    fn stop_server(&self) {
        self.proxy.abort();
        #[cfg(unix)]
        fs::remove_file(self.dir.join("run").join(SOCKET)).unwrap();
    }

    fn start_server(&mut self) {
        let listener = listen(&self.dir.join("run"));
        let (to, seen) = (self.dir.join("server"), self.seen.clone());
        self.proxy = self.tasks.spawn(proxy(listener, to, seen));
    }

    fn set_role(&self, rule: &str) {
        let roles = roles(rule);
        self.db.change(move |writer| writer.set_roles(roles.clone())).unwrap();
    }

    /// Makes a token for the role `viewer` in a private file.
    fn token(
        &self,
        name: &str,
        role: users::Role,
        only: Option<&str>,
        days: Option<u16>,
    ) -> PathBuf {
        let secret = users::add_app(&self.path, name, role, only, days).unwrap();
        let file = self.dir.join(format!("{name}.token"));
        fs::write(&file, secret).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        file
    }

    fn origin(&self, token_file: PathBuf) -> Origin {
        Origin { socket: Some(self.dir.join("run")), token_file: Some(token_file) }
    }

    fn write(&self, name: &str, prepared: &Json) {
        let path = self.dir.join("downloads").join(format!("{name}.json"));
        fs::write(path, prepared.to_string()).unwrap();
    }

    /// Publishes as an owner does, with the command. The name of the token is the one of the file.
    async fn publish(&self, name: &str, prepared: &Json) -> Published {
        let token = self.token(name, users::Role::Write, Some("viewer"), Some(1));
        self.try_publish(name, prepared, token, "yes").await.unwrap()
    }

    async fn try_publish(
        &self,
        name: &str,
        prepared: &Json,
        token: PathBuf,
        answer: &'static str,
    ) -> anyhow::Result<Published> {
        self.write(name, prepared);
        let (folder, from) = (self.folder.clone(), self.origin(token));
        let (name, downloads) = (name.to_owned(), self.dir.join("downloads"));
        // The command waits for the server, so it cannot run on the threads of this test.
        let work = move || {
            let ask = &mut |_: &str| Ok(answer.to_owned());
            commands::publish(&folder, &name, Some(&downloads), from, ask)
        };
        let id = tokio::task::spawn_blocking(work).await.unwrap()?;
        let key = self.key(&id);
        Ok(Published { id, key })
    }

    /// Publishes something else in a frame, with the command and a file from [`Self::write`].
    async fn change(&self, id: &Id, name: &'static str) {
        let (folder, id) = (self.folder.clone(), id.to_string());
        let downloads = self.dir.join("downloads");
        let work = move || {
            let ask = &mut |_: &str| Ok("yes".to_owned());
            commands::change(&folder, &id, name, Some(&downloads), Origin::default(), ask)
        };
        tokio::task::spawn_blocking(work).await.unwrap().unwrap();
    }

    fn file(&self, id: &Id, end: &str) -> PathBuf {
        self.dir.join("frames").join(format!("{id}.{end}"))
    }

    fn key(&self, id: &Id) -> String {
        fs::read_to_string(self.file(id, "key")).unwrap().trim().to_owned()
    }

    fn host(&self) -> String {
        format!("frames.localhost:{}", self.port)
    }

    async fn raw(&self, request: &str) -> Answer {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).await.unwrap();
        let mut bytes = Vec::new();
        // The server can answer and close before it has the complete request.
        let _ = stream.write_all(request.as_bytes()).await;
        let _ = stream.read_to_end(&mut bytes).await;
        read(&bytes)
    }

    /// Sends a request to the socket for the server of the website.
    async fn raw_socket(&self, request: &str) -> Answer {
        let mut stream = UnixStream::connect(self.folder.path().join(SOCKET)).await.unwrap();
        let mut bytes = Vec::new();
        let _ = stream.write_all(request.as_bytes()).await;
        let _ = stream.read_to_end(&mut bytes).await;
        read(&bytes)
    }

    async fn page(&self, id: &Id) -> Answer {
        self.raw(&request("GET", &format!("/frame/{id}"), &self.host(), "", "")).await
    }

    /// The server of the website asks for a pass.
    async fn ask_pass(&self, id: &Id, key: &str, head: &str) -> Answer {
        let head = format!("Authorization: Bearer {key}\r\n{head}");
        let body = json!({ "frame": id.to_string() }).to_string();
        self.raw_socket(&request("POST", "/pass", SOCKET, &head, &body)).await
    }

    async fn pass(&self, frame: &Published) -> String {
        let answer = self.ask_pass(&frame.id, &frame.key, "").await;
        assert_eq!(answer.status, 200, "{}", answer.body);
        let address = answer.json()["address"].as_str().unwrap().to_owned();
        let (page, pass) = address.split_once('#').unwrap();
        assert_eq!(page, format!("http://{}/frame/{}", self.host(), frame.id));
        pass.to_owned()
    }

    /// Sends what the page of a frame sends.
    async fn post(&self, path: &str, session: &str, body: &Json) -> Answer {
        let head = format!(
            "Origin: http://{}\r\nSec-Fetch-Site: same-origin\r\nAuthorization: Bearer {session}\r\n",
            self.host()
        );
        self.raw(&request("POST", path, &self.host(), &head, &body.to_string())).await
    }

    async fn swap(&self, id: &Id, pass: &str) -> Answer {
        self.post("/session", "", &json!({ "frame": id.to_string(), "pass": pass })).await
    }

    /// Opens the frame as a reader of the website.
    async fn open(&self, frame: &Published) -> String {
        let pass = self.pass(frame).await;
        let answer = self.swap(&frame.id, &pass).await;
        assert_eq!(answer.status, 200, "{}", answer.body);
        answer.json()["session"].as_str().unwrap().to_owned()
    }

    async fn data(&self, id: &Id, session: &str) -> Answer {
        let body = json!({ "frame": id.to_string(), "width": 600, "height": 400 });
        self.post("/data", session, &body).await
    }

    async fn check(&self, id: &Id, session: &str) -> Answer {
        self.check_result(id, session, &json!(0)).await
    }

    /// Asks if a page may still show the result with this number.
    async fn check_result(&self, id: &Id, session: &str, number: &Json) -> Answer {
        let body = json!({ "frame": id.to_string(), "result": number });
        self.post("/check", session, &body).await
    }

    /// The numbers for a new reader, who must get them.
    async fn numbers(&self, frame: &Published) -> String {
        let session = self.open(frame).await;
        let answer = self.data(&frame.id, &session).await;
        assert_eq!(answer.status, 200, "{}", answer.body);
        answer.body
    }

    /// Waits until a frame shows numbers again. The clock goes on, so no try is in a pause.
    async fn comes_back(&self, frame: &Published) -> Answer {
        let start = Instant::now();
        loop {
            self.app.results.clock.go(pause::MOST);
            let answer = self.data(&frame.id, &self.open(frame).await).await;
            if answer.status == 200 {
                return answer;
            }
            assert!(start.elapsed() < LONG, "the frame does not come back: {}", answer.body);
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
    }

    /// The database server gets a new query for the next reader.
    async fn numbers_again(&self, frame: &Published) -> String {
        self.app.results.end(&frame.id);
        self.numbers(frame).await
    }

    /// The addresses that the database server got a request for.
    fn asked(&self) -> BTreeSet<String> {
        let seen = self.seen.lock().unwrap();
        let text = String::from_utf8_lossy(&seen);
        let lines = text.lines().filter_map(|line| line.strip_suffix(" HTTP/1.1"));
        // The body before a request can be on the same line.
        lines.map(|line| line.rsplit(['}', '\n']).next().unwrap().to_owned()).collect()
    }
}

async fn start_program(folder: &Folder, tasks: &mut JoinSet<()>) -> (u16, Arc<App>, AbortHandle) {
    let (socket, ports) = (Socket::new(folder.path()).await.unwrap(), Ports::open(0).unwrap());
    let port = ports.port();
    let app = Arc::new(App::new(folder.clone(), port, Memory::new(super::MEMORY)));
    let (own, folder) = (Arc::clone(&app), folder.clone());
    let program = tasks.spawn(async move {
        super::serve(ports, socket, &own, folder, std::future::pending()).await.unwrap();
    });
    (port, app, program)
}

/// Passes each connection on to the database server and keeps what the client sent. All connections
/// end together with it.
async fn proxy(listener: UnixListener, to: PathBuf, seen: Seen) {
    let mut connections = JoinSet::new();
    loop {
        let (from, _) = listener.accept().await.unwrap();
        let (to, seen) = (to.join(SOCKET), seen.clone());
        connections.spawn(async move {
            let to = UnixStream::connect(to).await.unwrap();
            let ((mut client, mut answers), (mut server, mut asks)) =
                (from.into_split(), to.into_split());
            let up = async {
                let mut bytes = [0; 4096];
                while let Ok(size @ 1..) = client.read(&mut bytes).await {
                    seen.lock().unwrap().extend_from_slice(&bytes[..size]);
                    if asks.write_all(&bytes[..size]).await.is_err() {
                        break;
                    }
                }
                let _ = asks.shutdown().await;
            };
            let down = async {
                let _ = tokio::io::copy(&mut server, &mut answers).await;
                let _ = answers.shutdown().await;
            };
            tokio::join!(up, down);
        });
    }
}

/// Waits until something is true. It fails after [`LONG`].
async fn until(what: &str, mut is_true: impl AsyncFnMut() -> bool) {
    let start = Instant::now();
    while !is_true().await {
        assert!(start.elapsed() < LONG, "{what}");
        // A session has only some requests for each second.
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
}
