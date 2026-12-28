//! A user who is removed while a request of this user still runs.

use std::sync::{Mutex, mpsc};

use super::export::{export, start as start_large};
use super::*;

fn remove(server: &Server, name: &str) {
    users::remove(&server.dir.join("shop.honk"), name).unwrap();
}

/// The user is gone before the write gets its turn, so nothing of it is saved.
#[tokio::test(flavor = "multi_thread")]
async fn a_write_that_waits_saves_nothing_after_the_removal() {
    let server = Server::start().await;
    add_paper(&server.db);
    let file = "/v1/file?collection=papers&id=1&field=scan";
    let old = server.send(Role::Admin, "GET", file, "").await;
    let change = &insert("late")["changes"][0];
    let body = json!({ "changes": [change] });
    let call = rpc("tools/call", &json!({ "name": "write", "arguments": body }));
    let (body, load) = (body.to_string(), format!("{{}}\n{change}\n"));
    let other = server.db.write().unwrap();
    let send = |method, path, body| server.send(Role::Write, method, path, body);
    let after = async {
        sleep(Duration::from_millis(300)).await;
        remove(&server, "Write");
        drop(other);
    };
    let (put, write, load, call, ()) = tokio::join!(
        send("PUT", file, "late"),
        send("POST", "/v1/write", &body),
        send("POST", "/v1/load", &load),
        send("POST", "/mcp", &call),
        after
    );
    for (status, answer) in [put, write, load] {
        assert_eq!(status, 403, "{answer}");
        assert!(answer.contains("the rights of this user changed before"), "{answer}");
    }
    assert!(call.1.contains("\"isError\":true"), "{}", call.1);
    assert_eq!(server.count(), "0");
    assert_eq!(server.send(Role::Admin, "GET", file, "").await, old);
    server.stop().await;
}

/// The threads for queries are busy until the user is gone, so each answer is made after that.
#[tokio::test(flavor = "multi_thread")]
async fn a_query_that_waits_gives_no_data_after_the_removal() {
    let dir = new_dir();
    let db = Database::create(dir.join("shop.honk")).unwrap();
    let limits = Limits::new(256 << 20);
    let pool = limits.pool.clone();
    let server = Server::start_within(dir, db, None, limits).await;
    let add = |writer: &mut honk_core::Writer<'_>| {
        writer.insert("items", None, &[Value::Str("secret".into())]).map(drop)
    };
    server.db.change(add).unwrap();
    let query = json!({ "query": "items | take 1" });
    let call = rpc("tools/call", &json!({ "name": "query", "arguments": query }));
    let query = query.to_string();
    let send = async |path: &str, body: &str| server.send(Role::Read, "POST", path, body).await;
    for (path, body) in [("/v1/query", &query), ("/mcp", &call)] {
        let (status, answer) = send(path, body).await;
        assert!(status == 200 && answer.contains("secret"), "{answer}");
    }
    let (busy, end) = mpsc::channel::<()>();
    let end = Arc::new(Mutex::new(end));
    for _ in 0..200 {
        let (pool, end) = (pool.clone(), Arc::clone(&end));
        tokio::spawn(async move { pool.run(move || end.lock().unwrap().recv()).await });
    }
    let after = async {
        sleep(Duration::from_millis(300)).await;
        remove(&server, "Read");
        drop(busy);
    };
    let late = async |path: &str, body: &str| {
        sleep(Duration::from_millis(100)).await;
        send(path, body).await
    };
    let (query, call, ()) = tokio::join!(late("/v1/query", &query), late("/mcp", &call), after);
    for (status, answer) in [query, call] {
        assert!(!answer.contains("secret"), "{answer}");
        assert!(status == 503 && answer.contains("the rights of this user changed"), "{answer}");
    }
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_export_stops_after_the_removal() {
    let server = start_large().await;
    let mut client = server.connect().await;
    client.write_all(export(&server, Role::Read).as_bytes()).await.unwrap();
    let mut first = vec![0; 4096];
    client.read_exact(&mut first).await.unwrap();
    remove(&server, "Read");
    let mut rest = Vec::new();
    let _ = client.read_to_end(&mut rest).await;
    let rest = String::from_utf8_lossy(&rest);
    assert!(rest.contains("the rights of this user changed during the export"));
    assert!(!rest.contains("\"end\":true"));
    server.stop().await;
}
