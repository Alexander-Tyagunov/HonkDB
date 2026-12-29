//! Exports with clients that are slow or go away.

use super::*;

/// Enough rows to fill the memory of the system for a connection.
pub(super) async fn start() -> Server {
    let server = Server::start().await;
    let line = insert(&"x".repeat(1000))["changes"][0].to_string();
    let body = format!("{{}}\n{}", format!("{line}\n").repeat(1750));
    for _ in 0..16 {
        assert_eq!(server.send(Role::Write, "POST", "/v1/load", &body).await.0, 200);
    }
    server
}

pub(super) fn export(server: &Server, role: Role) -> String {
    request("POST", "/v1/export", &server.login(role), r#"{"query": "items"}"#)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_takes_nothing_loses_its_export() {
    let server = start().await;
    let mut slow = server.connect().await;
    slow.write_all(export(&server, Role::Read).as_bytes()).await.unwrap();
    let mut first = [0; 12];
    slow.read_exact(&mut first).await.unwrap();
    assert_eq!(&first, b"HTTP/1.1 200");
    // Writes and other queries continue, also those of the same token.
    let start = Instant::now();
    assert_eq!(server.insert(Role::Write, "a").await.0, 200);
    let query = r#"{"query": "items | take 1"}"#;
    assert_eq!(server.send(Role::Read, "POST", "/v1/query", query).await.0, 200);
    assert!(start.elapsed() < Duration::from_millis(900));
    // The next export gets the place after the end of the slow one.
    let (status, all) = exchange(server.connect().await, export(&server, Role::Read)).await;
    assert!(status == 200 && all.contains(r#"{"end":true,"rows":28001}"#));
    let mut rest = Vec::new();
    let _ = slow.read_to_end(&mut rest).await;
    assert!(!String::from_utf8_lossy(&rest).contains(r#"{"end":true"#));
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_export_ends_when_its_client_goes_away() {
    let server = start().await;
    for _ in 0..5 {
        let mut client = server.connect().await;
        client.write_all(export(&server, Role::Read).as_bytes()).await.unwrap();
        client.read_exact(&mut [0; 12]).await.unwrap();
    }
    let start = Instant::now();
    let (status, all) = exchange(server.connect().await, export(&server, Role::Admin)).await;
    assert!(status == 200 && all.contains(r#"{"end":true,"rows":28000}"#));
    // It did not wait for the time limit of a slow client.
    assert!(start.elapsed() < Duration::from_secs(4), "{:?}", start.elapsed());
    server.stop().await;
}
