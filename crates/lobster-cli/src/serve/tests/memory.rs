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
