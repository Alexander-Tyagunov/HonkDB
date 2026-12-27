//! Loads that end in the middle, and loads that keep the memory.

use super::*;

/// The head of a load with a body of `bytes`.
fn head(server: &Server, role: Role, bytes: usize) -> String {
    let head = format!("{}Content-Length: {bytes}\r\n", server.login(role));
    let request = request("POST", "/v1/load", &head, "");
    // The helper adds the length of its empty body.
    request.replacen("Content-Length: 0\r\n", "", 1)
}

fn lines(count: usize) -> String {
    let line = insert("load")["changes"][0].to_string();
    format!("{{}}\n{}", format!("{line}\n").repeat(count))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_load_that_does_not_arrive_saves_nothing() {
    let server = Server::start().await;
    let body = lines(2000);
    // The client goes away before the last line, and in the middle of it.
    for cut in [1, 50] {
        let mut stream = server.connect().await;
        let head = head(&server, Role::Write, body.len());
        stream.write_all(head.as_bytes()).await.unwrap();
        stream.write_all(&body.as_bytes()[..body.len() - cut]).await.unwrap();
        stream.shutdown().await.unwrap();
        drop(stream);
    }
    // This client stays, but its last bytes do not come.
    let late = format!("{}{}", head(&server, Role::Write, body.len()), &body[..body.len() - 1]);
    let start = Instant::now();
    let (status, answer) = exchange(server.connect().await, late).await;
    assert!(status == 408 && answer.contains("request_timeout"), "{status} {answer}");
    assert!(start.elapsed() < Duration::from_secs(5));
    // An announced length gives no more time and no more place.
    let long = head(&server, Role::Write, 1 << 20) + "{}\n";
    assert_eq!(exchange(server.connect().await, long).await.0, 408);
    assert_eq!(server.count(), "0");
    let (status, answer) = server.send(Role::Write, "POST", "/v1/load", &body).await;
    assert!(status == 200 && answer.contains("\"inserted\":2000"), "{answer}");
    assert_eq!(server.count(), "2000");
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_load_does_not_stop_others() {
    let server = Server::start().await;
    let body = lines(3);
    // It has only the memory for its bytes, and the server does not write yet.
    let mut slow = server.connect().await;
    let head = head(&server, Role::Write, 1 << 20);
    slow.write_all(format!("{head}{body}").as_bytes()).await.unwrap();
    sleep(Duration::from_millis(100)).await;
    let start = Instant::now();
    assert_eq!(server.send(Role::Admin, "POST", "/v1/load", &body).await.0, 200);
    assert_eq!(server.insert(Role::Write, "a").await.0, 200);
    assert!(start.elapsed() < Duration::from_millis(700));
    // The token of the slow one has one load at a time, so this one waits for its end.
    assert_eq!(server.send(Role::Write, "POST", "/v1/load", &body).await.0, 200);
    assert!(start.elapsed() > Duration::from_millis(500));
    assert_eq!(server.count(), "7");
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_load_that_is_too_large_is_refused_at_once() {
    let server = Server::start().await;
    let info = server.send(Role::Read, "GET", "/v1/info", "").await.1;
    let info: Json = serde_json::from_str(&info).unwrap();
    let most = info["limits"]["load_bytes"].as_u64().unwrap() as usize;
    let announced = head(&server, Role::Write, most + 1);
    let (status, answer) = exchange(server.connect().await, announced).await;
    assert!(status == 413 && answer.contains("request_too_large"), "{answer}");
    // Without a length, the server counts.
    let chunk = format!("{:x}\r\n{}\r\n", 1 << 20, " ".repeat((1 << 20) - 1) + "\n");
    let head = head(&server, Role::Write, 0);
    let head = head.replace("Content-Length: 0", "Transfer-Encoding: chunked");
    let endless = format!("{head}3\r\n{{}}\n\r\n{}", chunk.repeat(most / (1 << 20) + 1));
    let status = exchange(server.connect().await, endless).await.0;
    // The lines have only spaces, so the first one is wrong already.
    assert_eq!(status, 400);
    let change = insert("a")["changes"][0].to_string();
    let line = format!("{change}{}\n", " ".repeat((1 << 20) - 1 - change.len()));
    let chunk = format!("{:x}\r\n{line}\r\n", line.len());
    let endless = format!("{head}3\r\n{{}}\n\r\n{}", chunk.repeat(most / (1 << 20) + 1));
    assert_eq!(exchange(server.connect().await, endless).await.0, 413);
    assert_eq!(server.count(), "0");
    server.stop().await;
}
