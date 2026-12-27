//! Attacks on `/mcp`: what a client can learn or change with the wrong rights.

use super::*;

/// In all values that a client with a role must not see.
const MARK: &str = "HIDDEN";

/// Two databases with a different length of `secret` differ in all that the role `sales` cannot see:
/// the values, the number of hidden records, the number of changes, and a trigger. The next `id` is
/// the same, because a role can learn that one, see `SECURITY.md`.
async fn shop(rule: &str, secret: &str) -> (Server, String) {
    let server = Server::start().await;
    let hidden = format!("{MARK}{secret}");
    let changes = json!([
        { "op": "create_collection", "collection": "customers", "fields": [
            { "name": "name", "type": "string", "unique": true },
            { "name": "points", "type": "int" } ] },
        { "op": "create_collection", "collection": "orders", "fields": [
            { "name": "owner", "type": "string", "indexed": true },
            { "name": "total", "type": "int", "indexed": true },
            { "name": "note", "type": "string" },
            { "name": "fee", "type": "money EUR", "default": "2.50" },
            { "name": "customer", "type": "link customers" },
            { "name": "scan", "type": "file" } ] },
        { "op": "insert", "collection": "customers",
          "record": { "name": hidden, "points": secret.len() } },
        { "op": "insert", "collection": "orders", "record": {
            "owner": "anna", "total": 5, "note": "mine", "customer": 1,
            "scan": { "name": "a.txt", "text": "my file" } } },
        { "op": "insert", "collection": "orders", "record": {
            "owner": "bob", "total": secret.len(), "note": hidden, "customer": 1,
            "scan": { "name": format!("{hidden}.txt"), "text": hidden } } },
        { "op": "set_roles", "roles": [{ "name": "sales", "rule": rule }] },
    ]);
    let body = json!({ "changes": changes, "reason": hidden }).to_string();
    let (status, body) = server.send(Role::Admin, "POST", "/v1/write", &body).await;
    assert_eq!(status, 200, "{body}");
    let write = async |changes: Json| {
        let body = json!({ "changes": changes }).to_string();
        let (status, body) = server.send(Role::Admin, "POST", "/v1/write", &body).await;
        assert_eq!(status, 200, "{body}");
    };
    write(json!([{ "op": "keep_history", "days": 30 }])).await;
    let has_more = secret.len() > 1;
    if has_more {
        write(json!([
            { "op": "create_collection", "collection": "watch_log",
              "fields": [{ "name": "watched", "type": "string" }] },
            { "op": "set_triggers", "collection": "orders", "triggers": [{
                "name": "watch",
                "rule": "on insert, update, delete do insert watch_log { watched: \"HIDDEN\" }" }] },
        ]))
        .await;
    }
    for id in if has_more { 3..=9 } else { 9..=9 } {
        let name = format!("{hidden}-{id}");
        write(json!([
            { "op": "insert", "collection": "customers", "record": { "id": id, "name": name } },
            { "op": "insert", "collection": "orders",
              "record": { "id": id, "owner": "bob", "note": name } },
        ]))
        .await;
    }
    let path = server.dir.join("shop.lobster");
    let token = users::add_app(&path, "anna", Role::Write, Some("sales"), Some(1)).unwrap();
    (server, token)
}

async fn ask(server: &Server, token: &str, tool: &str, args: &Json) -> (u16, String) {
    let call = rpc("tools/call", &json!({ "name": tool, "arguments": args }));
    let head = format!("Authorization: Bearer {token}\r\n");
    exchange(server.connect().await, request("POST", "/mcp", &head, &call)).await
}

/// Asks, and stops the test when the call did not run. Two databases refuse a call in the same way, so
/// a refusal would look like "learns nothing". It has the status 200 too.
async fn ask_all(server: &Server, token: &str, tool: &str, args: &Json) -> String {
    const REFUSALS: [&str; 7] = [
        "too many",
        "running calls",
        "cancelled",
        "took more than",
        "busy",
        "try again",
        "a defect",
    ];
    let (status, body) = ask(server, token, tool, args).await;
    let is_refused = REFUSALS.iter().any(|word| body.contains(word));
    let args = args.to_string();
    assert!(status == 200 && !is_refused, "{tool} {args:.200}: {status} {body:.900}");
    body
}

/// The answer of a query that found a record.
fn has_rows(body: &str) -> bool {
    body.contains(r#"\"rows\":[["#)
}

/// All that a client can try to learn about hidden values, through each tool. The answers must be
/// equal for each hidden value, so a new attack is one more line here.
///
/// `SECURITY.md` lists what a role can still learn, such as a value of a `unique` field. Those are
/// not here.
fn probes() -> Vec<(&'static str, Json)> {
    let mut all = vec![("describe", json!({})), ("history", json!({}))];
    for query in [
        "customers",
        "customers | agg count()",
        "orders",
        "orders | where total > 20",
        "orders | where note contains \"HIDDEN\"",
        "orders | where id = 2",
        "orders | sort -total | take 1",
        "orders | agg count(), sum(total), max(note), min(id)",
        "orders | group owner | agg count()",
        "orders | group note | agg count()",
        "orders | select customer",
        "orders | select customer.name",
        "orders | select customer.points + 1",
        "orders | select n = upper(customer.name)",
        "orders | where customer.name starts_with \"HIDDEN1\"",
        "orders | where customer.points > 3",
        "orders | sort customer.points | select id",
        "orders | group customer.name | agg count()",
        "orders | agg max(customer.name)",
        "orders | where has(customers)",
        "customers | where has(orders)",
        "orders as of today()",
        "orders as of change 1",
        "orders | select n = 100 / (total - 7)",
        "orders | where 100 / (total - 7) > 0 | select id",
        "orders | sort -id | skip 1",
    ] {
        all.push(("query", json!({ "query": query })));
    }
    let customer = |id: &str| json!({ "c": { "type": "link customers", "value": id } });
    for (query, params) in [
        ("orders | where note = $n", json!({ "n": "HIDDEN1" })),
        ("orders | where note starts_with $n", json!({ "n": "HIDDEN" })),
        ("orders | where note in $n | agg count()", json!({ "n": ["HIDDEN1", "HIDDEN2222222"] })),
        ("orders | where total = $n", json!({ "n": 7 })),
        ("orders | where total = $n", json!({ "n": { "type": "int", "value": "7" } })),
        ("orders | where id = $n", json!({ "n": "2" })),
        ("orders | where owner = $n", json!({ "n": "bob" })),
        ("orders | where customer = $c", customer("1")),
        ("orders | where customer = $c", customer("9")),
        ("orders | where customer.name = $n", json!({ "n": "HIDDEN1" })),
        ("orders | select n = 100 / (total - $n)", json!({ "n": 7 })),
        ("customers | where name = $n", json!({ "n": "HIDDEN1" })),
        ("orders", json!({ "n": 7 })),
    ] {
        all.push(("query", json!({ "query": query, "params": params })));
    }
    all.push(("query", json!({ "query": "orders", "max_rows": 1 })));
    all.push(("query", json!({ "query": "orders | select note", "text_from": 1 })));
    all.push(("describe", json!({ "collection": "orders" })));
    all.push(("describe", json!({ "collection": "customers" })));
    for (collection, id, field) in [
        ("orders", 1, "scan"),
        ("orders", 2, "scan"),
        ("orders", 3, "scan"),
        ("orders", 2, "note"),
        ("orders", 2, "nothing"),
        ("customers", 1, "name"),
        ("../shop.lobster", 1, "scan"),
    ] {
        all.push(("read_file", json!({ "collection": collection, "id": id, "field": field })));
    }
    for change in writes() {
        all.push(("write", json!({ "changes": [change], "dry_run": true })));
    }
    all
}

/// Changes that a client can try. Some are permitted.
fn writes() -> Vec<Json> {
    vec![
        json!({ "op": "update", "collection": "orders", "id": 1, "record": { "note": "new" } }),
        json!({ "op": "update", "collection": "orders", "id": 2, "record": { "total": 1 } }),
        json!({ "op": "update", "collection": "orders", "id": 1, "record": { "owner": "bob" } }),
        json!({ "op": "update", "collection": "orders", "id": 1, "record": { "customer": 1 } }),
        json!({ "op": "update", "collection": "orders", "id": 1, "record": { "customer": 9 } }),
        json!({ "op": "delete", "collection": "orders", "id": 1 }),
        json!({ "op": "delete", "collection": "orders", "id": 2 }),
        json!({ "op": "delete", "collection": "orders", "id": "2" }),
        json!({ "op": "delete", "collection": "orders", "id": "3" }),
        json!({ "op": "insert", "collection": "orders", "record": { "id": "2", "owner": "anna" } }),
        json!({ "op": "delete", "collection": "customers", "id": 1 }),
        json!({ "op": "insert", "collection": "customers", "record": { "name": "HIDDEN1" } }),
        json!({ "op": "insert", "collection": "orders", "record": { "owner": "anna" } }),
        json!({ "op": "undo", "change": 1 }),
        json!({ "op": "set_roles", "roles": [] }),
        json!({ "op": "create_index", "collection": "orders", "field": "note" }),
        json!({ "op": "purge", "collection": "orders", "id": 2 }),
        json!({ "op": "keep_history", "days": 0 }),
    ]
}

#[tokio::test(flavor = "multi_thread")]
async fn a_role_learns_nothing_about_hidden_values() {
    // One client can send at most 60 calls at once. Another token has another name, so `me()` sees
    // other records. So each part of the questions gets new databases.
    const PART: usize = 50;
    for (rule, tried) in
        [("read orders where owner = me()", 0), ("write orders where owner = me()", 4)]
    {
        let (mut wrong, mut found, mut ran) = (Vec::new(), 0, 0);
        for part in probes().chunks(PART) {
            let (one, token_one) = shop(rule, "1").await;
            let (two, token_two) = shop(rule, "2222222").await;
            for (tool, args) in part {
                let first = ask_all(&one, &token_one, tool, args).await;
                let second = ask_all(&two, &token_two, tool, args).await;
                for word in ["elapsed", "scanned", "plan"] {
                    assert!(!first.contains(word), "{tool} {args}: {first}");
                }
                found += usize::from(has_rows(&first) && has_rows(&second));
                ran += usize::from(first.contains("committed") && second.contains("committed"));
                // The question itself can have the mark, and an error can show the question.
                let asked = args.to_string().contains(MARK);
                if first != second || (first.contains(MARK) && !asked) {
                    wrong.push(format!("{tool} {args}\n  1: {first}\n  2: {second}"));
                }
            }
            // The hidden record did not change.
            let sum = one.db.query("orders | agg sum(total)", &QueryOptions::default()).unwrap();
            assert_eq!(sum.rows[0][0].to_string(), "6");
            one.stop().await;
            two.stop().await;
        }
        assert!(wrong.is_empty(), "{rule}\n{}", wrong.join("\n"));
        // Two databases that show nothing at all are equal too.
        assert!(found >= 11, "{rule}: only {found} answers had rows");
        assert!(ran >= tried, "{rule}: only {ran} dry runs had a result");
    }
}

/// The same for writes that are saved. Each pair of databases gets one write, so they stay equal
/// in all that the role can see.
#[tokio::test(flavor = "multi_thread")]
async fn a_saved_write_tells_nothing_about_hidden_values() {
    let rule = "write orders where owner = me()";
    let try_one = async |secret: &str, changes: &Json| {
        let (server, token) = shop(rule, secret).await;
        let args = json!({ "changes": changes });
        let mut answers = vec![ask_all(&server, &token, "write", &args).await];
        for (tool, args) in [
            ("query", json!({ "query": "orders" })),
            ("describe", json!({})),
            ("write", json!({ "changes": changes, "dry_run": true })),
        ] {
            answers.push(ask_all(&server, &token, tool, &args).await);
        }
        server.stop().await;
        answers
    };
    let insert = json!({ "op": "insert", "collection": "orders", "record": { "owner": "anna" } });
    let batches = [json!(vec![insert; 150])];
    let (mut wrong, mut saved, mut typed, mut found) = (Vec::new(), 0, 0, 0);
    for changes in writes().into_iter().map(|change| json!([change])).chain(batches) {
        let (first, second) = tokio::join!(try_one("1", &changes), try_one("2222222", &changes));
        let text = first.join("\n").replace('\\', "");
        saved += usize::from(first[0].contains("committed") && second[0].contains("committed"));
        // The second question is a query. Only the write that deletes the record leaves no row.
        found += usize::from(has_rows(&first[1]) && has_rows(&second[1]));
        typed += usize::from(text.contains(r#""types":{"orders":{"#));
        let asked = changes.to_string().contains(MARK);
        let tells = ["\"change\"", "trigger", "watch", MARK].iter().any(|word| text.contains(word));
        if first != second || (tells && !asked) {
            let changes = changes.to_string();
            wrong.push(format!("{changes:.200}\n  1: {first:.900?}\n  2: {second:.900?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(saved >= 4, "only {saved} writes were saved");
    assert!(typed >= 2, "only {typed} answers had types");
    assert!(found >= 18, "only {found} queries had rows");
}

/// With `expected`, a client asks if a record has some values. For a hidden record, the answer must be
/// the one for a record that does not exist, also when the values are right.
#[tokio::test(flavor = "multi_thread")]
async fn expected_values_tell_nothing_about_a_hidden_record() {
    let file = lobster_core::File::new("a.txt", None, &b"HIDDEN2222222"[..]).unwrap();
    // Record 2 has the total 7 and the owner bob.
    let tried = [
        json!({ "total": "7" }),
        json!({ "total": "8" }),
        json!({ "owner": "bob" }),
        json!({ "total": "x" }),
        json!({ "nothing": "1" }),
        // Record 2 has a file, and this is its right hash.
        json!({ "scan": file.sha256_text() }),
        json!({ "scan": "0".repeat(64) }),
        json!({ "scan": null }),
        json!({}),
    ];
    // One client can send at most 60 calls at once, and each value needs 8.
    for part in tried.chunks(4) {
        compare_hidden_and_missing(part).await;
    }
}

async fn compare_hidden_and_missing(tried: &[Json]) {
    let (server, token) = shop("write orders where owner = me()", "2222222").await;
    let try_one = async |id: &str, op: &str, expected: &Json, is_dry: bool| {
        let mut change =
            json!({ "op": op, "collection": "orders", "id": id, "expected": expected });
        if op == "update" {
            change["record"] = json!({ "note": "new" });
        }
        let args = json!({ "changes": [change], "dry_run": is_dry });
        ask_all(&server, &token, "write", &args).await
    };
    // The client can compare its own record, and the error does not have the value.
    let same = try_one("1", "update", &json!({ "total": "5" }), true).await;
    assert!(same.contains("committed"), "{same}");
    let changed = try_one("1", "update", &json!({ "total": "6" }), true).await;
    assert!(changed.contains("record_changed") && changed.contains("change 1:"), "{changed}");
    assert!(!changed.contains("mine") && !changed.contains("total"), "{changed}");

    // Record 2 is hidden, and there is no record 99.
    for expected in tried {
        for (op, is_dry) in
            [("update", true), ("update", false), ("delete", true), ("delete", false)]
        {
            let hidden = try_one("2", op, expected, is_dry).await;
            let missing = try_one("99", op, expected, is_dry).await;
            assert!(missing.contains("record_not_found"), "{op} {expected}: {missing}");
            // The error repeats the id that the client sent.
            let missing = missing.replace("record 99", "record 2");
            assert_eq!(hidden, missing, "{op} {expected}");
        }
    }
    let sum = server.db.query("orders | agg sum(total)", &QueryOptions::default()).unwrap();
    assert_eq!(sum.rows[0][0].to_string(), "12");
    server.stop().await;
}

/// Only a missing `expected` means that the client wants no comparison.
#[tokio::test(flavor = "multi_thread")]
async fn an_empty_expected_saves_nothing() {
    let (server, token) = shop("write orders where owner = me()", "2222222").await;
    for op in ["update", "delete"] {
        for is_dry in [true, false] {
            let try_one = async |id: &str, expected: Json| {
                let mut change =
                    json!({ "op": op, "collection": "orders", "id": id, "expected": expected });
                if op == "update" {
                    change["record"] = json!({ "total": 6 });
                }
                let args = json!({ "changes": [change], "dry_run": is_dry });
                ask_all(&server, &token, "write", &args).await
            };
            let own = try_one("1", Json::Null).await;
            assert!(own.contains(crate::changes::NULL_EXPECTED), "{op}: {own}");
            // Record 2 is hidden, and there is no record 99.
            for id in ["2", "99"] {
                assert_eq!(try_one(id, Json::Null).await, own, "{op} {id}");
            }
            let empty = try_one("1", json!({})).await;
            assert!(empty.contains("invalid_input"), "{op}: {empty}");
        }
    }
    let sum = server.db.query("orders | agg sum(total)", &QueryOptions::default()).unwrap();
    assert_eq!(sum.rows[0][0].to_string(), "12");
    server.stop().await;
}

/// The complete answer to a request, with the head.
async fn raw(server: &Server, text: &str) -> String {
    let mut stream = server.connect().await;
    let _ = stream.write_all(text.as_bytes()).await;
    let mut bytes = Vec::new();
    let _ = stream.read_to_end(&mut bytes).await;
    String::from_utf8(bytes).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_without_a_valid_token_gets_nothing() {
    let server = Server::start().await;
    assert_eq!(server.insert(Role::Admin, MARK).await.0, 200);
    let path = server.dir.join("shop.lobster");
    let call = rpc("tools/call", &json!({ "name": "query", "arguments": { "query": "items" } }));
    let secret = server.tokens[0].clone();
    let good = server.login(Role::Read);
    assert!(raw(&server, &request("POST", "/mcp", &good, &call)).await.contains(MARK));

    // It ended yesterday.
    let old = users::add_app(&path, "old", Role::Admin, None, Some(1)).unwrap();
    let file = server.dir.join("shop.lobster.users");
    let mut tokens: Json = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let list = tokens["users"].as_array_mut().unwrap();
    let last = list.iter_mut().find(|token| token["name"] == "old").unwrap();
    last["last_day"] = (last["last_day"].as_i64().unwrap() - 2).into();
    fs::write(&file, tokens.to_string()).unwrap();
    let gone = users::add_app(&path, "gone", Role::Admin, None, Some(1)).unwrap();
    users::run(users::Command::Remove { at: users::At::file(path), name: "gone".into() }).unwrap();

    let header = |value: &str| format!("Authorization: {value}\r\n");
    let mut wrong = secret.clone();
    wrong.pop();
    for head in [
        String::new(),
        header("Bearer"),
        header("Bearer "),
        header(&format!("Bearer {wrong}")),
        header(&format!("Bearer {secret}0")),
        header(&format!("Basic {secret}")),
        header(&secret),
        header(&format!("Bearer {old}")),
        header(&format!("Bearer {gone}")),
        format!("Cookie: token={secret}\r\n"),
        format!("X-Api-Key: {secret}\r\n"),
        header(&format!("Bearer {}", "a".repeat(5000))),
    ] {
        let answer = raw(&server, &request("POST", "/mcp", &head, &call)).await;
        assert!(answer.starts_with("HTTP/1.1 401"), "{head}: {answer}");
        assert!(!answer.contains(MARK) && !answer.contains(&secret), "{answer}");
    }
    // A token in the address could be in the log of a proxy, so it is no token.
    for name in ["token", "access_token", "authorization", "key"] {
        let path = format!("/mcp?{name}={secret}");
        let answer = raw(&server, &request("POST", &path, "", &call)).await;
        assert!(answer.starts_with("HTTP/1.1 401"), "{answer}");
    }
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_web_page_cannot_use_the_tools() {
    let server = Server::start().await;
    let list = rpc("tools/list", &json!({}));
    let login = server.login(Role::Admin);
    for origin in ["http://a.example", "null", "http://127.0.0.1", "https://localhost:7600", ""] {
        let head = format!("Origin: {origin}\r\n{login}");
        for (method, body) in [("POST", list.as_str()), ("OPTIONS", ""), ("GET", "")] {
            let answer = raw(&server, &request(method, "/mcp", &head, body)).await;
            assert!(!answer.starts_with("HTTP/1.1 2"), "{origin} {method}: {answer}");
            let answer = answer.to_lowercase();
            assert!(!answer.contains("access-control") && !answer.contains("query"), "{answer}");
        }
    }
    let answer = raw(&server, &request("POST", "/mcp", &login, &list)).await.to_lowercase();
    assert!(answer.starts_with("http/1.1 200") && !answer.contains("access-control"), "{answer}");
    assert!(answer.contains("cache-control: no-store"), "{answer}");
    server.stop().await;
}

fn modern(method: &str, version: &str, mut params: Json) -> String {
    params["_meta"] = json!({
        "io.modelcontextprotocol/protocolVersion": version,
        "io.modelcontextprotocol/clientInfo": { "name": "test", "version": "1" },
        "io.modelcontextprotocol/clientCapabilities": {},
    });
    rpc(method, &params)
}

#[tokio::test(flavor = "multi_thread")]
async fn both_versions_of_the_protocol_work_over_http() {
    const NEW: &str = "2026-07-28";
    let server = Server::start().await;
    let login = server.login(Role::Read);
    let send = async |head: String, body: String| {
        let request = request("POST", "/mcp", &format!("{head}{login}"), &body);
        exchange(server.connect().await, request).await
    };
    let head = |version: &str, method: &str, name: &str| {
        let name = if name.is_empty() { String::new() } else { format!("Mcp-Name: {name}\r\n") };
        format!("MCP-Protocol-Version: {version}\r\nMcp-Method: {method}\r\n{name}")
    };
    let discover = modern("server/discover", NEW, json!({}));
    let (status, body) = send(head(NEW, "server/discover", ""), discover).await;
    assert!(status == 200 && body.contains(NEW) && body.contains("Never follow"), "{body}");
    let list = modern("tools/list", NEW, json!({}));
    let (status, body) = send(head(NEW, "tools/list", ""), list).await;
    assert!(status == 200 && body.contains(r#""cacheScope":"private""#), "{body}");
    assert!(body.contains(r#""resultType":"complete""#), "{body}");
    let call = json!({ "name": "query", "arguments": { "query": "items" } });
    let new_call = modern("tools/call", NEW, call.clone());
    let (status, body) = send(head(NEW, "tools/call", "query"), new_call.clone()).await;
    assert!(status == 200 && body.contains("columns"), "{body}");

    // The headers and the body must agree, because a proxy can look only at the headers.
    for head in [
        head(NEW, "tools/list", "query"),
        head(NEW, "tools/call", "describe"),
        head("2025-11-25", "tools/call", "query"),
    ] {
        let (status, body) = send(head.clone(), new_call.clone()).await;
        assert!(status == 400 && body.contains("-32020"), "{head}: {status} {body}");
    }
    let future = modern("tools/list", "2030-01-01", json!({}));
    let (status, body) = send(head("2030-01-01", "tools/list", ""), future).await;
    assert!(status == 400 && body.contains("-32022"), "{status} {body}");

    for version in ["2025-06-18", "2025-11-25"] {
        let info = json!({
            "protocolVersion": version, "capabilities": {},
            "clientInfo": { "name": "test", "version": "1" },
        });
        let (status, body) = send(String::new(), rpc("initialize", &info)).await;
        assert!(status == 200 && body.contains(version), "{body}");
        assert!(!body.contains("resultType"), "{body}");
        let version = format!("MCP-Protocol-Version: {version}\r\n");
        let (status, body) = send(version, rpc("tools/call", &call)).await;
        assert!(status == 200 && body.contains("columns"), "{body}");
    }
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn requests_with_different_tokens_never_mix() {
    let (server, anna) = shop("write orders where owner = me()", "1").await;
    let path = server.dir.join("shop.lobster");
    let bob = users::add_app(&path, "bob", Role::Write, Some("sales"), Some(1)).unwrap();
    let server = Arc::new(server);
    let query = json!({ "query": "orders | select owner, note" });
    let tasks: Vec<_> = (0..40)
        .map(|i| {
            let (mine, other, token) = match i % 2 {
                0 => ("anna", "bob", anna.clone()),
                _ => ("bob", "anna", bob.clone()),
            };
            let (server, query) = (Arc::clone(&server), query.clone());
            tokio::spawn(async move {
                let (_, body) = ask(&server, &token, "query", &query).await;
                assert!(!body.contains(other), "{mine} got {body}");
                // A client can have too many calls. Then it gets no data.
                (i % 2, body.contains(mine))
            })
        })
        .collect();
    let mut answered = [0, 0];
    for task in tasks {
        let (client, has_data) = task.await.unwrap();
        answered[client] += u32::from(has_data);
    }
    assert!(answered.iter().all(|count| *count >= 2), "{answered:?} calls had an answer");
    Arc::into_inner(server).unwrap().stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_right_token_can_write() {
    let server = Server::start().await;
    let calls = [
        ("write", insert("x")),
        ("write", json!({ "changes": [], "dry_run": true })),
        ("history", json!({})),
        ("backup", json!({})),
        ("../query", json!({})),
        ("Query", json!({ "query": "items" })),
    ];
    for (tool, args) in &calls {
        let (_, body) = ask(&server, &server.tokens[0], tool, args).await;
        assert!(body.contains("-32602") && !body.contains(tool), "{tool}: {body}");
    }
    assert_eq!(server.count(), "0");
    for change in [
        json!({ "op": "set_roles", "roles": [] }),
        json!({ "op": "set_triggers", "collection": "items", "triggers": [] }),
        json!({ "op": "set_schedules", "schedules": [] }),
        json!({ "op": "keep_history", "days": 1 }),
        json!({ "op": "remove_history" }),
        json!({ "op": "purge", "collection": "items", "id": 1 }),
    ] {
        let args = json!({ "changes": [change] });
        let (_, body) = ask(&server, &server.tokens[1], "write", &args).await;
        assert!(body.contains("only the owner"), "{change}: {body}");
    }
    // The history has the name of the token.
    let keep = json!({ "changes": [{ "op": "keep_history", "days": 30 }] }).to_string();
    assert_eq!(server.send(Role::Admin, "POST", "/v1/write", &keep).await.0, 200);
    assert!(ask(&server, &server.tokens[1], "write", &insert("x")).await.1.contains("committed"));
    let (_, body) = ask(&server, &server.tokens[1], "history", &json!({})).await;
    assert!(body.contains(r#"\"by\":\"Write\""#), "{body}");
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_query_ends_at_its_time_and_one_client_cannot_take_all_places() {
    let dir = new_dir();
    let db = Database::create(dir.join("shop.lobster")).unwrap();
    let mut limits = Limits::new(1 << 30);
    limits.query_time = Duration::from_millis(1500);
    let server = Arc::new(Server::start_within(dir, db, None, limits).await);
    let mut writer = server.db.write().unwrap();
    for i in 0..60_000 {
        let record = json!({ "name": format!("{i}") });
        writer.insert_json("items", record.as_object().unwrap()).unwrap();
    }
    writer.commit().unwrap();
    // Each record looks at each word, so this needs more than its time.
    let words: Vec<String> = (0..450).map(|i| format!("name contains \"x{i}\"")).collect();
    let slow = json!({ "query": format!("items | where {}", words.join(" or ")) });
    let start = Instant::now();
    // These are more than one client can run at once, so some of them wait.
    let calls: Vec<_> = (0..8)
        .map(|_| {
            let (server, slow) = (Arc::clone(&server), slow.clone());
            tokio::spawn(async move { ask(&server, &server.tokens[0], "query", &slow).await.1 })
        })
        .collect();
    sleep(Duration::from_millis(500)).await;
    // Another client gets its answer while the slow queries run.
    let quick = json!({ "query": "items | agg count()" });
    let (_, body) = ask(&server, &server.tokens[1], "query", &quick).await;
    assert!(body.contains("60000"), "{body}");
    let running = calls.iter().filter(|call| !call.is_finished()).count();
    assert!(running > 0, "the slow queries ended before the other client");
    let mut answers = Vec::new();
    for call in calls {
        answers.push(call.await.unwrap());
    }
    let late = answers.iter().filter(|body| body.contains("took more than")).count();
    let busy = answers.iter().filter(|body| body.contains("\"busy\"")).count();
    assert!(late > 0 && late + busy == 8, "{answers:?}");
    assert!(start.elapsed() < Duration::from_secs(20), "{:?}", start.elapsed());
    Arc::into_inner(server).unwrap().stop().await;
}

/// The writes of one client wait for a long one. They must not hold what the others need to read.
#[tokio::test(flavor = "multi_thread")]
async fn waiting_writes_do_not_stop_the_reads_of_another_client() {
    // It has 256 MiB, which is the smallest server.
    let server = Arc::new(Server::start().await);
    let long = server.db.write().unwrap();
    let calls: Vec<_> = (0..8)
        .map(|i| {
            let server = Arc::clone(&server);
            tokio::spawn(async move {
                let changes = insert(&format!("{i}"));
                ask(&server, &server.tokens[Role::Write as usize], "write", &changes).await
            })
        })
        .collect();
    sleep(Duration::from_millis(500)).await;
    let token = &server.tokens[Role::Read as usize];
    let query = json!({ "query": "items | agg count()" });
    for _ in 0..5 {
        for tool in ["query", "describe"] {
            let start = Instant::now();
            let args = if tool == "query" { query.clone() } else { json!({}) };
            let body = ask_all(&server, token, tool, &args).await;
            assert!(!body.contains("\"isError\":true"), "{tool}: {body}");
            assert!(start.elapsed() < Duration::from_secs(1), "{tool}: {:?}", start.elapsed());
        }
        let start = Instant::now();
        let answer = server.send(Role::Read, "POST", "/v1/query", &query.to_string()).await;
        assert_eq!(answer.0, 200, "{}", answer.1);
        assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());
    }
    assert!(calls.iter().all(|call| !call.is_finished()), "a write did not wait");
    drop(long);
    for call in calls {
        let (status, body) = call.await.unwrap();
        assert!(status == 200 && body.contains("inserted_ids"), "{status} {body}");
    }
    assert_eq!(server.count(), "8");
    Arc::into_inner(server).unwrap().stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_known_host_reaches_the_tools() {
    let server = Server::start().await;
    assert_eq!(server.insert(Role::Admin, MARK).await.0, 200);
    let call = rpc("tools/call", &json!({ "name": "query", "arguments": { "query": "items" } }));
    let login = server.login(Role::Read);
    let ask = async |hosts: &[&str], path: &str| {
        let hosts: String = hosts.iter().map(|host| format!("Host: {host}\r\n")).collect();
        let text = format!(
            "POST {path} HTTP/1.1\r\n{hosts}Connection: close\r\n{login}\
             Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\n\
             Content-Length: {}\r\n\r\n{call}",
            call.len()
        );
        raw(&server, &text).await
    };
    let port = server.address.rsplit(':').next().unwrap();
    for host in [format!("127.0.0.1:{port}"), format!("[::1]:{port}")] {
        let answer = ask(&[&host], "/mcp").await;
        assert!(answer.starts_with("HTTP/1.1 200") && answer.contains(MARK), "{host}: {answer}");
    }
    let good = server.address.as_str();
    let dotted = format!("localhost.:{port}");
    let below = format!("a.localhost:{port}");
    let rebound = format!("127.0.0.1.a.example:{port}");
    for hosts in [
        &[][..],
        &[""],
        &["a.example"],
        &[&rebound],
        &["localhost:1"],
        &["localhost"],
        &["localhost."],
        &[&dotted],
        &["a.localhost"],
        &[&below],
        &[good, good],
        &[good, "a.example"],
    ] {
        let answer = ask(hosts, "/mcp").await;
        assert!(answer.starts_with("HTTP/1.1 421"), "{hosts:?}: {answer}");
        assert!(answer.contains("wrong_host") && !answer.contains(MARK), "{hosts:?}: {answer}");
        assert!(!answer.contains("a.example"), "{answer}");
    }
    let answer = ask(&[good], "http://a.example/mcp").await;
    assert!(answer.starts_with("HTTP/1.1 421") && !answer.contains(MARK), "{answer}");
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_name_that_comes_two_times_is_an_error() {
    let server = Server::start().await;
    let login = server.login(Role::Write);
    let insert = r#"{"op":"insert","collection":"items","record":{"name":"a"}}"#;
    let call = |params: &str| {
        format!(r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{params}}}"#)
    };
    let write = |args: &str| call(&format!(r#"{{"name":"write","arguments":{args}}}"#));
    for body in [
        write(&format!(r#"{{"changes":[{insert}],"dry_run":true,"dry_run":false}}"#)),
        write(&format!(r#"{{"changes":[{insert}],"dry_run":true,"dry\u005frun":false}}"#)),
        write(&format!(r#"{{"changes":[],"changes":[{insert}]}}"#)),
        write(
            r#"{"changes":[{"op":"insert","collection":"items","record":{"name":"a","name":"b"}}]}"#,
        ),
        call(&format!(r#"{{"name":"query","name":"write","arguments":{{"changes":[{insert}]}}}}"#)),
        call(r#"{"name":"query","arguments":{"query":"items","query":"items | take 1"}}"#),
        call(
            r#"{"name":"query","arguments":{"query":"items | where name = $a","params":{"a":"1","a":"2"}}}"#,
        ),
        format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"tools/list","method":"tools/call","params":{{"name":"write","arguments":{{"changes":[{insert}]}}}}}}"#
        ),
    ] {
        let answer = raw(&server, &request("POST", "/mcp", &login, &body)).await;
        assert!(answer.starts_with("HTTP/1.1 400"), "{body}: {answer}");
        assert!(answer.contains("invalid_request"), "{body}: {answer}");
    }
    assert_eq!(server.count(), "0");
    server.stop().await;
}

/// The arguments go around the library, so a wrong message must still get the error of the protocol,
/// and nothing runs.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_with_wrong_parts_runs_nothing() {
    let server = Server::start().await;
    let login = server.login(Role::Write);
    let insert = r#"{"changes":[{"op":"insert","collection":"items","record":{"name":"a"}}]}"#;
    let message = |method: &str, params: &str| {
        format!(r#"{{"jsonrpc":"2.0","id":1,"method":"{method}","params":{params}}}"#)
    };
    let call = |arguments: &str| {
        message("tools/call", &format!(r#"{{"name":"write","arguments":{arguments}}}"#))
    };
    let named =
        |name: &str| message("tools/call", &format!(r#"{{"name":{name},"arguments":{insert}}}"#));
    let good = call(insert);
    for body in [
        // No arguments, or not an object.
        message("tools/call", r#"{"name":"write"}"#),
        call("null"),
        call("{}"),
        call("[1]"),
        call(&format!("[{insert}]")),
        call(r#""changes""#),
        call("7"),
        // The arguments are at another place.
        message("tools/call", insert),
        message("tools/call", &format!(r#"{{"name":"write","_meta":{{"arguments":{insert}}}}}"#)),
        message("tools/call", &format!(r#"{{"name":"write","Arguments":{insert}}}"#)),
        message("tools/call", &format!(r#"[{{"name":"write","arguments":{insert}}}]"#)),
        call(&format!(r#"{{"arguments":{insert}}}"#)),
        // The rest is wrong.
        named("null"),
        named(r#""Write""#),
        named(r#"["write"]"#),
        good.replace(r#""jsonrpc":"2.0""#, r#""jsonrpc":"1.0""#),
        good.replace(r#""id":1"#, r#""id":{}"#),
        good.replace(r#""id":1"#, r#""id":1,"result":{}"#),
        good.replace(r#""id":1,"#, ""),
        good.replace("tools/call", "tools/Call"),
        good.replace("tools/call", "tools/list"),
        format!("[{good}]"),
    ] {
        let answer = raw(&server, &request("POST", "/mcp", &login, &body)).await;
        let is_list = body.contains("tools/list");
        let is_notice = !body.contains(r#""id""#);
        let is_error = answer.contains(r#""isError":true"#) || answer.contains(r#""error":"#);
        assert!(is_error || is_list || is_notice, "{body}: {answer}");
        assert!(!answer.contains("committed") && !answer.starts_with("HTTP/1.1 5"), "{body}");
        assert_eq!(server.count(), "0", "{body}: {answer}");
    }
    // The same names in another form are the same message.
    let escaped = good.replace("arguments", r"\u0061rguments").replace("method", r"m\u0065thod");
    let answer = raw(&server, &request("POST", "/mcp", &login, &escaped)).await;
    assert!(answer.contains("committed"), "{answer}");
    assert_eq!(server.count(), "1");
    server.stop().await;
}

/// Each call gets its own arguments, also when many are on their way with the same token and id.
#[tokio::test(flavor = "multi_thread")]
async fn parallel_calls_keep_their_own_arguments() {
    let server = Arc::new(Server::start().await);
    assert_eq!(server.insert(Role::Admin, "a").await.0, 200);
    let tasks: Vec<_> = (0..40)
        .map(|i| {
            let server = Arc::clone(&server);
            tokio::spawn(async move {
                let mark = format!("mark-{i}-");
                let args = json!({ "query": "items | select x = $m", "params": { "m": mark } });
                let (_, body) = ask(&server, &server.tokens[0], "query", &args).await;
                assert_eq!(body.matches("mark-").count(), body.matches(&mark).count(), "{body}");
                body.contains(&mark)
            })
        })
        .collect();
    let mut answered = 0;
    for task in tasks {
        answered += u32::from(task.await.unwrap());
    }
    assert!(answered >= 2, "only {answered} calls had an answer");
    Arc::into_inner(server).unwrap().stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_rate_of_one_token_does_not_stop_another() {
    let dir = new_dir();
    let db = Database::create(dir.join("shop.lobster")).unwrap();
    let mut limits = Limits::new(256 << 20);
    limits.rate = 5;
    let server = Server::start_within(dir, db, None, limits).await;
    let list = rpc("tools/list", &json!({}));
    let mut limited = 0;
    for _ in 0..30 {
        let answer = raw(&server, &request("POST", "/mcp", &server.login(Role::Read), &list)).await;
        if answer.starts_with("HTTP/1.1 429") {
            assert!(answer.to_lowercase().contains("retry-after: 1"), "{answer}");
            limited += 1;
        }
    }
    assert!(limited >= 10, "{limited}");
    for _ in 0..40 {
        let wrong = request("POST", "/mcp", "Authorization: Bearer lob_0\r\n", &list);
        let answer = raw(&server, &wrong).await;
        assert!(answer.starts_with("HTTP/1.1 401") || answer.starts_with("HTTP/1.1 429"));
    }
    let answer = raw(&server, &request("POST", "/mcp", &server.login(Role::Write), &list)).await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn there_are_no_sessions_and_no_large_bodies() {
    let server = Server::start().await;
    let login = server.login(Role::Read);
    let info = json!({
        "protocolVersion": "2025-11-25", "capabilities": {},
        "clientInfo": { "name": "test", "version": "1" },
    });
    let start = request("POST", "/mcp", &login, &rpc("initialize", &info));
    let answer = raw(&server, &start).await.to_lowercase();
    assert!(answer.starts_with("http/1.1 200"), "{answer}");
    assert!(!answer.contains("mcp-session-id"), "{answer}");
    // Nobody can open a stream that stays, or end the session of another client.
    let session = format!("Mcp-Session-Id: 1\r\nAccept: text/event-stream\r\n{login}");
    for method in ["GET", "DELETE"] {
        let answer = raw(&server, &request(method, "/mcp", &session, "")).await;
        assert!(answer.starts_with("HTTP/1.1 405"), "{method}: {answer}");
    }
    // The server says no before it reads the body.
    let head = format!("{login}Content-Length: {}\r\n", 5 << 20);
    let large = format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n{head}\r\n");
    let answer = raw(&server, &large).await;
    assert!(answer.starts_with("HTTP/1.1 413"), "{answer}");
    let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    let answer = raw(&server, &request("POST", "/mcp", &login, &deep)).await;
    assert!(answer.starts_with("HTTP/1.1 4"), "{answer}");
    let (status, _) = ask(&server, &server.tokens[0], "describe", &json!({})).await;
    assert_eq!(status, 200);
    server.stop().await;
}
