//! The limit for the work of one write.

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
