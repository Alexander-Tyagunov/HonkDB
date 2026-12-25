//! The memory for the bodies of requests, on a small server and on a larger one.

use super::*;
use crate::names::MAX_VALUES;

const MIB: usize = 1 << 20;

/// Starts a server with this memory. Also returns its largest request in bytes, from `/v1/info`.
async fn start(mib: u64) -> (Arc<Server>, usize) {
    let dir = new_dir();
    let db = Database::create(dir.join("shop.lobster")).unwrap();
    let server = Server::start_within(dir, db, None, Limits::new(mib << 20)).await;
    let info = server.send(Role::Read, "GET", "/v1/info", "").await.1;
    let info: Json = serde_json::from_str(&info).unwrap();
    let most = info["limits"]["request_bytes"].as_u64().unwrap();
    (Arc::new(server), usize::try_from(most).unwrap())
}

async fn stop(server: Arc<Server>) {
    Arc::into_inner(server).unwrap().stop().await;
}

/// Adds spaces to a body until it has this size.
fn fill(body: &str, bytes: usize) -> String {
    format!("{body}{}", " ".repeat(bytes - body.len()))
}

#[tokio::test(flavor = "multi_thread")]
async fn waiting_writes_leave_memory_for_the_requests_of_another_token() {
    for (mib, expected) in [(256, MIB), (1024, 4 * MIB)] {
        let (server, most) = start(mib).await;
        assert_eq!(most, expected, "{mib} MiB");
        // The first change fails, so the others only need memory.
        let mut changes = vec![json!({ "op": "delete", "collection": "items", "id": 99 })];
        changes.extend(vec![insert("a")["changes"][0].clone(); 15_000]);
        let large = fill(&json!({ "changes": changes }).to_string(), most);
        let long = server.db.write().unwrap();
        let writes: Vec<_> = (0..4)
            .map(|_| {
                let (server, large) = (Arc::clone(&server), large.clone());
                tokio::spawn(
                    async move { server.send(Role::Write, "POST", "/v1/write", &large).await },
                )
            })
            .collect();
        sleep(Duration::from_millis(500)).await;

        let query = json!({ "query": "items | agg count()" });
        let call = rpc("tools/call", &json!({ "name": "query", "arguments": query }));
        let small = query.to_string();
        let full = fill(&small, most);
        for (path, body) in [("/v1/query", &small), ("/mcp", &call), ("/v1/query", &full)] {
            let start = Instant::now();
            let (status, answer) = server.send(Role::Read, "POST", path, body).await;
            assert_eq!(status, 200, "{mib} MiB, {path}: {answer}");
            assert!(!answer.contains("\"isError\":true"), "{mib} MiB, {path}: {answer}");
            // Without free memory, it would wait for 10 seconds.
            let time = start.elapsed();
            assert!(time < Duration::from_secs(3), "{mib} MiB, {path}: {time:?}");
        }
        assert!(writes.iter().all(|write| !write.is_finished()), "a write did not wait");
        drop(long);
        for write in writes {
            let (status, answer) = write.await.unwrap();
            assert_eq!(status, 404, "{mib} MiB: {answer}");
        }
        stop(server).await;
    }
}

/// The writes of a client that left need almost all of the memory that its token can have.
#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_left_gives_its_memory_back() {
    let (server, most) = start(256).await;
    let add = |writer: &mut lobster_core::Writer<'_>| {
        (0..1000).try_for_each(|n| {
            let item = json!({ "name": format!("item {n}") });
            writer.insert_json("items", item.as_object().unwrap()).map(drop)
        })
    };
    server.db.change(add).unwrap();
    let mut changes = vec![json!({ "op": "create_index", "collection": "items", "field": "name" })];
    changes.extend(vec![insert("a")["changes"][0].clone(); 14_000]);
    let large = fill(&json!({ "changes": changes }).to_string(), most);
    let text = request("POST", "/v1/write", &server.login(Role::Write), &large);
    for round in 0..4 {
        let long = server.db.write().unwrap();
        let mut stream = server.connect().await;
        stream.write_all(text.as_bytes()).await.unwrap();
        sleep(Duration::from_millis(500)).await;
        drop(stream);
        sleep(Duration::from_millis(300)).await;
        drop(long);
        // The next write of the same token is as large. Without the memory, it would get a 503.
        let mut next = vec![json!({ "op": "delete", "collection": "items", "id": 99_999 })];
        next.extend_from_slice(&changes[1..]);
        let next = fill(&json!({ "changes": next }).to_string(), most);
        let start = Instant::now();
        let (status, answer) = server.send(Role::Write, "POST", "/v1/write", &next).await;
        assert_eq!(status, 404, "round {round}: {answer}");
        assert!(start.elapsed() < Duration::from_secs(8), "round {round}: {:?}", start.elapsed());
        assert_eq!(server.count(), "1000", "round {round}");
    }
    let (status, answer) = server.send(Role::Write, "POST", "/v1/write", &large).await;
    assert_eq!(status, 200, "{}", &answer[..answer.len().min(300)]);
    assert_eq!(server.count(), "15000");
    stop(server).await;
}

/// The smallest server has 16 MiB for a change of the schema. All that it says it takes must fit.
#[tokio::test(flavor = "multi_thread")]
async fn the_largest_requests_fit_into_the_smallest_server() {
    let (server, most) = start(256).await;
    let info = server.send(Role::Read, "GET", "/v1/info", "").await.1;
    let info: Json = serde_json::from_str(&info).unwrap();
    let load_bytes = info["limits"]["load_bytes"].as_u64().unwrap() as usize;
    let history = json!({ "changes": [{ "op": "keep_history", "days": 30 }] }).to_string();
    assert_eq!(server.send(Role::Admin, "POST", "/v1/write", &history).await.0, 200);
    let kinds = json!([
        { "name": "name", "type": "string", "indexed": true },
        { "name": "n", "type": "int", "indexed": true },
        { "name": "total", "type": "decimal" }
    ]);
    let create = |name: &str| {
        json!({ "op": "create_collection", "collection": name, "fields": kinds,
            "checks": [{ "condition": "n >= 0" }],
            "computed": [{ "name": "twice", "expression": "n * 2" }] })
    };
    let one = |to: &str, n: usize| {
        let name = format!("{:06}", n * 7919 % 1_000_003);
        json!({ "op": "insert", "collection": to, "record":
            { "name": name, "n": n.to_string(), "total": "1.5" } })
    };
    let few = |first: Option<Json>, to: &str| {
        let mut changes: Vec<Json> = first.into_iter().collect();
        let mut bytes = json!({ "changes": changes }).to_string().len();
        for n in 0.. {
            let change = one(to, n);
            bytes += change.to_string().len() + 1;
            // Each change has at most 8 values.
            if bytes > most || n * 8 > 119_000 {
                break;
            }
            changes.push(change);
        }
        fill(&json!({ "changes": changes }).to_string(), most)
    };
    let send = async |path: &str, body: &str, what: &str| {
        let start = Instant::now();
        let (status, answer) = server.send(Role::Write, "POST", path, body).await;
        assert_eq!(status, 200, "{what}: {}", &answer[..answer.len().min(300)]);
        println!("{what}: {} bytes in {:?}", body.len(), start.elapsed());
    };
    send("/v1/write", &few(Some(create("a")), "a"), "a new collection with records").await;
    send("/v1/write", &few(None, "a"), "records").await;
    let index = json!({ "op": "create_index", "collection": "a", "field": "total" });
    send("/v1/write", &few(Some(index), "a"), "an index with records").await;
    let number = server.db.read().unwrap().changes(None, 1).unwrap()[0].number;
    let undo = json!({ "changes": [{ "op": "undo", "change": number }] }).to_string();
    send("/v1/write", &undo, "an undo of the last one").await;
    let long = |bytes: usize| {
        json!({ "op": "insert", "collection": "a", "record": { "name": "x", "n": "1",
            "total": null } })
        .to_string()
        .replace("\"x\"", &format!("\"{}\"", "x".repeat(bytes)))
    };
    // An index has at most about 980 bytes of a text, so the large text needs a field without one.
    let text = insert("x")["changes"][0].to_string();
    let text = text.replace("\"x\"", &format!("\"{}\"", "x".repeat(most - 200)));
    send("/v1/write", &format!("{{\"changes\":[{text}]}}"), "one large record").await;
    send("/v1/write", &format!("{{\"changes\":[{}]}}", long(900)), "one long key").await;

    for (what, to, is_new) in [("a load", "a", false), ("a load that creates", "b", true)] {
        let mut create = create("b");
        create.as_object_mut().unwrap().remove("op");
        let mut body = if is_new { json!({ "create": create }) } else { json!({}) }.to_string();
        body.push('\n');
        for n in 0.. {
            let line = one(to, n).to_string();
            if body.len() + line.len() + 1 > load_bytes {
                break;
            }
            body.push_str(&line);
            body.push('\n');
        }
        send("/v1/load", &body, what).await;
    }

    // The shortest changes, so a request has the most of them. Each record goes into 5 or 20 indexes.
    for (name, indexes) in [("c", 5), ("d", 20)] {
        let one = json!({ "op": "insert", "collection": name, "record": {} }).to_string();
        let count = (most - 100) / (one.len() + 1);
        let fields: Vec<_> = (0..indexes)
            .map(|i| json!({ "name": format!("f{i}"), "type": "int", "indexed": true, "default": i }))
            .collect();
        let new = json!({ "op": "create_collection", "collection": name, "fields": fields });
        let changes = json!({ "changes": [new] }).to_string();
        let start = changes.strip_suffix("]}").unwrap();
        let room = (most - changes.len()) / (one.len() + 1);
        let lines = |count: usize| vec![one.as_str(); count].join(",");
        let mixed = format!("{start},{}]}}", lines(room));
        send("/v1/write", &mixed, &format!("a collection, {room} records, {indexes} indexes"))
            .await;
        let records = format!(r#"{{"changes":[{}]}}"#, lines(count));
        send("/v1/write", &records, &format!("{count} records, {indexes} indexes")).await;
        let mut load = "{}\n".to_owned();
        load.push_str(&format!("{one}\n").repeat((load_bytes - 3) / (one.len() + 1)));
        send("/v1/load", &load, &format!("a load, {indexes} indexes")).await;
    }
    server.db.check().unwrap();
    stop(server).await;
}

/// The answer comes at once, and it has the number of this server.
#[tokio::test(flavor = "multi_thread")]
async fn a_request_that_is_too_large_gets_the_real_limit() {
    for (mib, values) in [(256, 120_000), (512, MAX_VALUES)] {
        let (server, most) = start(mib).await;
        let query = json!({ "query": "items" }).to_string();
        let (status, answer) =
            server.send(Role::Read, "POST", "/v1/query", &fill(&query, most + 1)).await;
        let size = format!("a request can have {} MiB", most / MIB);
        assert!(status == 413 && answer.contains(&size), "{mib} MiB: {answer}");
        assert_eq!(answer.contains(&format!("at most {most} bytes")), mib < 512, "{answer}");

        // The two lists, their object, the text and the request are values too.
        let lists = |count: usize| {
            let half = |n: usize| format!("[{}1]", "1,".repeat(n - 1));
            let (a, b) = (half(count / 2), half(count - count / 2));
            format!(
                r#"{{"query":"items | where 1 in $a or 1 in $b","params":{{"a":{a},"b":{b}}}}}"#
            )
        };
        let start = Instant::now();
        let (status, answer) =
            server.send(Role::Read, "POST", "/v1/query", &lists(values - 4)).await;
        let limit = format!("can have {values}");
        assert!(status == 413 && answer.contains(&limit), "{mib} MiB: {answer}");
        let line = format!("{{}}\n{}\n", lists(values - 4));
        let (status, answer) = server.send(Role::Write, "POST", "/v1/load", &line).await;
        assert!(status == 413 && answer.contains(&limit), "{mib} MiB: {answer}");
        assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
        // One value less is not too much.
        let (status, answer) =
            server.send(Role::Read, "POST", "/v1/query", &lists(values - 5)).await;
        assert_ne!(status, 413, "{mib} MiB: {answer}");
        assert_ne!(status, 503, "{mib} MiB: {answer}");

        let line = insert("a")["changes"][0].to_string();
        let load = format!("{{}}\n{}\n", fill(&line, most + 1));
        let (status, answer) = server.send(Role::Write, "POST", "/v1/load", &load).await;
        let size = format!("a line can have {} MiB", most / MIB);
        assert!(status == 413 && answer.contains(&size), "{mib} MiB: {answer}");
        assert_eq!(server.count(), "0");
        stop(server).await;
    }
}
