//! A server in this process, with clients that behave well and badly.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::fs::{self, File};
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use honk_core::{Database, MAX_FILE, QueryOptions, Schedule, Storage, Value};
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, RootCertStore};
use serde_json::{Value as Json, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};
use tokio_rustls::client::TlsStream;

use super::api::App;
use super::backups::Backups;
use super::clock::Clock;
use super::limits::Limits;
use super::listen::Listeners;
use super::tls::Tls;
use super::{MAX_HEAD, State, serve};
use crate::ring::keys::Keys;
use crate::test_dir::TestDir;
use crate::users::{self, Role, Users};

mod content;
mod contract;
mod disk;
mod documents;
mod export;
mod fields;
mod files;
mod labels;
mod load;
mod mcp;
mod memory;
mod notes;
mod one_rule;
mod parts;
mod people;
mod pictures;
mod planned;
mod queries;
mod removed;
mod repeat;
mod roles;
mod run;
#[cfg(unix)]
mod socket;
mod steps;
mod together;
mod twins;
mod values;
#[cfg(unix)]
mod views;
mod work;

/// The keys of the admin at each server. The admin is a person, because an app can change no role.
static ADMIN: LazyLock<Keys> = LazyLock::new(|| Keys::new().unwrap());

struct Server {
    address: String,
    db: Database,
    tokens: [String; 3],
    stop: Mutex<Option<oneshot::Sender<()>>>,
    task: JoinHandle<State>,
    clock: Clock,
    /// The last one, because Windows removes no open file.
    dir: TestDir,
}

impl Server {
    async fn start() -> Self {
        let dir = new_dir();
        let db = Database::create(dir.join("shop.honk")).unwrap();
        Self::start_with(dir, db, None).await
    }

    async fn start_with(dir: TestDir, db: Database, tls: Option<Tls>) -> Self {
        Self::start_within(dir, db, tls, Limits::new(256 << 20)).await
    }

    async fn start_within(dir: TestDir, db: Database, tls: Option<Tls>, limits: Limits) -> Self {
        let listeners = Listeners::new("127.0.0.1:0".parse().unwrap()).await.unwrap();
        Self::start_on(listeners, dir, db, tls, limits)
    }

    fn start_on(
        listeners: Listeners,
        dir: TestDir,
        db: Database,
        tls: Option<Tls>,
        limits: Limits,
    ) -> Self {
        db.change(|writer| {
            let fields = json!([{ "name": "name", "type": "string", "required": true }]);
            writer.create_collection("items", serde_json::from_value(fields).unwrap())
        })
        .unwrap();
        let path = dir.join("shop.honk");
        let [read, write] = [Role::Read, Role::Write]
            .map(|role| users::add_app(&path, &format!("{role:?}"), role, None, Some(1)).unwrap());
        users::add_admin(&path, "Admin", &ADMIN).unwrap();
        let tokens = [read, write, ADMIN.token.to_string()];
        Self::run(listeners, dir, db, tokens, tls, limits, Clock::default())
    }

    fn run(
        listeners: Listeners,
        dir: TestDir,
        db: Database,
        tokens: [String; 3],
        tls: Option<Tls>,
        limits: Limits,
        clock: Clock,
    ) -> Self {
        let path = dir.join("shop.honk");
        let backups = Some(Backups::new(dir.to_path_buf(), false).unwrap());
        let mut app = App::new(db.clone(), path.clone(), Users::of(&path), limits, backups, None);
        app.clock = clock.clone();
        #[cfg(unix)]
        if dir.join("views").exists() {
            let address = Some("https://views.example.com".into());
            let args = super::views::Args { folder: Some(dir.join("views")), address };
            app.views = super::views::Board::open(args, &db, &path, 64 << 20);
        }
        let address = listeners.addresses().unwrap().first().map(ToString::to_string);
        let (stop, stopped) = oneshot::channel();
        let task = tokio::spawn(async move {
            serve(listeners, tls, app, async { drop(stopped.await) }).await.unwrap()
        });
        Self {
            address: address.unwrap_or_default(),
            db,
            tokens,
            stop: Mutex::new(Some(stop)),
            task,
            clock,
            dir,
        }
    }

    /// Stops the server, and starts another one with the same file, tokens and clock.
    async fn restart(self) -> Self {
        self.restart_after(|_| ()).await
    }

    /// The same, but `work` changes the file while no server has it open.
    async fn restart_after(self, work: impl FnOnce(&Path)) -> Self {
        self.signal_stop();
        let Self { db, tokens, task, clock, dir, .. } = self;
        assert_eq!(task.await.unwrap(), State::Stopping);
        drop(db);
        let end = Instant::now() + Duration::from_secs(10);
        // The thread of the last request can still have the file open.
        let path = dir.join("shop.honk");
        loop {
            match Database::open(&path) {
                Ok(_) => break,
                Err(error) => assert!(Instant::now() < end, "{error}"),
            }
            sleep(Duration::from_millis(20)).await;
        }
        work(&path);
        let db = Database::open(&path).unwrap();
        let listeners = Listeners::new("127.0.0.1:0".parse().unwrap()).await.unwrap();
        Self::run(listeners, dir, db, tokens, None, Limits::new(256 << 20), clock)
    }

    async fn connect(&self) -> TcpStream {
        TcpStream::connect(&self.address).await.unwrap()
    }

    /// Sends one request with the token of a role.
    async fn send(&self, role: Role, method: &str, path: &str, body: &str) -> (u16, String) {
        let token = &self.tokens[role as usize];
        let head = self.login(role) + &self.sign(token, method, path, body).await;
        exchange(self.connect().await, request(method, path, &head, body)).await
    }

    /// The signature of the admin for a change of the rules, or nothing for all other requests.
    async fn sign(&self, token: &str, method: &str, path: &str, body: &str) -> String {
        let is_change = path == "/v1/users" || path == "/v1/write" && body.contains("\"set_");
        if token != ADMIN.token.as_str() || method != "POST" || !is_change {
            return String::new();
        }
        let head = format!("Authorization: Bearer {token}\r\n");
        let answer = exchange(self.connect().await, request("POST", "/v1/sign", &head, "")).await;
        // Without a value, the request itself gets the error of the server.
        let Ok(to_sign) = serde_json::from_str(&answer.1) else { return String::new() };
        let sign = ADMIN.confirm.sign(&to_sign, method, path, body.as_bytes()).unwrap();
        format!("Honk-Signature: {sign}\r\n")
    }

    fn login(&self, role: Role) -> String {
        format!("Authorization: Bearer {}\r\n", self.tokens[role as usize])
    }

    async fn insert(&self, role: Role, name: &str) -> (u16, String) {
        self.send(role, "POST", "/v1/write", &insert(name).to_string()).await
    }

    /// Sets the roles as the owner of the file. Over the network, a role with a user stays.
    fn set_roles(&self, roles: Json) {
        let roles: Vec<honk_core::Role> = serde_json::from_value(roles).unwrap();
        self.db.change(move |writer| writer.set_roles(roles.clone())).unwrap();
    }

    fn count(&self) -> String {
        let result = self.db.query("items | agg n = count()", &QueryOptions::default()).unwrap();
        result.rows[0][0].to_string()
    }

    fn signal_stop(&self) {
        drop(self.stop.lock().unwrap().take());
    }

    async fn stop(self) {
        self.signal_stop();
        assert_eq!(self.task.await.unwrap(), State::Stopping);
    }
}

fn insert(name: &str) -> Json {
    json!({ "changes": [{ "op": "insert", "collection": "items", "record": { "name": name } }] })
}

/// Adds a collection with one file.
fn add_paper(db: &Database) {
    db.change(|writer| {
        let fields = json!([{ "name": "scan", "type": "file" }]);
        writer.create_collection("papers", serde_json::from_value(fields).unwrap())?;
        let page = json!({ "scan": { "name": "März.html", "text": "<script>1</script>" } });
        writer.insert_json("papers", page.as_object().unwrap())
    })
    .unwrap();
}

fn rpc(method: &str, params: &Json) -> String {
    json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }).to_string()
}

fn new_dir() -> TestDir {
    TestDir::new("serve")
}

/// A new file has the name `a.txt` when the head has no other one.
fn request(method: &str, path: &str, head: &str, body: &str) -> String {
    let kind = match method {
        "PUT" if head.contains("Honk-File-Name") => "",
        "PUT" => "Honk-File-Name: a.txt\r\n",
        _ => "Content-Type: application/json\r\n",
    };
    format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\
         {kind}Accept: application/json, text/event-stream\r\n\
         Content-Length: {}\r\n{head}\r\n{body}",
        body.len()
    )
}

/// Returns the status and the body. The status is 0 when the server closes without an answer.
async fn exchange(stream: impl AsyncRead + AsyncWrite, request: impl AsRef<str>) -> (u16, String) {
    let (mut read, mut write) = tokio::io::split(stream);
    let mut bytes = Vec::new();
    // The server can answer and close before it has the complete request.
    let _ =
        tokio::join!(write.write_all(request.as_ref().as_bytes()), read.read_to_end(&mut bytes));
    let text = String::from_utf8(bytes).unwrap();
    let status = text.get(9..12).map_or(0, |status| status.parse().unwrap());
    (status, text.split_once("\r\n\r\n").map_or("", |(_, body)| body).into())
}

#[tokio::test(flavor = "multi_thread")]
async fn each_role_can_do_only_its_part() {
    let server = Server::start().await;
    add_paper(&server.db);
    let query = r#"{"query": "items"}"#;
    let cases = [
        ("GET", "/metrics", "", Role::Admin),
        ("GET", "/v1/describe", "", Role::Read),
        ("GET", "/v1/schema", "", Role::Read),
        ("POST", "/v1/query", query, Role::Read),
        ("POST", "/v1/write", r#"{"changes": []}"#, Role::Write),
        ("POST", "/v1/backup", "", Role::Admin),
        ("GET", "/v1/file?collection=papers&id=1&field=scan", "", Role::Read),
        ("PUT", "/v1/file?collection=papers&id=1&field=scan", "two", Role::Write),
    ];
    for (method, path, body, needed) in cases {
        for role in [Role::Read, Role::Write, Role::Admin] {
            let (status, answer) = server.send(role, method, path, body).await;
            let expected = if role.permits(needed) { 200 } else { 403 };
            assert_eq!(status, expected, "{role:?} {path}: {answer}");
        }
        for head in ["", "Authorization: Bearer hnk_0\r\n", "Authorization: Basic YTpi\r\n"] {
            let answer = exchange(server.connect().await, request(method, path, head, body));
            // After 20 tries, a client with a wrong token must wait.
            assert!([401, 429].contains(&answer.await.0), "{path} {head}");
        }
    }
    // Earlier data can have values that somebody deleted, so it needs the role of the history.
    let history = r#"{"changes": [{"op": "keep_history", "days": 30}]}"#;
    assert_eq!(server.send(Role::Admin, "POST", "/v1/write", history).await.0, 200);
    let earlier = r#"{"query": "items as of today()"}"#;
    for (role, expected) in [(Role::Read, 403), (Role::Write, 200)] {
        let (status, answer) = server.send(role, "POST", "/v1/query", earlier).await;
        assert_eq!(status, expected, "{answer}");
        assert_eq!(answer.contains("cannot read earlier data"), role == Role::Read);
    }
    for path in ["/healthz", "/readyz"] {
        let answer = exchange(server.connect().await, request("GET", path, "", "")).await;
        assert_eq!(answer, (200, "ok\n".into()));
    }
    assert_eq!(server.send(Role::Admin, "GET", "/v1/query", "").await.0, 405);
    assert_eq!(server.send(Role::Admin, "GET", "/../shop.honk", "").await.0, 404);
    let page = format!("Origin: http://a.example\r\n{}", server.login(Role::Admin));
    let answer = exchange(server.connect().await, request("POST", "/v1/query", &page, query));
    assert_eq!(answer.await.0, 403);
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_is_only_a_download() {
    let server = Server::start().await;
    add_paper(&server.db);
    let path = "/v1/file?collection=papers&id=1&field=scan";
    let get = request("GET", path, &server.login(Role::Read), "");
    let mut stream = server.connect().await;
    stream.write_all(get.as_bytes()).await.unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await.unwrap();
    let head = answer.split("\r\n\r\n").next().unwrap().to_lowercase();
    for line in [
        "http/1.1 200 ok",
        "content-type: application/octet-stream",
        "content-disposition: attachment; filename*=utf-8''m%c3%a4rz.html",
        "content-security-policy: default-src 'none'; sandbox",
        "x-content-type-options: nosniff",
    ] {
        assert!(head.lines().any(|l| l == line), "{line}: {head}");
    }
    assert!(answer.ends_with("\r\n\r\n<script>1</script>"));

    // Larger than another request, and one byte more than a file can have.
    let put = async |path: &str, size: usize| {
        server.send(Role::Write, "PUT", path, &"x".repeat(size)).await
    };
    assert_eq!(put(path, 5 << 20).await.0, 200);
    assert_eq!(server.send(Role::Read, "GET", path, "").await.1.len(), 5 << 20);
    assert_eq!(put(path, MAX_FILE + 1).await.0, 413);
    for (wrong, status) in [
        (format!("{path}&name=secret.txt"), 400),
        (format!("{path}&type=text"), 400),
        (format!("{path}9"), 400),
        (path.replace("id=1", "id=9"), 404),
    ] {
        let answer = put(&wrong, 3).await;
        assert_eq!(answer.0, status, "{wrong}: {answer:?}");
        assert!(!answer.1.contains("secret"));
    }
    for name in ["..%2Fa", "a%0D%0ASet-Cookie:%20b", "%00", "%GG", "%FF", "%2E%2E", "a%5Cb", ""] {
        let head = format!("{}Honk-File-Name: {name}\r\n", server.login(Role::Write));
        let answer = exchange(server.connect().await, request("PUT", path, &head, "x")).await;
        assert_eq!(answer.0, 400, "{name}: {answer:?}");
        assert!(answer.1.contains("invalid_request"), "{answer:?}");
    }
    let twice = format!("{}{}", server.login(Role::Write), "Honk-File-Name: a\r\n".repeat(2));
    let answer = exchange(server.connect().await, request("PUT", path, &twice, "x")).await;
    assert_eq!(answer.0, 400);
    assert_eq!(server.send(Role::Read, "GET", "/v1/file?id=1", "").await.0, 400);
    // There is one place for files, and it comes back after each request.
    for _ in 0..10 {
        assert_eq!(server.send(Role::Read, "GET", path, "").await.0, 200);
    }

    // An agent gets a small file as text, and a hint for a large one.
    let place = json!({ "collection": "papers", "id": 1, "field": "scan" });
    let read = rpc("tools/call", &json!({ "name": "read_file", "arguments": place }));
    let answer = server.send(Role::Read, "POST", "/mcp", &read).await.1;
    assert!(answer.contains("is larger than"), "{answer}");
    assert_eq!(put(path, 3).await.0, 200);
    let answer = server.send(Role::Read, "POST", "/mcp", &read).await.1;
    assert!(answer.contains(r#"\"text\":\"xxx\""#), "{answer}");
    // As text, each of these bytes would need six in JSON.
    let answer = server.send(Role::Write, "PUT", path, "\u{1}").await;
    assert_eq!(answer.0, 200);
    let answer = server.send(Role::Read, "POST", "/mcp", &read).await.1;
    assert!(answer.contains(r#"\"content\":\"AQ==\""#), "{answer}");
    server.db.check().unwrap();
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
#[cfg_attr(not(unix), ignore = "the server does not know the free space there")]
async fn a_full_disk_still_permits_reads_and_deletes() {
    let dir = new_dir();
    let db = Database::create(dir.join("shop.honk")).unwrap();
    let item = [Value::Str("a".into())];
    let mut limits = Limits::new(256 << 20);
    limits.disk_reserve = Some(u64::MAX);
    let server = Server::start_within(dir, db, None, limits).await;
    server.db.change(move |writer| writer.insert("items", None, &item)).unwrap();

    let delete = r#"{"op": "delete", "collection": "items", "id": 1}"#;
    let insert = r#"{"op": "insert", "collection": "items", "record": {"name": "b"}}"#;
    let write = async |changes: &str| {
        let body = format!(r#"{{"changes": [{changes}]}}"#);
        server.send(Role::Write, "POST", "/v1/write", &body).await
    };
    for changes in [insert.to_owned(), format!("{delete}, {insert}")] {
        let (status, answer) = write(&changes).await;
        assert_eq!(status, 507, "{answer}");
        assert!(answer.contains("almost full"), "{answer}");
    }
    let call = format!(
        r#"{{"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {{"name": "write", "arguments": {{"changes": [{insert}]}}}}}}"#
    );
    let head =
        format!("{}Accept: application/json, text/event-stream\r\n", server.login(Role::Write));
    let answer = exchange(server.connect().await, request("POST", "/mcp", &head, &call)).await;
    assert!(answer.1.contains("almost full"), "{answer:?}");
    let query = r#"{"query": "items | agg count()"}"#;
    let count = async || server.send(Role::Read, "POST", "/v1/query", query).await.1;
    assert!(count().await.contains(r#"[["1"]]"#));
    assert_eq!(write(delete).await.0, 200);
    assert!(count().await.contains(r#"[["0"]]"#));
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_query_stops_and_the_others_continue() {
    let dir = new_dir();
    let db = Database::create(dir.join("shop.honk")).unwrap();
    let mut limits = Limits::new(256 << 20);
    limits.query_time = Duration::ZERO;
    let server = Server::start_within(dir, db, None, limits).await;
    server
        .db
        .change(|writer| {
            for _ in 0..1000 {
                writer.insert("items", None, &[Value::Str("a".into())])?;
            }
            Ok(())
        })
        .unwrap();
    // The server looks at the clock after some rows, so a short query always ends.
    for _ in 0..20 {
        let long = r#"{"query": "items | where name != \"b\" | sort name | take 1"}"#;
        let (status, answer) = server.send(Role::Read, "POST", "/v1/query", long).await;
        assert_eq!(status, 422, "{answer}");
        assert!(answer.contains("the query took more than"), "{answer}");
        let short = r#"{"query": "items | take 1"}"#;
        assert_eq!(server.send(Role::Read, "POST", "/v1/query", short).await.0, 200);
    }
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_query_uses_the_time_zone_of_the_database_or_its_own() {
    let server = Server::start().await;
    let write = r#"{"changes": [
        {"op": "set_time_zone", "zone": "Europe/Berlin"},
        {"op": "create_collection", "collection": "visits",
         "fields": [{"name": "start", "type": "timestamp"}]},
        {"op": "insert", "collection": "visits", "record": {"start": "2027-01-01T00:30"}}
    ]}"#;
    let (status, answer) = server.send(Role::Write, "POST", "/v1/write", write).await;
    assert_eq!(status, 200, "{answer}");
    let (_, schema) = server.send(Role::Read, "GET", "/v1/describe", "").await;
    assert!(schema.contains("time zone: Europe/Berlin"), "{schema}");
    for (zone, status, part) in [
        ("null", 200, r#"[["2026-12-31T23:30:00Z","2027"]]"#),
        ("\"UTC\"", 200, r#"[["2026-12-31T23:30:00Z","2026"]]"#),
        ("\"Mars/Base\"", 400, "unknown time zone"),
    ] {
        let query =
            format!(r#"{{"query": "visits | select start, y = year(start)", "zone": {zone}}}"#);
        let (got, answer) = server.send(Role::Read, "POST", "/v1/query", &query).await;
        assert_eq!(got, status, "{answer}");
        assert!(answer.contains(part), "{answer}");
    }
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_write_follows_the_rules_and_shows_the_defaults() {
    let server = Server::start().await;
    let write = async |changes: Json| {
        let body = json!({ "changes": changes }).to_string();
        server.send(Role::Write, "POST", "/v1/write", &body).await
    };
    let (status, body) = write(json!([
        { "op": "create_collection", "collection": "users", "fields": [
            { "name": "email", "type": "string", "unique": true },
            { "name": "plan", "type": "string", "default": "free" }
        ] },
        { "op": "insert", "collection": "users", "record": { "email": "a@x" } },
        { "op": "insert", "collection": "users", "record": { "email": "b@x", "plan": "pro" } }
    ]))
    .await;
    let wanted = concat!(
        r#"{"committed":true,"inserted_ids":["1","2"],"types":{"users":{"plan":"string"}},"#,
        r#""defaults":[{"collection":"users","id":"1","record":{"plan":"free"}}]}"#
    );
    assert_eq!((status, body.as_str()), (200, wanted));
    let (status, body) = write(json!([
        { "op": "set_rules", "collection": "users", "field": "plan", "required": true },
        { "op": "insert", "collection": "users", "record": { "email": "a@x", "plan": "pro" } }
    ]))
    .await;
    assert_eq!(status, 409);
    assert!(body.contains("users 1 and users 3 have the same 'email'"), "{body}");
    let text = server.send(Role::Read, "GET", "/v1/describe", "").await.1;
    assert!(text.contains("email: string, unique\n  plan: string = \"free\"\n"), "{text}");
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dry_run_shows_the_records_and_saves_nothing() {
    let server = Server::start().await;
    let write = async |role, dry_run: bool, changes: Json| {
        let body = json!({ "changes": changes, "dry_run": dry_run }).to_string();
        server.send(role, "POST", "/v1/write", &body).await
    };
    let create = json!([
        { "op": "create_collection", "collection": "goods",
          "fields": [{ "name": "name", "type": "string" }, { "name": "price", "type": "decimal" }],
          "computed": [{ "name": "double", "expression": "price * 2" }] },
        { "op": "insert", "collection": "goods", "record": { "name": "Lamp", "price": "19.9" } },
        { "op": "insert", "collection": "goods", "record": { "name": "Desk", "price": "80" } }
    ]);
    let (status, body) = write(Role::Write, true, create.clone()).await;
    assert_eq!(status, 200, "{body}");
    let wanted = r#""before":null,"after":{"name":"Lamp","price":"19.9","double":"39.8"}"#;
    assert!(body.contains(wanted), "{body}");
    assert_eq!(write(Role::Write, false, create).await.0, 200);

    let changes = json!([
        { "op": "update", "collection": "goods", "id": 1, "record": { "price": "24.5" } },
        { "op": "delete", "collection": "goods", "id": 2 },
        { "op": "insert", "collection": "goods", "record": { "name": "Cup" } }
    ]);
    assert_eq!(write(Role::Read, true, changes.clone()).await.0, 403);
    let (status, body) = write(Role::Write, true, changes).await;
    let wanted = concat!(
        r#"{"committed":false,"dry_run":true,"#,
        r#""types":{"goods":{"double":"decimal","name":"string","price":"decimal"}},"records":["#,
        r#"{"collection":"goods","id":"1","before":{"price":"19.9","double":"39.8"},"#,
        r#""after":{"price":"24.5","double":"49"}},"#,
        r#"{"collection":"goods","id":"2","before":{"name":"Desk","price":"80","double":"160"},"after":null},"#,
        r#"{"collection":"goods","id":"3","before":null,"after":{"name":"Cup","price":null,"double":null}}"#,
        r#"],"more":0}"#
    );
    assert_eq!((status, body.as_str()), (200, wanted));

    let many: Vec<_> =
        (0..150).map(|_| json!({ "op": "insert", "collection": "goods", "record": {} })).collect();
    let (_, body) = write(Role::Write, true, many.into()).await;
    assert!(body.ends_with(r#""more":50}"#), "{body}");
    let wrong = json!([{ "op": "delete", "collection": "goods", "id": 9 }]);
    assert_eq!(write(Role::Write, true, wrong).await.0, 404);
    let query = r#"{"query": "goods | agg count(), sum(price)"}"#;
    let (_, body) = server.send(Role::Read, "POST", "/v1/query", query).await;
    assert!(body.contains(r#""rows":[["2","99.9"]]"#), "{body}");
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_history_shows_the_token_and_only_the_owner_can_change_it() {
    let server = Server::start().await;
    let write =
        async |role, body: Json| server.send(role, "POST", "/v1/write", &body.to_string()).await;
    let one = |change: Json| json!({ "changes": [change] });
    let keep = one(json!({ "op": "keep_history", "days": 30 }));
    let remove = one(json!({ "op": "remove_history" }));
    let purge = one(json!({ "op": "purge", "collection": "items", "id": 1 }));
    for change in [&keep, &remove, &purge] {
        let (status, body) = write(Role::Write, change.clone()).await;
        assert_eq!(status, 403);
        assert!(body.contains("only the owner"), "{body}");
    }
    assert_eq!(write(Role::Admin, keep).await.0, 200);
    let add = json!({ "reason": "new stock", "changes": [
        { "op": "insert", "collection": "items", "record": { "name": "lamp" } }
    ] });
    let (_, body) = write(Role::Write, add).await;
    assert_eq!(body, r#"{"committed":true,"inserted_ids":["1"],"change":2}"#);
    let rename =
        json!({ "op": "update", "collection": "items", "id": 1, "record": { "name": "x" } });
    write(Role::Write, one(rename)).await;

    let show = async |role, body: &str| server.send(role, "POST", "/v1/history", body).await;
    assert_eq!(show(Role::Read, "{}").await.0, 403);
    let (status, body) = show(Role::Write, r#"{"collection": "items", "id": 1}"#).await;
    assert_eq!(status, 200);
    let answer: Json = serde_json::from_str(&body).unwrap();
    assert_eq!(answer["changes"][0]["before"], json!({ "name": "lamp" }));
    assert_eq!(answer["changes"][0]["after"], json!({ "name": "x" }));
    assert_eq!(answer["changes"][1]["by"], "Write");
    assert_eq!(answer["changes"][1]["reason"], "new stock");
    assert_eq!(answer["changes"][1]["before"], Json::Null);

    let undo = one(json!({ "op": "undo", "change": 3 }));
    let mut dry_run = undo.clone();
    dry_run["dry_run"] = true.into();
    let wanted = r#""id":"1","before":{"name":"x"},"after":{"name":"lamp"}"#;
    assert!(write(Role::Write, dry_run).await.1.contains(wanted));
    assert_eq!(write(Role::Write, undo).await.0, 200);
    let (_, body) = show(Role::Write, r#"{"change": 4}"#).await;
    assert!(body.contains(wanted) && body.contains(r#""undoes":3"#), "{body}");
    let (_, body) = show(Role::Write, r#"{"limit": 1}"#).await;
    assert!(body.starts_with(r#"{"changes":[{"change":4,"#), "{body}");
    assert_eq!(show(Role::Write, r#"{"id": 1}"#).await.0, 400);

    assert_eq!(write(Role::Admin, purge).await.0, 200);
    let (_, body) = show(Role::Write, r#"{"collection": "items", "id": 1}"#).await;
    assert!(!body.contains("lamp"), "{body}");
    let text = server.send(Role::Read, "GET", "/v1/describe", "").await.1;
    assert!(text.contains("the database keeps its history for 30 days"), "{text}");
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_can_use_choices_and_automatic_numbers() {
    let server = Server::start().await;
    let write = async |changes: Json| {
        let body = json!({ "changes": changes }).to_string();
        server.send(Role::Write, "POST", "/v1/write", &body).await
    };
    let (status, body) = write(json!([
        { "op": "create_collection", "collection": "bills", "fields": [
            { "name": "status", "type": "choice [draft, paid]", "default": "draft" },
            { "name": "number", "type": "string", "auto": "B{000}" }
        ] },
        { "op": "insert", "collection": "bills", "record": {} },
        { "op": "set_choices", "collection": "bills", "field": "status",
          "choices": ["open", "sent", "paid"], "replace": { "draft": "open" } },
        { "op": "set_computed", "collection": "bills",
          "computed": [{ "name": "is_open", "expression": "status != \"paid\"" }] },
        { "op": "set_checks", "collection": "bills",
          "checks": [{ "condition": "status != null", "message": "a bill needs a status" }] }
    ]))
    .await;
    assert_eq!(status, 200, "{body}");
    let wanted = r#""id":"1","record":{"status":"draft","number":"B001"}}]"#;
    assert!(body.contains(wanted), "{body}");
    let bad = json!([{ "op": "insert", "collection": "bills", "record": { "status": "payed" } }]);
    let (status, body) = write(bad).await;
    assert_eq!(status, 400);
    assert!(body.contains("did you mean 'paid'?"), "{body}");
    let bad = json!([{ "op": "insert", "collection": "bills", "record": { "status": null } }]);
    assert!(write(bad).await.1.contains("a bill needs a status"));
    let text = server.send(Role::Read, "GET", "/v1/describe", "").await.1;
    assert!(text.contains(r#"check status != null "a bill needs a status""#), "{text}");
    assert!(text.contains("status: choice [open, sent, paid] = open"), "{text}");
    let (_, body) = server.send(Role::Read, "POST", "/v1/query", r#"{"query": "bills"}"#).await;
    assert!(body.contains(r#""rows":[["1","open","B001",true]]"#), "{body}");
    assert!(text.contains(r#"is_open: bool := status != "paid""#), "{text}");
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_can_try_a_trigger_and_only_an_admin_can_save_it() {
    let server = Server::start().await;
    let write = async |role: Role, changes: Json, dry_run: bool| {
        let body = json!({ "changes": changes, "dry_run": dry_run }).to_string();
        server.send(role, "POST", "/v1/write", &body).await
    };
    let rule = "on insert do insert items { name: lower(name) }";
    let set = json!({ "op": "set_triggers", "collection": "items",
        "triggers": [{ "name": "twice", "rule": rule }] });
    let lamp = json!({ "op": "insert", "collection": "items",
        "record": { "name": "Lamp" } });
    let (status, body) = write(Role::Write, json!([set, lamp]), true).await;
    assert_eq!(status, 200, "{body}");
    let ran =
        r#""trigger":"twice","collection":"items","times":1,"writes":1,"changed":{"items":["2"]}"#;
    assert!(body.contains(ran), "{body}");
    assert!(body.contains(r#""id":"2""#), "{body}");
    let (status, body) = write(Role::Write, json!([set]), false).await;
    assert_eq!(status, 403);
    assert!(body.contains("only the owner can save triggers"), "{body}");
    assert_eq!(write(Role::Admin, json!([set]), false).await.0, 200);
    let (_, body) = write(Role::Write, json!([lamp]), false).await;
    assert!(body.contains(ran), "{body}");
    let text = server.send(Role::Read, "GET", "/v1/describe", "").await.1;
    assert!(text.contains(&format!("trigger twice: {rule}")), "{text}");
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_server_runs_a_scheduled_action_one_time() {
    let server = Server::start().await;
    let write = async |role: Role, changes: Json, dry_run: bool| {
        let body = json!({ "changes": changes, "dry_run": dry_run }).to_string();
        server.send(role, "POST", "/v1/write", &body).await
    };
    let rule = "every minute do insert items { name: \"tick\" }";
    let set = json!([{ "op": "set_schedules", "schedules": [{ "name": "tick", "rule": rule }] }]);
    let (status, body) = write(Role::Write, set.clone(), true).await;
    assert_eq!(status, 200, "{body}");
    assert!(body.contains(r#"{"schedule":"tick","writes":1,"changed":{"items":["1"]}}"#), "{body}");
    assert_eq!(write(Role::Write, set.clone(), false).await.0, 403);
    assert_eq!(write(Role::Admin, set, false).await.0, 200);
    let text = server.send(Role::Read, "GET", "/v1/describe", "").await.1;
    assert!(text.contains(&format!("schedule tick: {rule}\n  next run: ")), "{text}");
    let count = async || {
        let body = r#"{"query": "items | agg count()"}"#;
        server.send(Role::Read, "POST", "/v1/query", body).await.1
    };
    // The counter goes up after the commit, so a client can see the record before it.
    let is_done = async || {
        let (_, metrics) = server.send(Role::Admin, "GET", "/metrics", "").await;
        metrics.contains("honk_schedule_runs_total{status=\"done\"}")
    };
    let start = Instant::now();
    while !is_done().await {
        assert!(start.elapsed() < Duration::from_secs(30), "the action did not run");
        sleep(Duration::from_millis(20)).await;
    }
    // Many looks at the clock later, it still ran one time, or two when a new minute started.
    sleep(Duration::from_millis(200)).await;
    let body = count().await;
    assert!(body.contains(r#"[["1"]]"#) || body.contains(r#"[["2"]]"#), "{body}");
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_can_write_query_and_make_a_backup() {
    let server = Server::start().await;
    let (status, body) = server.insert(Role::Write, "lamp").await;
    assert_eq!((status, body.as_str()), (200, r#"{"committed":true,"inserted_ids":["1"]}"#));
    let (_, body) = server.send(Role::Read, "POST", "/v1/query", r#"{"query": "items"}"#).await;
    assert!(body.contains("lamp"), "{body}");
    let wrong = r#"{"query": "items | where nme = 1"}"#;
    let (status, body) = server.send(Role::Read, "POST", "/v1/query", wrong).await;
    assert_eq!(status, 400);
    assert!(body.contains("\"hint\""), "{body}");
    assert_eq!(server.send(Role::Write, "POST", "/v1/write", "{").await.0, 400);

    let (status, body) = server.send(Role::Admin, "POST", "/v1/backup", "").await;
    assert_eq!(status, 200, "{body}");
    let answer: Json = serde_json::from_str(&body).unwrap();
    let copy = Database::open(server.dir.join(answer["file"].as_str().unwrap())).unwrap();
    assert_eq!(copy.check().unwrap().records, 1);

    let (_, metrics) = server.send(Role::Admin, "GET", "/metrics", "").await;
    for line in [
        "honk_requests_total{route=\"write\",status=\"200\"} 1",
        "honk_request_seconds_count{route=\"query\"} 2",
        "honk_last_backup_timestamp_seconds ",
    ] {
        assert!(metrics.contains(line), "{line} is not in {metrics}");
    }
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_gets_the_write_tool_only_with_the_role() {
    let server = Server::start().await;
    let list = rpc("tools/list", &json!({}));
    let write = rpc("tools/call", &json!({ "name": "write", "arguments": insert("x") }));
    for (role, can_write) in [(Role::Read, false), (Role::Write, true)] {
        let (status, body) = server.send(role, "POST", "/mcp", &list).await;
        assert_eq!(status, 200, "{body}");
        assert!(body.contains("\"name\":\"query\""), "{body}");
        assert_eq!(body.contains("\"name\":\"write\""), can_write, "{body}");
        let (_, body) = server.send(role, "POST", "/mcp", &write).await;
        assert_eq!(body.contains("committed"), can_write, "{body}");
    }
    assert_eq!(server.count(), "1");
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_token_with_a_role_of_the_database_sees_only_its_records() {
    let server = Server::start().await;
    add_paper(&server.db);
    let role = |rule: &str| {
        let roles = json!([{ "name": "sales", "rule": rule }]);
        json!({ "changes": [{ "op": "set_roles", "roles": roles }] }).to_string()
    };
    let rule = role("write items where name = me()");
    let (status, body) = server.send(Role::Write, "POST", "/v1/write", &rule).await;
    assert!(status == 403 && body.contains("only the owner can set roles"), "{body}");
    assert_eq!(server.send(Role::Admin, "POST", "/v1/write", &rule).await.0, 200);
    assert_eq!(server.insert(Role::Admin, "unseen").await.0, 200);

    let path = server.dir.join("shop.honk");
    let secret = users::add_app(&path, "anna", Role::Write, Some("sales"), Some(1)).unwrap();
    let head = format!("Authorization: Bearer {secret}\r\n");
    let send = async |method: &str, path: &str, body: &str| {
        exchange(server.connect().await, request(method, path, &head, body)).await
    };
    let write = async |body: Json| send("POST", "/v1/write", &body.to_string()).await;
    assert_eq!(write(insert("anna")).await.0, 200);
    let (status, body) = write(insert("bob")).await;
    assert!(status == 403 && body.contains("cannot write this record"), "{body}");
    let undo = json!({ "changes": [{ "op": "undo", "change": 1 }] });
    assert!(write(undo).await.1.contains("only insert, update and delete"));

    let count = r#"{"query": "items | agg count()"}"#;
    assert!(send("POST", "/v1/query", count).await.1.contains(r#"[["1"]]"#));
    let (_, text) = send("GET", "/v1/describe", "").await;
    assert!(text.contains("items (only the records that your role shows)"), "{text}");
    assert!(!text.contains("papers") && !text.contains("role sales"), "{text}");
    assert_eq!(send("GET", "/v1/file?collection=papers&id=1&field=scan", "").await.0, 400);
    let new = "/v1/file?collection=papers&id=1&field=scan";
    let (status, body) = send("PUT", new, "x").await;
    assert_eq!(status, 400);
    assert!(body.contains("unknown collection 'papers'") && !body.contains("scan"), "{body}");
    assert_eq!(send("POST", "/v1/history", "{}").await.0, 403);
    // The database has a history and a trigger on another collection. No answer tells it.
    let watch = json!({ "changes": [
        { "op": "keep_history", "days": 30 },
        { "op": "create_collection", "collection": "secret_log",
          "fields": [{ "name": "name", "type": "string" }] },
        { "op": "set_triggers", "collection": "items", "triggers": [
            { "name": "watch", "rule": "on insert, update, delete do insert secret_log { name: \"x\" }" }] },
    ] });
    let (status, body) = server.send(Role::Admin, "POST", "/v1/write", &watch.to_string()).await;
    assert_eq!(status, 200, "{body}");
    let (_, body) = server.insert(Role::Admin, "unseen").await;
    assert!(body.contains(r#""change":"#) && body.contains("secret_log"), "{body}");
    let own = |op: Json, dry_run: bool| json!({ "changes": [op], "dry_run": dry_run });
    let record = json!({ "op": "insert", "collection": "items", "record": { "name": "anna" } });
    // Record 4 is the one that the first insert saves.
    for (path, id) in [("/v1/write", 2), ("/mcp", 4)] {
        let update = json!({ "op": "update", "collection": "items", "id": id,
            "record": { "name": "anna" } });
        let delete = json!({ "op": "delete", "collection": "items", "id": id });
        for (op, dry_run) in
            [&record, &update, &delete].into_iter().flat_map(|op| [(op, true), (op, false)])
        {
            let mut body = own(op.clone(), dry_run).to_string();
            if path == "/mcp" {
                let arguments = own(op.clone(), dry_run);
                body = rpc("tools/call", &json!({ "name": "write", "arguments": arguments }));
            }
            let (status, text) = send("POST", path, &body).await;
            assert_eq!(status, 200, "{text}");
            let text = text.replace('\\', "");
            assert!(text.contains(&format!("\"committed\":{}", !dry_run)), "{path}: {text}");
            for hidden in ["\"change\"", "trigger", "watch", "secret_log"] {
                assert!(!text.contains(hidden), "{path}, {hidden}: {text}");
            }
        }
    }
    assert_eq!(write(insert("anna")).await.0, 200);
    let earlier = r#"{"query": "items as of today()"}"#;
    assert_eq!(send("POST", "/v1/query", earlier).await.0, 403);
    assert_eq!(send("GET", "/metrics", "").await.0, 403);
    assert_eq!(send("POST", "/v1/backup", "").await.0, 403);

    let list = rpc("tools/list", &json!({}));
    let tools = send("POST", "/mcp", &list).await.1;
    assert!(tools.contains(r#""name":"write""#) && !tools.contains(r#""name":"history""#));
    for (tool, args, wrong) in [
        ("query", json!({ "query": "items" }), "unseen"),
        ("query", json!({ "query": "papers" }), "scan"),
        ("describe", json!({}), "papers"),
        ("write", insert("bob"), "committed"),
        ("history", json!({}), "Admin"),
        ("read_file", json!({ "collection": "papers", "id": 1, "field": "scan" }), "script"),
    ] {
        let call = rpc("tools/call", &json!({ "name": tool, "arguments": args }));
        let (_, body) = send("POST", "/mcp", &call).await;
        assert!(!body.contains(wrong), "{tool}: {body}");
    }

    // The answer to a file has no number of a change either. The owner gets it.
    let papers = role("write papers");
    assert_eq!(server.send(Role::Admin, "POST", "/v1/write", &papers).await.0, 200);
    let (status, body) = send("PUT", new, "x").await;
    assert!(status == 200 && body.ends_with(r#"{"committed":true}"#), "{body}");
    let (_, body) = server.send(Role::Admin, "PUT", new, "y").await;
    assert!(body.contains(r#""change":"#), "{body}");

    // A role that can only read has no write tool, and a role that is gone can do nothing.
    assert_eq!(server.send(Role::Admin, "POST", "/v1/write", &role("read items")).await.0, 200);
    assert!(!send("POST", "/mcp", &list).await.1.contains(r#""name":"write""#));
    assert_eq!(write(insert("anna")).await.0, 403);
    server.set_roles(json!([]));
    let (status, body) = send("POST", "/v1/query", count).await;
    assert!(status == 403 && body.contains("the role of this client does not work"), "{body}");
    assert!(!body.contains("sales"), "{body}");
    assert_eq!(write(insert("anna")).await.0, 403);
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removed_token_stops_at_once() {
    let server = Server::start().await;
    let db = server.dir.join("shop.honk");
    assert_eq!(server.insert(Role::Write, "a").await.0, 200);
    users::run(users::Command::Remove { at: users::At::file(db), name: "Write".into() }).unwrap();
    assert_eq!(server.insert(Role::Write, "b").await.0, 401);
    assert_eq!(server.count(), "1");
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn slow_and_large_requests_end() {
    let server = Server::start().await;
    let start = Instant::now();
    let half =
        format!("POST /v1/query HTTP/1.1\r\nHost: 127.0.0.1\r\n{}", server.login(Role::Read));
    // A head that never ends, a body that never comes, and a connection without a request.
    let (head, body, idle) = tokio::join!(
        exchange(server.connect().await, &half),
        exchange(server.connect().await, format!("{half}Content-Length: 9\r\n\r\n")),
        exchange(server.connect().await, ""),
    );
    assert_eq!((head.0, body.0, idle.0), (0, 408, 0));
    assert!(start.elapsed() < Duration::from_secs(5));

    let large = "a".repeat((4 << 20) + 1);
    let head = format!("{half}Content-Length: {}\r\n\r\n", large.len());
    assert_eq!(exchange(server.connect().await, &head).await.0, 413);
    let size = large.len();
    let chunked = format!("{half}Transfer-Encoding: chunked\r\n\r\n{size:x}\r\n{large}\r\n");
    assert_eq!(exchange(server.connect().await, &chunked).await.0, 413);
    // At exactly the limit, the server has read all of it when it answers. With more, it closes a connection that still has
    // bytes for it, and then Windows can throw the answer away before the client reads it.
    let long_head = format!("{half}A: {}", "a".repeat(MAX_HEAD - half.len() - 3));
    assert_eq!(exchange(server.connect().await, &long_head).await.0, 431);
    // Two lengths can hide a second request from a proxy.
    let twice = format!("{half}Content-Length: 3\r\nContent-Length: 4\r\n\r\nabcd");
    assert_eq!(exchange(server.connect().await, &twice).await.0, 400);
    server.stop().await;
}

/// A client without a token must not take the memory that others need for their requests.
#[tokio::test(flavor = "multi_thread")]
async fn a_request_without_a_body_cannot_announce_one() {
    let server = Server::start().await;
    let mut open = Vec::new();
    for path in ["/healthz", "/readyz"].repeat(8) {
        let mut stream = server.connect().await;
        let head =
            format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 4194304\r\n\r\n");
        stream.write_all(head.as_bytes()).await.unwrap();
        let mut status = [0; 12];
        stream.read_exact(&mut status).await.unwrap();
        assert_eq!(&status[9..], b"413");
        open.push(stream);
    }
    let start = Instant::now();
    assert_eq!(server.insert(Role::Write, "a").await.0, 200);
    assert!(start.elapsed() < Duration::from_secs(1));
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_query_that_needs_too_much_memory_fails_alone() {
    let server = Server::start().await;
    // The rows need 300 MiB, and the complete server has 256 MiB.
    let text = "x".repeat(1 << 20);
    let record = json!({ "name": text });
    let mut writer = server.db.write().unwrap();
    for _ in 0..300 {
        writer.insert_json("items", record.as_object().unwrap()).unwrap();
    }
    writer.commit().unwrap();
    let large = json!({ "query": "items | sort name", "max_rows": 1000 }).to_string();
    let small = json!({ "query": "items | agg n = count()" }).to_string();
    let send = |body| server.send(Role::Read, "POST", "/v1/query", body);
    let (first, second, other) = tokio::join!(send(&large), send(&large), send(&small));
    for (status, answer) in [first, second] {
        assert_eq!(status, 422, "{answer}");
        assert!(answer.contains("memory"), "{answer}");
    }
    assert_eq!(other.0, 200);
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_does_not_read_loses_its_connection() {
    // With 256 MiB, a query has less memory than these rows need.
    let dir = new_dir();
    let db = Database::create(dir.join("shop.honk")).unwrap();
    let server = Server::start_within(dir, db, None, Limits::new(1 << 30)).await;
    let text = "x".repeat(1_000_000);
    for _ in 0..12 {
        assert_eq!(server.insert(Role::Write, &text).await.0, 200);
    }
    let mut stream = server.connect().await;
    let query = request("POST", "/v1/query", &server.login(Role::Read), r#"{"query": "items"}"#);
    stream.write_all(query.as_bytes()).await.unwrap();
    sleep(Duration::from_secs(4)).await;
    let mut bytes = Vec::new();
    let _ = stream.read_to_end(&mut bytes).await;
    assert!(bytes.starts_with(b"HTTP/1.1 200"));
    assert!(bytes.len() < 8 << 20, "the client got all {} bytes", bytes.len());
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_keeps_its_place_until_the_client_has_it() {
    let server = Server::start().await;
    add_paper(&server.db);
    let path = "/v1/file?collection=papers&id=1&field=scan";
    let large = "x".repeat(MAX_FILE);
    let put = server.send(Role::Write, "PUT", path, &large).await;
    assert_eq!(put.0, 200);
    // There is one place. This client does not read, so the next one must wait until it is gone.
    let mut slow = server.connect().await;
    let get = request("GET", path, &server.login(Role::Read), "");
    slow.write_all(get.as_bytes()).await.unwrap();
    sleep(Duration::from_millis(300)).await;
    let start = Instant::now();
    let (status, answer) = server.send(Role::Read, "GET", path, "").await;
    assert_eq!((status, answer.len()), (200, MAX_FILE));
    assert!(start.elapsed() > Duration::from_secs(1), "the place was free too early");
    drop(slow);
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn many_writers_lose_nothing() {
    let server = Arc::new(Server::start().await);
    let clients: Vec<_> = (0..100)
        .map(|client| {
            let server = Arc::clone(&server);
            tokio::spawn(async move {
                for i in 0..5 {
                    let (status, body) = server.insert(Role::Write, &format!("{client}-{i}")).await;
                    assert_eq!(status, 200, "{body}");
                }
            })
        })
        .collect();
    for client in clients {
        client.await.unwrap();
    }
    assert_eq!(server.count(), "500");
    Arc::into_inner(server).unwrap().stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_finishes_the_running_request_and_takes_no_new_one() {
    let server = Server::start().await;
    // While this writer is open, the request must wait.
    let writer = server.db.write().unwrap();
    let control = async {
        sleep(Duration::from_millis(300)).await;
        server.signal_stop();
        sleep(Duration::from_millis(300)).await;
        assert!(TcpStream::connect(&server.address).await.is_err());
        assert!(!server.task.is_finished());
        drop(writer);
    };
    let ((status, body), ()) = tokio::join!(server.insert(Role::Write, "late"), control);
    assert_eq!(status, 200, "{body}");
    assert_eq!(server.count(), "1");
    server.stop().await;
}

#[cfg(unix)]
#[test]
fn only_root_gets_the_warning_about_root() {
    let expected = "honk serve is running as root. Run it as an ordinary user that owns only the \
                    database folder.";
    assert_eq!(super::root_warning(0), Some(expected));
    for user in [1, 501, 1000, u32::MAX] {
        assert_eq!(super::root_warning(user), None, "{user}");
    }
}

/// The server of these tests has one thread, so one call that waits on it stops all others.
async fn assert_reads_work(server: &Server) {
    let query = json!({ "query": "items | agg n = count()" }).to_string();
    let call = rpc("tools/call", &json!({ "name": "describe", "arguments": {} }));
    for (method, path, body) in [
        ("GET", "/v1/info", ""),
        ("GET", "/v1/schema", ""),
        ("POST", "/v1/query", query.as_str()),
        ("POST", "/mcp", call.as_str()),
    ] {
        let answer = server.send(Role::Read, method, path, body);
        let answer = timeout(Duration::from_secs(20), answer).await;
        assert_eq!(answer.map(|(status, _)| status), Ok(200), "{path}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn reads_do_not_wait_for_a_writer() {
    let server = Server::start().await;
    let writer = server.db.write().unwrap();
    assert_reads_work(&server).await;
    drop(writer);
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn reads_do_not_wait_for_a_write_that_waits() {
    let server = Server::start().await;
    add_paper(&server.db);
    let call = rpc("tools/call", &json!({ "name": "write", "arguments": insert("late") }));
    let file = "/v1/file?collection=papers&id=1&field=scan";
    for (method, path, body) in [("POST", "/mcp", call.as_str()), ("PUT", file, "two")] {
        let writer = server.db.write().unwrap();
        let count = server.count();
        let write = server.send(Role::Write, method, path, body);
        let reads = async {
            sleep(Duration::from_millis(300)).await;
            assert_reads_work(&server).await;
            assert_eq!(server.count(), count);
            drop(writer);
        };
        let ((status, answer), ()) = tokio::join!(write, reads);
        assert!(status == 200 && answer.contains("committed"), "{path}: {answer}");
    }
    assert_eq!(server.count(), "1");
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn reads_do_not_wait_for_a_scheduled_action() {
    let server = Server::start().await;
    let rule = "every minute do insert items { name: \"tick\" }";
    let mut tries = 0;
    // The action can run before the test has the writer. Then a new one is due.
    let (writer, old) = loop {
        tries += 1;
        assert!(tries < 50, "the action always ran first");
        let schedule = Schedule { name: format!("tick_{tries}"), rule: rule.into() };
        server.db.change(move |w| w.set_schedules(vec![schedule.clone()])).unwrap();
        let count = server.count();
        let writer = server.db.write().unwrap();
        if server.count() == count {
            break (writer, count);
        }
    };
    // Many looks at the clock later, the action waits for the writer.
    sleep(Duration::from_millis(300)).await;
    assert_reads_work(&server).await;
    assert_eq!(server.count(), old);
    drop(writer);
    let start = Instant::now();
    while server.count() == old {
        assert!(start.elapsed() < Duration::from_secs(30), "the action did not run");
        sleep(Duration::from_millis(20)).await;
    }
    server.stop().await;
}

/// What fails on a [`BadDisk`] now.
#[derive(Default)]
struct Faults {
    write: AtomicBool,
    sync: AtomicBool,
    /// Only the last page of a commit: the write after the next good sync.
    last: AtomicBool,
}

/// A file whose writes and syncs fail on request, always with the same error.
struct BadDisk {
    file: File,
    kind: io::ErrorKind,
    faults: Arc<Faults>,
}

impl BadDisk {
    fn look(&self, fault: &AtomicBool) -> io::Result<()> {
        let is_bad = fault.load(Ordering::SeqCst);
        if is_bad { Err(io::Error::new(self.kind, "bad disk")) } else { Ok(()) }
    }

    /// An empty database on such a disk.
    fn create(kind: io::ErrorKind) -> (TestDir, Database, Arc<Faults>) {
        let dir = new_dir();
        let path = dir.join("shop.honk");
        let file = File::options().read(true).write(true).create_new(true).open(path).unwrap();
        let faults = Arc::<Faults>::default();
        let disk = Self { file, kind, faults: Arc::clone(&faults) };
        let db = Database::create_in(Box::new(disk)).unwrap();
        (dir, db, faults)
    }

    /// A server with one record on such a disk.
    async fn serve(kind: io::ErrorKind) -> (Server, Arc<Faults>) {
        let (dir, db, faults) = Self::create(kind);
        let server = Server::start_with(dir, db, None).await;
        assert_eq!(server.insert(Role::Write, "a").await.0, 200);
        (server, faults)
    }
}

impl Storage for BadDisk {
    fn size(&self) -> io::Result<u64> {
        self.file.size()
    }

    fn read_at(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
        Storage::read_at(&self.file, buf, offset)
    }

    fn write_at(&self, buf: &[u8], offset: u64) -> io::Result<()> {
        self.look(&self.faults.write)?;
        Storage::write_at(&self.file, buf, offset)
    }

    fn sync(&self) -> io::Result<()> {
        self.look(&self.faults.sync)?;
        if self.faults.last.load(Ordering::SeqCst) {
            self.faults.write.store(true, Ordering::SeqCst);
        }
        Ok(())
    }
}

/// The same write for each address that can save it.
fn writes(name: &str) -> [(&'static str, String); 3] {
    let write = insert(name);
    let call = rpc("tools/call", &json!({ "name": "write", "arguments": write }));
    let load = format!("{{}}\n{}\n", write["changes"][0]);
    [("/v1/write", write.to_string()), ("/v1/load", load), ("/mcp", call)]
}

/// Selects the switch that turns a fault on.
type Switch = fn(&Faults) -> &AtomicBool;

/// After each of these, nobody knows if the commit is on the disk.
const UNKNOWN_FAULTS: [(&str, Switch); 2] =
    [("sync", |faults| &faults.sync), ("last page", |faults| &faults.last)];

#[tokio::test(flavor = "multi_thread")]
async fn a_commit_with_an_unknown_outcome_stops_the_server() {
    use io::ErrorKind::{Other, QuotaExceeded, StorageFull};
    let [write, load, call] = writes("b").map(|(path, body)| ("POST", path, body));
    let file = ("PUT", "/v1/file?collection=papers&id=1&field=scan", "two".to_owned());
    let all = [write, load, call, file];
    for kind in [Other, StorageFull, QuotaExceeded] {
        for (fault, flag) in UNKNOWN_FAULTS {
            for (method, path, body) in &all {
                let case = format!("{kind}, {fault}, {path}");
                let (server, faults) = BadDisk::serve(kind).await;
                add_paper(&server.db);
                flag(&faults).store(true, Ordering::SeqCst);
                let (status, answer) = server.send(Role::Write, method, path, body).await;
                // The write can be there after a new start, so no answer can say that it is not.
                let (expected, text) = match *path {
                    "/mcp" => (200, "the outcome of this write is unknown"),
                    _ => (500, "\"internal\""),
                };
                assert_eq!(status, expected, "{case}: {answer}");
                assert!(answer.contains(text), "{case}: {answer}");
                for wrong in ["committed", "nothing was saved", "disk_full"] {
                    assert!(!answer.contains(wrong), "{case}: {answer}");
                }
                // It stops without a signal.
                let state = timeout(Duration::from_secs(10), server.task).await;
                assert_eq!(state.unwrap().unwrap(), State::Failed, "{case}");
            }
        }
    }
}

/// The disk is full before the commit starts, so the server knows that nothing was saved.
#[tokio::test(flavor = "multi_thread")]
async fn a_full_disk_before_the_commit_saves_nothing() {
    let (server, faults) = BadDisk::serve(io::ErrorKind::StorageFull).await;
    for (path, body) in writes("b") {
        let count = server.count();
        faults.write.store(true, Ordering::SeqCst);
        let (status, answer) = server.send(Role::Write, "POST", path, &body).await;
        assert_eq!(status, if path == "/mcp" { 200 } else { 507 }, "{path}: {answer}");
        assert!(answer.contains("nothing was saved"), "{path}: {answer}");
        assert_eq!(server.count(), count, "{path}");
        // The server goes on when there is room again.
        faults.write.store(false, Ordering::SeqCst);
        let (status, answer) = server.send(Role::Write, "POST", path, &body).await;
        assert!(status == 200 && answer.contains("committed"), "{path}: {answer}");
        assert_ne!(server.count(), count, "{path}");
    }
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn tls_works_and_takes_a_new_certificate() {
    let dir = new_dir();
    let files = [dir.join("cert.pem"), dir.join("key.pem")];
    let make = || {
        let made = rcgen::generate_simple_self_signed(vec!["db.example".into()]).unwrap();
        fs::write(&files[0], made.cert.pem()).unwrap();
        fs::write(&files[1], made.signing_key.serialize_pem()).unwrap();
        made.cert.der().clone()
    };
    let first = make();
    let tls = Tls::load(&files[0], &files[1]).unwrap();
    let db = Database::create(dir.join("shop.honk")).unwrap();
    let server = Server::start_with(dir, db, Some(tls)).await;
    assert_eq!(tls_health(&server, &first).await, Some(200));
    // The name in the certificate is a name of the server.
    let head = server.login(Role::Read);
    for (host, status) in [("db.example", 200), ("DB.example:7600", 200), ("a.example", 421)] {
        let text = request("GET", "/v1/info", &head, "").replace("127.0.0.1", host);
        let stream = tls_connect(&server, &first).await.unwrap();
        assert_eq!(exchange(stream, text).await.0, status, "{host}");
    }
    // Without TLS, there is no answer in HTTP.
    let mut plain = server.connect().await;
    plain.write_all(request("GET", "/healthz", "", "").as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    let _ = plain.read_to_end(&mut answer).await;
    assert!(!answer.starts_with(b"HTTP"));

    let second = make();
    // The server looks at the files every 50 ms in a test.
    sleep(Duration::from_millis(500)).await;
    assert_eq!(tls_health(&server, &second).await, Some(200));
    assert_eq!(tls_health(&server, &first).await, None);
    // A broken file must not stop the server.
    fs::write(&files[0], "").unwrap();
    sleep(Duration::from_millis(500)).await;
    assert_eq!(tls_health(&server, &second).await, Some(200));
    server.stop().await;
}

/// Returns the status, or `None` when the handshake fails.
async fn tls_health(server: &Server, certificate: &CertificateDer<'static>) -> Option<u16> {
    let stream = tls_connect(server, certificate).await?;
    Some(exchange(stream, request("GET", "/healthz", "", "")).await.0)
}

/// Trusts only this certificate.
async fn tls_connect(
    server: &Server,
    certificate: &CertificateDer<'static>,
) -> Option<TlsStream<TcpStream>> {
    let mut roots = RootCertStore::empty();
    roots.add(certificate.clone()).unwrap();
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let connector = tokio_rustls::TlsConnector::from(Arc::new(config));
    let name = ServerName::try_from("db.example").unwrap();
    connector.connect(name, server.connect().await).await.ok()
}
