//! A file that replaces only the one that the client read, and the SHA-256 that tells which one that is.

use super::contract::whole;
use super::*;

const PAPERS: &str = "/v1/file?collection=papers&field=scan";

fn hash(text: &str) -> String {
    lobster_core::File::new("a", None, text.as_bytes()).unwrap().sha256_text()
}

/// Anna has the papers 1, with a file, and 3, without one. Paper 2 belongs to Bob. Returns the token of
/// Anna, who can see only her papers.
async fn papers() -> (Server, String) {
    let server = Server::start().await;
    let changes = json!([
        { "op": "keep_history", "days": 30 },
        { "op": "create_collection", "collection": "papers", "fields": [
            { "name": "owner", "type": "string" },
            { "name": "pages", "type": "int" },
            { "name": "scan", "type": "file" } ] },
        { "op": "insert", "collection": "papers",
          "record": { "owner": "anna", "scan": { "name": "a.txt", "text": "mine" } } },
        { "op": "insert", "collection": "papers",
          "record": { "owner": "bob", "scan": { "name": "b.txt", "text": "BobMarker" } } },
        { "op": "insert", "collection": "papers", "record": { "owner": "anna" } },
        { "op": "set_roles",
          "roles": [{ "name": "own", "rule": "write papers where owner = me()" }] },
    ]);
    let (status, answer) = write(&server, &server.tokens[2], &changes).await;
    assert_eq!(status, 200, "{answer}");
    let path = server.dir.join("shop.lobster");
    let anna = users::add_app(&path, "anna", Role::Write, Some("own"), Some(1)).unwrap();
    (server, anna)
}

/// Returns the status, the head and the body.
async fn ask(
    server: &Server,
    token: &str,
    method: &str,
    path: &str,
    headers: &str,
    body: &str,
) -> (u16, String, String) {
    let head = format!("Authorization: Bearer {token}\r\n{headers}");
    let (head, body) = whole(server, request(method, path, &head, body)).await;
    (head[9..12].parse().unwrap(), head, body)
}

async fn write(server: &Server, token: &str, changes: &Json) -> (u16, String) {
    let body = json!({ "changes": changes }).to_string();
    let sign = server.sign(token, "POST", "/v1/write", &body).await;
    let (status, _, answer) = ask(server, token, "POST", "/v1/write", &sign, &body).await;
    (status, answer)
}

/// Replaces the file of a paper. `expected` is a hash, or `null`.
async fn put(
    server: &Server,
    token: &str,
    id: u64,
    expected: Option<&str>,
    text: &str,
) -> (u16, String) {
    let (more, header) = match expected {
        None => ("", String::new()),
        Some("null") => ("&expected=null", String::new()),
        Some(hash) => ("&expected=sha256", format!("Lobster-File-Expected: {hash}\r\n")),
    };
    let path = format!("{PAPERS}&id={id}{more}");
    let (status, _, answer) = ask(server, token, "PUT", &path, &header, text).await;
    (status, answer)
}

/// Returns the content, and the hash in the head.
async fn get(server: &Server, token: &str, id: u64) -> (String, String) {
    let (status, head, body) =
        ask(server, token, "GET", &format!("{PAPERS}&id={id}"), "", "").await;
    assert_eq!(status, 200, "{body}");
    let sent = head.lines().find_map(|line| line.strip_prefix("lobster-file-sha256: "));
    (body, sent.unwrap().to_owned())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_replaces_only_the_one_that_the_client_read() {
    let (server, anna) = papers().await;
    let (server, anna) = (&server, &*anna);
    let (mine, other) = (hash("mine"), hash("other"));
    assert_eq!(get(server, anna, 1).await, ("mine".into(), mine.clone()));

    for wrong in [&*other, "null"] {
        let (status, answer) = put(server, anna, 1, Some(wrong), "new").await;
        assert!(status == 409 && answer.contains("record_changed"), "{status} {answer}");
        assert!(!answer.contains(&mine) && !answer.contains(&other), "{answer}");
        assert_eq!(get(server, anna, 1).await.0, "mine");
    }
    assert_eq!(put(server, anna, 1, Some(&mine), "new").await.0, 200);
    assert_eq!(get(server, anna, 1).await, ("new".into(), hash("new")));
    assert_eq!(put(server, anna, 1, Some(&mine), "newer").await.0, 409);

    // Another name with the same content is the same file for a comparison.
    let header = "Lobster-File-Name: b.txt\r\n";
    let path = format!("{PAPERS}&id=1");
    assert_eq!(ask(server, anna, "PUT", &path, header, "new").await.0, 200);
    assert_eq!(get(server, anna, 1).await.1, hash("new"));
    let query = r#"{"query": "papers | where id = 1 | select scan"}"#;
    let (_, _, rows) = ask(server, anna, "POST", "/v1/query", "", query).await;
    assert!(rows.contains("b.txt") && rows.contains(&hash("new")), "{rows}");
    assert_eq!(put(server, anna, 1, Some(&hash("new")), "last").await.0, 200);

    // A null means that there is no file.
    assert_eq!(put(server, anna, 3, Some(&mine), "one").await.0, 409);
    assert_eq!(put(server, anna, 3, Some("null"), "one").await.0, 200);
    assert_eq!(put(server, anna, 3, Some("null"), "two").await.0, 409);

    // A write removes a file with the same comparison.
    let remove = |expected: Json| {
        json!([{ "op": "update", "collection": "papers", "id": 1,
                 "expected": { "scan": expected }, "record": { "scan": null } }])
    };
    let (status, answer) = write(server, anna, &remove(json!(mine))).await;
    assert!(status == 409 && !answer.contains(&hash("last")), "{status} {answer}");
    assert_eq!(write(server, anna, &remove(json!(hash("last")))).await.0, 200);
    assert_eq!(write(server, anna, &remove(json!(hash("last")))).await.0, 409);
    assert_eq!(write(server, anna, &remove(Json::Null)).await.0, 200);
    server.signal_stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn only_one_of_two_files_at_once_replaces_the_old_one() {
    let (server, anna) = papers().await;
    let mut old = "mine".to_owned();
    for round in 0..10 {
        let expected = hash(&old);
        let texts = [format!("left {round}"), format!("right {round}")];
        let one = async |text: &str| put(&server, &anna, 1, Some(&expected), text).await.0;
        let (left, right) = tokio::join!(one(&texts[0]), one(&texts[1]));
        assert!(matches!((left, right), (200, 409) | (409, 200)), "{left} {right}");
        old.clone_from(&texts[usize::from(right == 200)]);
        assert_eq!(get(&server, &anna, 1).await.0, old);
    }
    server.stop().await;
}

/// The answer tells nothing about a file that the client cannot see, also when the hash is right.
#[tokio::test(flavor = "multi_thread")]
async fn a_hidden_file_is_like_a_missing_one() {
    let (server, anna) = papers().await;
    let hidden = hash("BobMarker");
    for expected in [None, Some("null"), Some(&*hidden), Some(&*hash("other"))] {
        let (status, answer) = put(&server, &anna, 2, expected, "x").await;
        let missing = put(&server, &anna, 99, expected, "x").await;
        assert_eq!(missing.0, 404, "{}", missing.1);
        // The error repeats the id that the client sent.
        assert_eq!((status, answer), (404, missing.1.replace("99", "2")), "{expected:?}");
    }
    for expected in [Json::Null, json!(hidden), json!(hash("other")), json!("x")] {
        let ask = async |id: u64, op: &str| {
            let mut change = json!({ "op": op, "collection": "papers", "id": id, "expected": { "scan": expected } });
            if op == "update" {
                change["record"] = json!({ "scan": null });
            }
            write(&server, &anna, &json!([change])).await
        };
        for op in ["update", "delete"] {
            let missing = ask(99, op).await;
            assert_eq!(missing.0, 404, "{}", missing.1);
            let missing = missing.1.replace("99", "2");
            assert_eq!(ask(2, op).await, (404, missing), "{op} {expected}");
        }
    }
    assert_eq!(get(&server, &server.tokens[0], 2).await.0, "BobMarker");
    server.stop().await;
}

/// The body does not arrive, so a server that waits for it answers with 408.
#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_comparison_does_not_wait_for_the_file() {
    let (server, anna) = papers().await;
    let mine = hash("mine");
    let line = |value: &str| format!("Lobster-File-Expected: {value}\r\n");
    for (more, headers) in [
        ("", line(&mine)),
        ("&expected=null", line(&mine)),
        ("&expected=sha256", String::new()),
        ("&expected=sha256", line("")),
        ("&expected=sha256", line(&mine).repeat(2)),
        ("&expected=sha256", line(&mine.to_uppercase())),
        ("&expected=sha256", line(&mine[1..])),
        ("&expected=sha256", line(&format!("{mine}, {mine}"))),
        ("&expected=", line(&mine)),
        ("&expected=null&expected=null", String::new()),
    ] {
        let head = format!("Authorization: Bearer {anna}\r\n{headers}");
        let text = request("PUT", &format!("{PAPERS}&id=1{more}"), &head, "");
        let text = text.replacen("Content-Length: 0", "Content-Length: 1000", 1);
        let (head, answer) = whole(&server, text).await;
        assert!(head.starts_with("http/1.1 400"), "{more} {headers}: {head}");
        assert!(answer.contains("invalid_request"), "{answer}");
        let all = format!("{head}{answer}").to_lowercase();
        assert!(!all.contains(&mine[1..]), "{all}");
    }
    // The error of a field with another type does not have the hash either.
    let header = line(&mine);
    for field in ["owner", "pages"] {
        let path = format!("/v1/file?collection=papers&id=1&field={field}&expected=sha256");
        let (status, _, answer) = ask(&server, &anna, "PUT", &path, &header, "x").await;
        assert!(status == 400 && !answer.contains(&mine), "{status} {answer}");
    }
    let path = format!("{PAPERS}&id=1&expected=null");
    assert_eq!(ask(&server, &anna, "GET", &path, "", "").await.0, 400);
    assert_eq!(get(&server, &anna, 1).await.0, "mine");
    server.stop().await;
}

/// Who knows the hash of a file does not have the file.
#[tokio::test(flavor = "multi_thread")]
async fn a_hash_gives_nobody_the_content() {
    let (server, anna) = papers().await;
    let hidden = hash("BobMarker");
    let admin = server.tokens[2].clone();
    for scan in [
        json!(hidden),
        json!({ "sha256": hidden }),
        json!({ "name": "b.txt", "sha256": hidden }),
        // This is what a query returns for the file.
        json!({ "name": "b.txt", "type": "text/plain", "size": 9, "sha256": hidden }),
        json!({ "name": "b.txt", "content": null, "sha256": hidden }),
        json!({ "name": "b.txt", "text": "x", "sha256": hidden }),
    ] {
        let record = json!({ "owner": "anna", "scan": scan });
        for change in [
            json!({ "op": "insert", "collection": "papers", "record": record }),
            json!({ "op": "update", "collection": "papers", "id": 3, "record": record }),
        ] {
            for token in [&anna, &admin] {
                let (status, answer) = write(&server, token, &json!([change])).await;
                assert!(status == 400 && answer.contains("invalid_value"), "{scan}: {answer}");
                let load = format!("{{}}\n{change}\n");
                let (status, _, answer) = ask(&server, token, "POST", "/v1/load", "", &load).await;
                assert!(status == 400 && answer.contains("invalid_value"), "{scan}: {answer}");
                let args = json!({ "name": "write", "arguments": { "changes": [change] } });
                let call = rpc("tools/call", &args);
                let (_, _, answer) = ask(&server, token, "POST", "/mcp", "", &call).await;
                assert!(answer.contains("invalid_value"), "{scan}: {answer}");
            }
        }
    }
    let papers =
        server.db.query("papers | sort id | select scan", &QueryOptions::default()).unwrap();
    assert_eq!(papers.rows.len(), 3);
    assert_eq!(papers.rows[2][0].to_string(), "null");
    server.stop().await;
}

/// The hash of a purged file is in no answer: not in the history, not in the stored answer of the write,
/// and not in a dry run.
#[tokio::test(flavor = "multi_thread")]
async fn a_purge_removes_the_hash() {
    let (server, _) = papers().await;
    let admin = server.tokens[2].clone();
    let (first, second) = (hash("PurgeMarker"), hash("PurgeMarker 2"));
    let key = "Idempotency-Key: Zm9yIGEgdGVzdCBvbmx5XzE\r\n";
    let insert = json!({ "changes": [{ "op": "insert", "collection": "papers",
        "record": { "scan": { "name": "p.txt", "text": "PurgeMarker" } } }] })
    .to_string();
    let (status, _, answer) = ask(&server, &admin, "POST", "/v1/write", key, &insert).await;
    assert_eq!(status, 200, "{answer}");
    assert!(!answer.contains(&first), "{answer}");
    let answer: Json = serde_json::from_str(&answer).unwrap();
    assert_eq!(answer["inserted_ids"], json!(["4"]));
    assert_eq!(put(&server, &admin, 4, Some(&first), "PurgeMarker 2").await.0, 200);
    let update =
        json!([{ "op": "update", "collection": "papers", "id": 4, "record": { "pages": 2 } }]);
    let (_, answer) = write(&server, &admin, &update).await;
    let change = serde_json::from_str::<Json>(&answer).unwrap()["change"].as_u64().unwrap();

    let all = async || {
        let mut all = String::new();
        let undo = json!({ "dry_run": true, "changes": [{ "op": "undo", "change": change }] });
        let purge = json!({ "dry_run": true, "changes": [{ "op": "purge", "collection": "papers", "id": 4 }] });
        for (path, body) in [
            ("/v1/history", json!({ "collection": "papers", "id": "4" })),
            ("/v1/history", json!({ "change": change })),
            ("/v1/history", json!({ "change": change - 1 })),
            ("/v1/history", json!({})),
            ("/v1/query", json!({ "query": "papers" })),
            ("/v1/write", undo),
            ("/v1/write", purge),
        ] {
            let body = body.to_string();
            all += &ask(&server, &admin, "POST", path, "", &body).await.2;
        }
        let (_, head, answer) = ask(&server, &admin, "POST", "/v1/write", key, &insert).await;
        assert!(head.contains("lobster-replayed: yes"), "{head}");
        all + &answer
    };
    let before = all().await;
    assert!(before.contains(&first) && before.contains(&second), "{before}");
    let purge = json!([{ "op": "purge", "collection": "papers", "id": 4 }]);
    let (status, answer) = write(&server, &admin, &purge).await;
    assert!(status == 200 && !answer.contains(&second), "{status} {answer}");
    let after = all().await;
    assert!(!after.contains(&first) && !after.contains(&second), "{after}");
    // The other papers are there.
    assert!(after.contains(&hash("BobMarker")), "{after}");
    server.db.check().unwrap();
    server.stop().await;
}
