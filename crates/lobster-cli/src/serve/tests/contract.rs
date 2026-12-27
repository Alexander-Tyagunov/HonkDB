//! What the contract in `docs/api` promises: names, limits for each client, and answers.

use std::net::{Ipv6Addr, SocketAddr};

use tokio::net::TcpListener;

use super::super::limits::{Kind, MAX_RESPONSE, SMALL_RESPONSE};
use super::*;

/// Returns the head in small letters, and the body.
pub async fn whole(server: &Server, request: String) -> (String, String) {
    let mut stream = server.connect().await;
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut bytes = Vec::new();
    let _ = stream.read_to_end(&mut bytes).await;
    let text = String::from_utf8(bytes).unwrap();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    (head.to_lowercase(), body.to_owned())
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_known_host_gets_an_answer() {
    let server = Server::start().await;
    let login = server.login(Role::Admin);
    let ask = async |hosts: &str, path: &str| {
        let text = format!("GET {path} HTTP/1.1\r\n{hosts}Connection: close\r\n{login}\r\n");
        exchange(server.connect().await, text).await
    };
    let address = format!("Host: {}\r\n", server.address);
    let port = server.address.rsplit(':').next().unwrap();
    let name = format!("Host: LocalHost:{port}\r\n");
    for host in ["Host: 127.0.0.1:1\r\n", "Host: [::1]\r\n", &address, &name] {
        assert_eq!(ask(host, "/v1/info").await.0, 200, "{host}");
    }
    let two = "Host: 127.0.0.1\r\nHost: 127.0.0.1\r\n";
    let dot = format!("Host: localhost.:{port}\r\n");
    let below = format!("Host: a.localhost:{port}\r\n");
    let others = ["Host: a.example\r\n", "Host: 127.0.0.1.a.example\r\n", "Host: \r\n", "", two];
    let local = ["Host: localhost\r\n", "Host: localhost:1\r\n", &dot, &below];
    for host in others.into_iter().chain(local) {
        let (status, body) = ask(host, "/v1/info").await;
        assert_eq!(status, 421, "{host}");
        assert!(body.contains("wrong_host") && !body.contains("a.example"), "{body}");
        // A program that looks at the health of a server uses each name.
        assert_eq!(ask(host, "/healthz").await.0, 200, "{host}");
    }
    assert_eq!(ask("Host: 127.0.0.1\r\n", "http://a.example/v1/info").await.0, 421);
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_can_see_the_version_and_the_commit() {
    let server = Server::start().await;
    let (status, info) = server.send(Role::Read, "GET", "/v1/info", "").await;
    assert_eq!(status, 200, "{info}");
    let info: Json = serde_json::from_str(&info).unwrap();
    let shown = |name: &str| info[name].as_str().unwrap();
    assert!(!shown("commit").is_empty());
    // The same text as `lobster --version`.
    let version = format!("{} ({})", shown("version"), shown("commit"));
    assert_eq!(version, env!("LOBSTER_VERSION"));
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn each_answer_has_an_id_and_each_error_a_code() {
    let server = Server::start().await;
    let login = server.login(Role::Write);
    let ask = async |method: &str, path: &str, head: &str, body: &str| {
        whole(&server, request(method, path, head, body)).await
    };
    let mut ids = std::collections::HashSet::new();
    let secret = r#"{"query": "items | where name = nmae"}"#;
    let twice = format!("{login}{login}");
    let page = format!("{login}Origin: null\r\n");
    for (method, path, head, body, status, code) in [
        ("GET", "/v1/info", &login, "", 200, ""),
        ("GET", "/v2/info", &login, "", 404, "not_found"),
        ("GET", "/v1/query", &login, "", 405, "method_not_allowed"),
        ("GET", "/v1/info", &page, "", 403, "forbidden"),
        ("GET", "/v1/info", &twice, "", 401, "unauthorized"),
        ("GET", "/metrics", &login, "", 403, "forbidden"),
        ("GET", "/v1/info?token=lob_1", &login, "", 400, "invalid_request"),
        ("GET", "/v1/info?token=lob_1", &String::new(), "", 401, "unauthorized"),
        ("POST", "/v1/query", &login, "{", 400, "invalid_request"),
        ("POST", "/v1/query", &login, r#"{"query": "items", "x": 1}"#, 400, "invalid_request"),
        ("POST", "/v1/query", &login, r#"{"query": "items |"}"#, 400, "invalid_query"),
        ("POST", "/v1/query", &login, secret, 400, "unknown_name"),
    ] {
        let (head, body) = ask(method, path, head, body).await;
        assert!(head.starts_with(&format!("http/1.1 {status} ")), "{path}: {head}");
        for line in ["lobster-api-version: 1", "x-content-type-options: nosniff"] {
            assert!(head.lines().any(|l| l == line), "{path}: {head}");
        }
        let id = head.lines().find_map(|line| line.strip_prefix("lobster-request-id: ")).unwrap();
        assert!(id.len() == 32 && ids.insert(id.to_owned()), "{head}");
        let body: Json = serde_json::from_str(&body).unwrap();
        assert_eq!(body["error"]["code"].as_str().unwrap_or_default(), code, "{body}");
        assert!(!body.to_string().contains("lob_1"), "{body}");
    }
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_error_has_values_only_on_request() {
    let server = Server::start().await;
    let changes = json!({ "changes": [
        { "op": "create_collection", "collection": "bills", "fields": [
            { "name": "code", "type": "string", "unique": true }, { "name": "day", "type": "date" }
        ] },
        { "op": "insert", "collection": "bills", "record": { "code": "SECRET" } },
    ] });
    let send = async |path: &str, extra: &str, body: &Json| {
        let head = format!("{}{extra}", server.login(Role::Write));
        exchange(server.connect().await, request("POST", path, &head, &body.to_string())).await
    };
    assert_eq!(send("/v1/write", "", &changes).await.0, 200);
    let again = |record: Json| {
        json!({ "changes": [
            { "op": "delete", "collection": "bills", "id": 1 },
            { "op": "insert", "collection": "bills", "record": { "code": "SECRET" } },
            { "op": "insert", "collection": "bills", "record": record },
        ] })
    };
    let param =
        |value: Json| json!({ "query": "bills | where day = $day", "params": { "day": value } });
    for (path, body, status, code, position) in [
        ("/v1/write", again(json!({ "code": "SECRET" })), 409, "not_unique", None),
        ("/v1/write", again(json!({ "day": "SECRET" })), 400, "invalid_value", Some(3)),
        (
            "/v1/query",
            param(json!({ "type": "date", "value": "SECRET" })),
            400,
            "invalid_value",
            None,
        ),
        ("/v1/query", param(json!("SECRET")), 400, "invalid_value", None),
        ("/v1/query", param(json!({ "type": "SECRET", "value": 1 })), 400, "unknown_name", None),
        (
            "/v1/query",
            param(json!({ "type": "money SECRET", "value": 1 })),
            400,
            "unknown_name",
            None,
        ),
    ] {
        let answer = send(path, "", &body).await;
        assert_eq!(answer.0, status, "{answer:?}");
        assert!(!answer.1.contains("SECRET"), "{answer:?}");
        let error: Json = serde_json::from_str(&answer.1).unwrap();
        assert_eq!(error["error"]["code"], code, "{answer:?}");
        assert_eq!(error["error"]["position"].as_u64(), position, "{answer:?}");
        let answer = send(path, "Lobster-Error-Values: yes\r\n", &body).await;
        let error: Json = serde_json::from_str(&answer.1).unwrap();
        assert!(error["error"]["detail"].as_str().unwrap().contains("SECRET"), "{answer:?}");
    }
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_error_has_only_the_start_of_a_long_name() {
    let server = Server::start().await;
    let fields = json!([
        { "name": "code", "type": "string" }, { "name": "day", "type": "date" },
        { "name": "state", "type": "choice [new, paid]" }, { "name": "data", "type": "json" }
    ]);
    let create = |collection: &str, fields: Json| {
        let op = "create_collection";
        json!({ "op": op, "collection": collection, "fields": fields })
    };
    let send = async |path: &str, body: &str| {
        let head = format!("{}Lobster-Error-Values: yes\r\n", server.login(Role::Admin));
        exchange(server.connect().await, request("POST", path, &head, body)).await
    };
    let write = |change: Json| ("/v1/write", json!({ "changes": [change] }).to_string());
    let (path, body) = write(create("bills", fields));
    let (status, answer) = send(path, &body).await;
    assert_eq!(status, 200, "{answer}");
    let line = |collection: &str, record: Json| json!({ "op": "insert", "collection": collection, "record": record });
    let insert = |collection: &str, record: Json| write(line(collection, record));
    let query = |text: String, params: Json| {
        ("/v1/query", json!({ "query": text, "params": params }).to_string())
    };
    // Each second byte is in the middle of a character. The other one looks like a text of the library.
    let expected = format!("a, expected {}", "b".repeat(1_000_000));
    for long in ["é".repeat(500_000) + "a", expected] {
        // The text of a query has a lower limit than the request.
        let word = "é".repeat(20_000);
        let requests = [
            insert(&long, json!({})),
            insert("bills", json!({ &long: 1 })),
            insert("bills", json!({ "day": &long })),
            insert("bills", json!({ "day": [&long] })),
            insert("bills", json!({ "state": &long })),
            write(json!({ "op": &long })),
            write(json!({ "op": "delete", "collection": "bills", "id": &long })),
            write(json!({ "op": "delete", "collection": "bills", "id": "1", &long: 1 })),
            write(create(&long, json!([]))),
            write(create("b", json!([{ "name": &long, "type": "int" }]))),
            write(create("b", json!([{ "name": "n", "type": &long }]))),
            write(create("b", json!([{ "name": "n", "type": format!("link {long}") }]))),
            write(create("b", json!([{ "name": "n", "type": format!("choice [{long}]") }]))),
            write(create("b", json!([{ "name": "n", "type": format!("choice {long}") }]))),
            write(create("b", json!([{ "name": "n", "type": "string", &long: 1 }]))),
            ("/v1/load", format!("{{}}\n{}\n", line(&long, json!({})))),
            ("/v1/load", format!("{{}}\n{}\n", line("bills", json!({ "day": &long })))),
            ("/v1/query", json!({ "query": "bills", &long: 1 }).to_string()),
            query("bills".into(), json!({ &long: 1 })),
            query("bills | where day = $d".into(), json!({ "d": &long })),
            query("bills | where day = $d".into(), json!({ "d": { "type": &long, "value": 1 } })),
            query(format!("bills | {word}"), json!({})),
            query(format!("bills | where {word} = 1"), json!({})),
            query(format!("bills | where code = ${word}"), json!({})),
            query(format!("bills | where day = \"{word}\""), json!({})),
            query(format!("bills | take \"{word}\""), json!({})),
            query(format!("bills | where id = {}", "9".repeat(20_000)), json!({})),
            query(format!("bills | select code as {word}, day as {word}"), json!({})),
            query(format!("bills | select code as {word} | where {word}.a = 1"), json!({})),
        ];
        for (n, (path, body)) in requests.iter().enumerate() {
            let (status, answer) = send(path, body).await;
            // With 413, the server would not look at the name.
            assert!((400..500).contains(&status) && status != 413, "{n}: {status} {answer:.500}");
            let error: Json = serde_json::from_str(&answer).unwrap();
            for part in ["message", "detail", "hint"] {
                let text = error["error"][part].as_str().unwrap_or_default();
                assert!(text.len() < 1500, "{n}: {part} has {} bytes: {text:.300}", text.len());
            }
        }
    }
    server.stop().await;
}

/// A client that uploads slowly has only its own share of the memory.
/// Several tokens promise large bodies and send almost nothing. Another token must not notice it.
#[tokio::test(flavor = "multi_thread")]
async fn slow_uploads_of_some_tokens_do_not_stop_the_others() {
    let server = Server::start().await;
    add_paper(&server.db);
    let path = server.dir.join("shop.lobster");
    let slow = ["a", "b", "c", "d"]
        .map(|name| users::add_app(&path, name, Role::Write, None, Some(1)).unwrap());
    let file = "/v1/file?collection=papers&id=1&field=scan";
    for (method, path, size) in
        [("POST", "/v1/query", 1 << 20), ("POST", "/mcp", 1 << 20), ("PUT", file, MAX_FILE)]
    {
        let mut open = Vec::new();
        for i in 0..100 {
            let mut stream = server.connect().await;
            let head = format!(
                "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {}\r\n\
                 Lobster-File-Name: a.txt\r\nContent-Length: {size}\r\n\r\n{{",
                slow[i % slow.len()]
            );
            stream.write_all(head.as_bytes()).await.unwrap();
            open.push(stream);
        }
        sleep(Duration::from_millis(100)).await;
        for role in [Role::Write, Role::Admin] {
            let start = Instant::now();
            let query = server.send(role, "POST", "/v1/query", r#"{"query": "items"}"#).await;
            let saved = server.send(role, "PUT", file, "small").await;
            assert_eq!((query.0, saved.0), (200, 200), "{path} {role:?}");
            let time = start.elapsed();
            assert!(time < Duration::from_millis(700), "{path} {role:?} {time:?}");
        }
    }
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_token_has_a_rate_and_a_wrong_one_must_wait() {
    let dir = new_dir();
    let db = Database::create(dir.join("shop.lobster")).unwrap();
    let mut limits = Limits::new(256 << 20);
    limits.rate = 5;
    let server = Server::start_within(dir, db, None, limits).await;
    let mut limited = 0;
    for _ in 0..30 {
        let answer = whole(&server, request("GET", "/v1/info", &server.login(Role::Read), ""));
        let (head, body) = answer.await;
        if head.starts_with("http/1.1 429") {
            assert!(head.contains("retry-after: 1") && body.contains("rate_limited"), "{head}");
            limited += 1;
        }
    }
    assert!(limited >= 10, "{limited}");
    let wrong = request("GET", "/v1/info", "Authorization: Bearer lob_0\r\n", "");
    let mut refused = 0;
    for _ in 0..60 {
        let status = exchange(server.connect().await, &wrong).await.0;
        assert!([401, 429].contains(&status));
        refused += u32::from(status == 429);
    }
    assert!(refused >= 20, "{refused}");
    // Others behind the same proxy have a valid token.
    assert_eq!(server.send(Role::Admin, "GET", "/v1/info", "").await.0, 200);
    server.stop().await;
}

/// All clients behind one proxy have the same address.
#[tokio::test(flavor = "multi_thread")]
async fn wrong_tokens_never_stop_a_valid_one() {
    let server = Server::start().await;
    let routes = [("GET", "/v1/info"), ("GET", "/v1/describe"), ("POST", "/v1/query")];
    for i in 0..1000 {
        let (method, path) = routes[i % routes.len()];
        let wrong = request(method, path, &format!("Authorization: Bearer lob_{i}\r\n"), "");
        let status = exchange(server.connect().await, &wrong).await.0;
        match i {
            0..20 => assert_eq!(status, 401, "try {i}"),
            20..25 => assert_eq!(status, 429, "try {i}"),
            _ => assert!([401, 429].contains(&status), "try {i}: {status}"),
        }
        if i % 10 == 0 {
            assert_eq!(server.send(Role::Read, "GET", "/v1/info", "").await.0, 200, "try {i}");
        }
    }
    server.stop().await;
}

/// The memory for answers and the only place for an export are taken.
#[tokio::test(flavor = "multi_thread")]
async fn a_busy_server_says_so_but_never_after_a_write() {
    let dir = new_dir();
    let db = Database::create(dir.join("shop.lobster")).unwrap();
    let limits = Limits::new(256 << 20);
    let mut taken = Vec::new();
    for (name, kind, count) in [
        ("a", Kind::Responses, MAX_RESPONSE >> 10),
        ("b", Kind::Responses, MAX_RESPONSE >> 10),
        ("c", Kind::Responses, MAX_RESPONSE >> 10),
        ("d", Kind::Exports, 1),
    ] {
        let user = limits.user(name, true);
        taken.push(limits.take(&user, kind, count).await.unwrap());
    }
    let server = Server::start_within(dir, db, None, limits).await;
    let changes = vec![insert("a")["changes"][0].clone(); 5000];
    let body = json!({ "changes": changes }).to_string();
    let write = server.send(Role::Write, "POST", "/v1/write", &body);
    let check = format!("lobster-request-check: {}\r\n", "0a".repeat(16));
    let head = format!("{}{check}", server.login(Role::Read));
    let export = whole(&server, request("POST", "/v1/export", &head, r#"{"query": "items"}"#));
    // An agent also gets the answer to its write, but a query does not run.
    let call = |name: &str, arguments: Json| {
        rpc("tools/call", &json!({ "name": name, "arguments": arguments }))
    };
    let agent = call("write", json!({ "changes": changes }));
    let agent = server.send(Role::Write, "POST", "/mcp", &agent);
    let read = call("query", json!({ "query": "items" }));
    let read = server.send(Role::Read, "POST", "/mcp", &read);
    let ((status, answer), (busy, _), agent, read) = tokio::join!(write, export, agent, read);
    assert_eq!(agent.0, 200, "{}", agent.1);
    assert!(agent.1.len() > SMALL_RESPONSE && agent.1.contains("inserted_ids"), "{}", agent.1);
    assert_eq!(read.0, 503, "{}", read.1);
    // Also this answer tells to which request it belongs.
    assert!(busy.starts_with("http/1.1 503") && busy.contains(check.trim_end()), "{busy}");
    assert_eq!(status, 200, "{answer}");
    let answer: Json = serde_json::from_str(&answer).unwrap();
    assert_eq!(answer["inserted_ids"].as_array().unwrap().len(), 5000);
    assert_eq!(server.count(), "10000");
    drop(taken);
    server.stop().await;
}

/// The client sends all of its body before it reads.
#[tokio::test(flavor = "multi_thread")]
async fn a_client_can_read_why_its_large_request_failed() {
    let server = Server::start().await;
    let large = "a".repeat(20 << 20);
    let login = server.login(Role::Write);
    let chunked = format!(
        "POST /v1/write HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n{login}\
         Transfer-Encoding: chunked\r\n\r\n{:x}\r\n{large}\r\n0\r\n\r\n",
        large.len()
    );
    for (text, status) in [
        (request("POST", "/v1/write", &login, &large), 413),
        (chunked, 413),
        (request("POST", "/v1/write", "", &large), 401),
        (request("POST", "/v1/describe", &login, &large), 405),
    ] {
        let mut stream = server.connect().await;
        stream.write_all(text.as_bytes()).await.unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.unwrap();
        assert_eq!(answer.get(9..12), Some(status.to_string().as_str()), "{answer}");
        assert!(answer.ends_with("}}"), "{answer}");
    }
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_backup_tells_only_its_name() {
    let server = Server::start().await;
    let check = format!("lobster-request-check: {}\r\n", "0a".repeat(16));
    let head = format!("{}{check}", server.login(Role::Admin));
    let (head, answer) = whole(&server, request("POST", "/v1/backup", &head, "")).await;
    assert!(head.contains(check.trim_end()), "{head}");
    let answer: Json = serde_json::from_str(&answer).unwrap();
    let name = answer["file"].as_str().unwrap();
    assert!(name.starts_with("shop-") && !name.contains(['/', '\\']), "{name}");
    server.stop().await;
}

/// IPv6 comes after the start, and nobody or another program has the port there.
#[tokio::test(flavor = "multi_thread")]
async fn the_server_takes_the_address_of_ipv6_later_or_stops() {
    let start = async || {
        let without = |address: SocketAddr| async move {
            match address.ip().is_ipv6() {
                true => Err(io::ErrorKind::AddrNotAvailable.into()),
                false => TcpListener::bind(address).await,
            }
        };
        let listeners = Listeners::with("127.0.0.1:0".parse().unwrap(), without).await.unwrap();
        assert!(listeners.is_without_ipv6);
        let port = listeners.addresses().unwrap()[0].port();
        let dir = new_dir();
        let db = Database::create(dir.join("shop.lobster")).unwrap();
        (port, listeners, dir, db)
    };
    let (port, listeners, dir, db) = start().await;
    let server = Server::start_on(listeners, dir, db, None, Limits::new(256 << 20));
    let mut answer = None;
    for _ in 0..100 {
        sleep(Duration::from_millis(20)).await;
        if let Ok(stream) = TcpStream::connect((Ipv6Addr::LOCALHOST, port)).await {
            answer = Some(exchange(stream, request("GET", "/healthz", "", "")).await.0);
            break;
        }
    }
    assert_eq!(answer, Some(200));
    server.stop().await;

    let (port, listeners, dir, db) = start().await;
    let _other = TcpListener::bind((Ipv6Addr::LOCALHOST, port)).await.unwrap();
    let server = Server::start_on(listeners, dir, db, None, Limits::new(256 << 20));
    let state = timeout(Duration::from_secs(10), server.task).await.unwrap();
    assert_eq!(state.unwrap(), State::Taken);
}

/// The next id and the next number count hidden records too.
#[tokio::test(flavor = "multi_thread")]
async fn a_dry_run_does_not_tell_a_role_how_many_records_there_are() {
    let server = Server::start().await;
    let changes = json!({ "changes": [
        { "op": "create_collection", "collection": "bills",
          "fields": [
            { "name": "number", "type": "string", "auto": "B-{0000}" },
            { "name": "owner", "type": "string" }],
          "computed": [
            { "name": "label", "expression": "number" },
            { "name": "is_late", "expression": "id > 3" },
            { "name": "is_mine", "expression": "owner = \"anna\"" }] },
        { "op": "insert", "collection": "bills", "record": { "owner": "bob" } },
        { "op": "insert", "collection": "bills", "record": { "owner": "anna" } },
        { "op": "set_roles", "roles": [
            { "name": "own", "rule": "write bills where owner = me()" }] },
    ] });
    let (status, body) = server.send(Role::Admin, "POST", "/v1/write", &changes.to_string()).await;
    assert_eq!(status, 200, "{body}");
    let path = server.dir.join("shop.lobster");
    let secret = users::add_app(&path, "anna", Role::Write, Some("own"), Some(1)).unwrap();
    let head = format!("Authorization: Bearer {secret}\r\n");
    let dry_run = json!({ "dry_run": true, "changes": [
        { "op": "insert", "collection": "bills", "record": { "owner": "anna" } },
        { "op": "update", "collection": "bills", "id": 2, "record": { "owner": "anna" } },
    ] })
    .to_string();
    let limited = exchange(server.connect().await, request("POST", "/v1/write", &head, &dry_run));
    let (status, limited) = limited.await;
    assert_eq!(status, 200, "{limited}");
    let new = r#"{"collection":"bills","before":null,"after":{"owner":"anna","is_mine":true}}"#;
    assert!(limited.contains(new), "{limited}");
    // An old record of the client has its id.
    assert!(limited.contains(r#""id":"2""#), "{limited}");
    let (_, full) = server.send(Role::Write, "POST", "/v1/write", &dry_run).await;
    for part in [r#""id":"3""#, r#""number":"B-0003""#, r#""label":"B-0003""#, "is_late"] {
        assert!(full.contains(part) && !limited.contains(part), "{part}: {full} {limited}");
    }
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dry_run_of_a_role_that_sees_nothing_does_not_count_the_others() {
    let server = Server::start().await;
    let field = json!([{ "name": "owner", "type": "string" }]);
    let mut changes = vec![
        json!({ "op": "create_collection", "collection": "bills", "fields": field }),
        json!({ "op": "set_roles", "roles": [
            { "name": "own", "rule": "write bills where owner = me()" }] }),
    ];
    let of = |owner| json!({ "op": "insert", "collection": "bills", "record": { "owner": owner } });
    changes.extend((0..41).map(|_| of("bob")));
    let changes = json!({ "changes": changes }).to_string();
    assert_eq!(server.send(Role::Admin, "POST", "/v1/write", &changes).await.0, 200);
    let path = server.dir.join("shop.lobster");
    let secret = users::add_app(&path, "anna", Role::Write, Some("own"), Some(1)).unwrap();
    let head = format!("Authorization: Bearer {secret}\r\n");
    let write = json!({ "dry_run": true, "changes": [of("anna")] });
    let call = rpc("tools/call", &json!({ "name": "write", "arguments": write }));
    for (path, body) in [("/v1/write", write.to_string()), ("/mcp", call)] {
        let request = request("POST", path, &head, &body);
        let (status, answer) = exchange(server.connect().await, request).await;
        assert!(status == 200 && answer.contains("anna"), "{path}: {answer}");
        // It would be the record 42.
        assert!(!answer.contains("42"), "{path}: {answer}");
    }
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_version_of_the_schema_is_about_what_the_client_sees() {
    let server = Server::start().await;
    let field = json!([{ "name": "owner", "type": "string" }]);
    let write = async |changes: Json| {
        let body = json!({ "changes": changes }).to_string();
        let (status, answer) = server.send(Role::Admin, "POST", "/v1/write", &body).await;
        assert_eq!(status, 200, "{answer}");
    };
    write(json!([
        { "op": "create_collection", "collection": "bills", "fields": field },
        { "op": "set_roles", "roles": [
            { "name": "own", "rule": "write bills where owner = me()" }] },
    ]))
    .await;
    let path = server.dir.join("shop.lobster");
    let secret = users::add_app(&path, "anna", Role::Write, Some("own"), Some(1)).unwrap();
    let head = format!("Authorization: Bearer {secret}\r\n");
    let versions = async || {
        let limited = exchange(server.connect().await, request("GET", "/v1/schema", &head, ""));
        let limited = limited.await.1;
        assert!(!limited.contains("secret"), "{limited}");
        let full = server.send(Role::Write, "GET", "/v1/schema", "").await.1;
        [limited, full].map(|text| {
            let answer: Json = serde_json::from_str(&text).unwrap();
            answer["version"].as_str().unwrap().to_owned()
        })
    };
    let start = versions().await;
    let insert =
        |collection: &str| json!({ "op": "insert", "collection": collection, "record": {} });
    write(json!([insert("bills")])).await;
    assert_eq!(versions().await, start);
    // A role does not learn that somebody works on a collection that it cannot see.
    write(json!([
        { "op": "create_collection", "collection": "secrets", "fields": field },
        insert("secrets"),
        { "op": "set_checks", "collection": "secrets", "checks": [{ "condition": "id > 0" }] },
    ]))
    .await;
    let hidden = versions().await;
    assert_eq!(hidden[0], start[0]);
    assert_ne!(hidden[1], start[1]);
    write(json!([{ "op": "create_index", "collection": "bills", "field": "owner" }])).await;
    let shown = versions().await;
    assert!(shown[0] != hidden[0] && shown[1] != hidden[1]);
    // Only the condition is another one, so the rest of the answer is the same.
    let rules = |own: &str, other: &str| {
        json!([{ "op": "set_roles", "roles": [
            { "name": "own", "rule": own }, { "name": "other", "rule": other }] }])
    };
    let (own, wider) =
        ("write bills where owner = me()", "write bills where owner = me() or owner = \"bob\"");
    write(rules(wider, "read bills")).await;
    let changed = versions().await;
    assert_ne!(changed[0], shown[0]);
    assert_eq!(changed[1], shown[1]);
    assert_eq!(versions().await, changed);
    // The rule of another role is hidden.
    write(rules(wider, "read secrets")).await;
    assert_eq!(versions().await, changed);
    write(rules(own, "read secrets")).await;
    assert_eq!(versions().await, shown);
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_result_has_a_sign_that_changes_with_its_data() {
    let server = Server::start().await;
    let write = async |changes: Json| {
        let body = json!({ "changes": changes }).to_string();
        let (status, answer) = server.send(Role::Admin, "POST", "/v1/write", &body).await;
        assert_eq!(status, 200, "{answer}");
    };
    let insert = |collection: &str, record: Json| json!({ "op": "insert", "collection": collection, "record": record });
    write(json!([
        { "op": "create_collection", "collection": "makers",
          "fields": [{ "name": "name", "type": "string" }] },
        { "op": "create_collection", "collection": "parts",
          "fields": [{ "name": "maker", "type": "link makers" }] },
        insert("makers", json!({ "name": "a" })),
        insert("parts", json!({ "maker": "1" })),
        { "op": "keep_history", "days": 30 },
        { "op": "set_roles", "roles": [{ "name": "all", "rule": "read makers, parts" }] },
    ]))
    .await;
    let state = async |query: &str| {
        let body = json!({ "query": query }).to_string();
        let (status, answer) = server.send(Role::Write, "POST", "/v1/query", &body).await;
        assert_eq!(status, 200, "{answer}");
        let answer: Json = serde_json::from_str(&answer).unwrap();
        answer.get("state").map(|state| state.as_str().unwrap().to_owned())
    };
    let queries = ["items", "makers", "parts | select maker.name", "makers | where has(parts)"];
    let all = async || {
        let mut found = Vec::new();
        for query in queries {
            let state = state(query).await.unwrap();
            assert_eq!(state.len(), 32);
            found.push(state);
        }
        found
    };
    let mut last = all().await;
    assert_eq!(all().await, last);
    let steps = [
        (insert("items", json!({ "name": "x" })), [true, false, false, false]),
        (insert("makers", json!({ "name": "b" })), [false, true, true, true]),
        (insert("parts", json!({ "maker": "2" })), [false, false, true, true]),
        (json!({ "op": "create_index", "collection": "items", "field": "name" }), [true; 4]),
    ];
    for (change, expected) in steps {
        write(json!([change])).await;
        let now = all().await;
        let changed: Vec<_> = now.iter().zip(&last).map(|(a, b)| a != b).collect();
        assert_eq!(changed, expected, "{change}");
        last = now;
    }
    // A failed write and a dry run change nothing.
    let failed = json!({ "changes": [insert("items", json!({}))] }).to_string();
    assert_eq!(server.send(Role::Write, "POST", "/v1/write", &failed).await.0, 422);
    assert_eq!(all().await, last);
    // Earlier data has no sign, and a role would learn that somebody changed a hidden record.
    assert_eq!(state("items as of today()").await, None);
    let path = server.dir.join("shop.lobster");
    let secret = users::add_app(&path, "anna", Role::Read, Some("all"), Some(1)).unwrap();
    let head = format!("Authorization: Bearer {secret}\r\n");
    let query = request("POST", "/v1/query", &head, r#"{"query": "makers"}"#);
    let (status, answer) = exchange(server.connect().await, query).await;
    assert!(status == 200 && !answer.contains("state"), "{answer}");
    server.stop().await;
}
