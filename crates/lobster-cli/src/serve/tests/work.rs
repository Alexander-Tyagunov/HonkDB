//! The limit for the work of one write.

use lobster_core::History;

use super::*;

/// The bytes of the large note. A server with 512 MiB of memory or more takes it in one request.
const LARGE: usize = 3_500_000;

/// A server with a large note and a small one.
async fn start() -> Server {
    let server = Server::start().await;
    let add = |writer: &mut lobster_core::Writer<'_>| {
        let fields = json!([{ "name": "text", "type": "string" }, { "name": "kind", "type": "string" },
            { "name": "n", "type": "int" }]);
        writer.create_collection("notes", serde_json::from_value(fields).unwrap())?;
        for text in ["x".repeat(LARGE), "small".to_owned()] {
            let note = json!({ "text": text, "kind": "a", "n": 0 });
            writer.insert_json("notes", note.as_object().unwrap())?;
        }
        Ok(())
    };
    server.db.change(add).unwrap();
    server
}

/// Changes one note many times. Each change is another one, and `expected` is always right.
fn updates(count: usize, id: &str, is_compared: bool) -> Vec<Json> {
    let one = |n: usize| {
        let mut change = json!({ "op": "update", "collection": "notes", "id": id,
            "record": { "n": (n + 1).to_string() } });
        if is_compared {
            change["expected"] = json!({ "kind": "a" });
        }
        change
    };
    (0..count).map(one).collect()
}

fn numbers(server: &Server) -> String {
    let result = server.db.query("notes | select n", &QueryOptions::default()).unwrap();
    result.rows.iter().map(|row| row[0].to_string()).collect::<Vec<_>>().join(" ")
}

async fn write(server: &Server, changes: Vec<Json>) -> (u16, Json) {
    let body = json!({ "changes": changes }).to_string();
    let (status, answer) = server.send(Role::Write, "POST", "/v1/write", &body).await;
    (status, serde_json::from_str(&answer).unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn many_changes_of_a_large_record_stop_at_the_limit() {
    let server = start().await;
    for is_compared in [false, true] {
        // The other writer waits only until the limit.
        let (large, small) = tokio::join!(
            write(&server, updates(2000, "1", is_compared)),
            server.insert(Role::Admin, "other")
        );
        let (status, answer) = large;
        assert_eq!(
            (status, &answer["error"]["code"]),
            (422, &json!("write_too_large")),
            "{answer}"
        );
        let hint = answer["error"]["hint"].as_str().unwrap();
        assert!(hint.contains("fewer changes"), "{hint}");
        // 128 MiB have the note 38 times, and a change needs it two times or more.
        let position = answer["error"]["position"].as_u64().unwrap();
        assert!((10..=40).contains(&position), "{position}");
        assert_eq!(small.0, 200, "{}", small.1);
        assert_eq!(numbers(&server), "0 0");
    }
    assert_eq!(server.count(), "2");

    // An agent has the same limit, and so has a load of this size.
    let call = json!({ "name": "write", "arguments": { "changes": updates(500, "1", true) } });
    let answer = server.send(Role::Write, "POST", "/mcp", &rpc("tools/call", &call)).await.1;
    assert!(answer.contains("write_too_large"), "{answer}");
    let lines: String = updates(500, "1", true).iter().map(|line| format!("{line}\n")).collect();
    let load = format!("{{}}\n{lines}");
    let (status, answer) = server.send(Role::Write, "POST", "/v1/load", &load).await;
    assert!(status == 422 && answer.contains("write_too_large"), "{status} {answer}");
    assert_eq!(numbers(&server), "0 0");
    server.stop().await;
}

/// Half of the papers. An undo reads each of them and keeps its state, so this needs 154 MB.
const PART: usize = 22;

/// A server with 154 MB of papers, and the number of the change that added half of them.
async fn start_with_papers() -> (Server, u64) {
    let server = Server::start().await;
    let create = |writer: &mut lobster_core::Writer<'_>| {
        writer.set_history(Some(History { days: None }))?;
        let fields = json!([{ "name": "text", "type": "string" }, { "name": "kind", "type": "string" },
            { "name": "no", "type": "string" }, { "name": "total", "type": "decimal" },
            { "name": "n", "type": "int" }]);
        writer.create_collection("papers", serde_json::from_value(fields).unwrap())
    };
    server.db.change(create).unwrap();
    for part in 0..2 {
        let add = move |writer: &mut lobster_core::Writer<'_>| {
            (0..PART).try_for_each(|i| {
                let n = part * PART + i;
                let paper = json!({ "text": "x".repeat(LARGE), "kind": format!("k{n}"), "n": n });
                writer.insert_json("papers", paper.as_object().unwrap()).map(drop)
            })
        };
        server.db.change(add).unwrap();
    }
    let number = server.db.read().unwrap().changes(None, 1).unwrap()[0].number;
    (server, number)
}

/// The changes that need all papers, each as one request.
fn changes_of_all_papers(number: u64) -> Vec<Json> {
    let kinds: Vec<_> = (0..2 * PART).map(|n| format!("k{n}")).collect();
    let mut changes = vec![
        json!({ "op": "create_index", "field": "kind" }),
        json!({ "op": "set_rules", "field": "kind", "required": true }),
        json!({ "op": "set_rules", "field": "kind", "unique": true }),
        json!({ "op": "set_choices", "field": "kind", "choices": kinds }),
        json!({ "op": "set_currency", "field": "total", "currency": "EUR" }),
        json!({ "op": "set_numbers", "field": "no", "auto": "{year}/{00}" }),
        json!({ "op": "set_checks", "checks": [{ "condition": "n >= 0" }] }),
        json!({ "op": "set_computed", "computed": [{ "name": "twice", "expression": "n * 2" }] }),
        json!({ "op": "set_unique_together", "unique_together": [["kind", "n"]] }),
    ];
    for change in &mut changes {
        change["collection"] = json!("papers");
    }
    changes.push(json!({ "op": "undo", "change": number }));
    changes
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_of_all_records_stops_at_the_limit() {
    let (server, number) = start_with_papers().await;
    let state = || {
        let snapshot = server.db.read().unwrap();
        let last = snapshot.changes(None, 1).unwrap()[0].number;
        (snapshot.catalog().collection("papers").unwrap().clone(), last)
    };
    let mut before = state();
    for change in changes_of_all_papers(number) {
        for is_dry in [true, false] {
            let body = json!({ "changes": [change], "dry_run": is_dry }).to_string();
            // Both wait for this writer, so they can come into one commit.
            let first = server.db.write().unwrap();
            let release = async {
                sleep(Duration::from_millis(100)).await;
                drop(first);
            };
            let (large, small, ()) = tokio::join!(
                server.send(Role::Write, "POST", "/v1/write", &body),
                server.insert(Role::Admin, "other"),
                release
            );
            let (status, answer) = large;
            assert!(status == 422 && answer.contains("write_too_large"), "{body}: {answer}");
            assert_eq!(small.0, 200, "{body}: {}", small.1);
            // Only the other writer saved something.
            before.1 += 1;
            assert!(state() == before, "{body} saved something");
        }
    }
    let index = json!({ "op": "create_index", "collection": "papers", "field": "kind" });
    let call = json!({ "name": "write", "arguments": { "changes": [index] } });
    let answer = server.send(Role::Write, "POST", "/mcp", &rpc("tools/call", &call)).await.1;
    assert!(answer.contains("write_too_large"), "{answer}");
    assert!(state() == before);
    server.stop().await;
}

/// Adds so many small records that a change of all of them looks at the time and at its client.
async fn start_with_items() -> Server {
    let server = Server::start().await;
    let add = |writer: &mut lobster_core::Writer<'_>| {
        writer.set_history(Some(History { days: None }))?;
        (0..1000).try_for_each(|n| {
            let item = json!({ "name": format!("item {n}") });
            writer.insert_json("items", item.as_object().unwrap()).map(drop)
        })
    };
    server.db.change(add).unwrap();
    server
}

/// The number of the last change that is saved.
fn last_change(db: &Database) -> u64 {
    db.read().unwrap().changes(None, 1).unwrap()[0].number
}

fn has_index(db: &Database) -> bool {
    db.read().unwrap().catalog().collection("items").unwrap().fields[0].indexed
}

const INDEX: &str =
    r#"{"changes": [{"op": "create_index", "collection": "items", "field": "name"}]}"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_token_changes_the_schema_one_at_a_time() {
    let server = start_with_items().await;
    let dry = INDEX.replace("]}", r#"], "dry_run": true}"#);
    let long = server.db.write().unwrap();
    let send = |body| server.send(Role::Write, "POST", "/v1/write", body);
    let first = send(&dry);
    let others = async {
        sleep(Duration::from_millis(500)).await;
        // The first one has the turn, and it waits for the writer.
        let call = rpc(
            "tools/call",
            &json!({ "name": "write", "arguments":
            serde_json::from_str::<Json>(INDEX).unwrap() }),
        );
        let second = async {
            let answer = send(INDEX).await;
            // The other one waits as long for the turn. After an error, `/mcp` waits for the writer too.
            sleep(Duration::from_millis(500)).await;
            drop(long);
            answer
        };
        tokio::join!(second, server.send(Role::Write, "POST", "/mcp", &call))
    };
    let (first, (second, agent)) = tokio::join!(first, others);
    assert_eq!(first.0, 200, "{}", first.1);
    assert!(second.0 == 503 && second.1.contains("busy"), "{second:?}");
    assert!(agent.1.contains("another change of the schema"), "{agent:?}");
    assert!(!has_index(&server.db));
    // The turn is free again.
    let (status, answer) = send(INDEX).await;
    assert_eq!(status, 200, "{answer}");
    assert!(has_index(&server.db));
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_change_ends_when_its_client_goes_away() {
    let server = start_with_items().await;
    let long = server.db.write().unwrap();
    let mut stream = server.connect().await;
    let index = request("POST", "/v1/write", &server.login(Role::Write), INDEX);
    stream.write_all(index.as_bytes()).await.unwrap();
    sleep(Duration::from_millis(500)).await;
    drop(stream);
    sleep(Duration::from_millis(500)).await;
    let changes = last_change(&server.db);
    drop(long);
    // Nothing of the index is saved, and the next writes do not wait for it. The second one has the
    // same token, whose turn is free again.
    let start = Instant::now();
    assert_eq!(server.insert(Role::Admin, "other").await.0, 200);
    assert!(!has_index(&server.db));
    assert_eq!(last_change(&server.db), changes + 1);
    let (status, answer) = server.send(Role::Write, "POST", "/v1/write", INDEX).await;
    assert_eq!(status, 200, "{answer}");
    assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_change_ends_when_the_server_stops() {
    let server = start_with_items().await;
    let long = server.db.write().unwrap();
    let changes = last_change(&server.db);
    let stop = async {
        sleep(Duration::from_millis(500)).await;
        server.signal_stop();
        sleep(Duration::from_millis(500)).await;
        drop(long);
    };
    let ((status, answer), ()) =
        tokio::join!(server.send(Role::Write, "POST", "/v1/write", INDEX), stop);
    assert!(status == 503 && answer.contains("busy"), "{status} {answer}");
    assert!(!has_index(&server.db));
    assert_eq!(last_change(&server.db), changes);
    // The server takes no more requests, but the program can write at once.
    let start = Instant::now();
    let item = json!({ "name": "other" });
    server.db.change_alone(|w| w.insert_json("items", item.as_object().unwrap())).unwrap();
    assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
    server.db.check().unwrap();
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn ordinary_writes_are_far_from_the_limit() {
    let server = start().await;
    for (count, id) in [(1, "1"), (5, "1"), (2000, "2")] {
        let (status, answer) = write(&server, updates(count, id, true)).await;
        assert_eq!(status, 200, "{count} {id}: {answer}");
    }
    assert_eq!(numbers(&server), "5 2000");
    server.stop().await;
}

/// The other changes do not run, so an error that only they would find is not in the answer.
#[tokio::test(flavor = "multi_thread")]
async fn the_first_old_value_stops_a_write() {
    let server = start().await;
    let mut changes = updates(3, "2", true);
    changes[1]["expected"] = json!({ "kind": "b" });
    changes[2] = json!({ "op": "delete", "collection": "notes", "id": "99" });
    let (status, answer) = write(&server, changes.clone()).await;
    assert_eq!(status, 409, "{answer}");
    assert_eq!(answer["error"]["code"], "record_changed");
    assert_eq!(answer["error"]["position"], 2);
    let lines: String = changes.iter().map(|line| format!("{line}\n")).collect();
    let (status, answer) =
        server.send(Role::Write, "POST", "/v1/load", &format!("{{}}\n{lines}")).await;
    assert!(status == 409 && answer.contains("\"position\":3"), "{status} {answer}");
    assert_eq!(numbers(&server), "0 0");
    server.stop().await;
}
