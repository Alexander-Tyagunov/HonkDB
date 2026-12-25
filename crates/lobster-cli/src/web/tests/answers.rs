//! WEB-17, WEB-19: a person never gets the answer to another request.

use zeroize::Zeroizing;

use super::*;
use crate::web::api::no_answer;
use crate::web::memory::Full;
use crate::web::secret::ServerToken;
use crate::web::upstream::Call;

/// The time after which the web server uses no old connection.
const OLD: Duration = Duration::from_millis(600);

/// WEB-19
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_for_another_request_shows_nothing() {
    let web = Web::start().await;
    let anna = web.sign_in("anna").await;
    // The sign-in left a connection to the real server.
    tokio::time::sleep(OLD).await;
    let insert = json!({ "op": "insert", "collection": "items", "record": { "name": "a" } });
    let version = "Lobster-Api-Version: 1\r\n";
    let other = format!("Lobster-Request-Check: {}\r\n", "a".repeat(32));
    for head in [
        version.to_owned(),
        other.clone(),
        format!("{version}{other}"),
        format!("{version}{other}{other}"),
        format!("{version}Lobster-Request-Check: \r\n"),
    ] {
        web.answer_with("200 OK", &head, r#"{"rows": [["marker"]]}"#);
        for (path, body) in [
            ("/api/query", json!({ "query": "items" })),
            ("/api/export", json!({ "query": "items", "kind": "csv", "name": "items" })),
            ("/api/write", json!({ "changes": [insert] })),
        ] {
            let before = web.false_answer.count.load(Ordering::Relaxed);
            let answer = web.call(&anna, path, &body).await;
            assert_eq!(answer.status, 502, "{path} {head}: {}", answer.body);
            assert!(!answer.body.contains("marker"), "{path} {head}");
            let sent = web.false_answer.count.load(Ordering::Relaxed) - before;
            assert_eq!(sent, 1, "{path} {head}");
        }
        assert!(web.is_signed_in(&anna).await, "{head}");
    }
}

/// WEB-17, WEB-19: the server sends one answer too many, and the next request on this connection is
/// from another person.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_too_many_does_not_go_to_the_next_person() {
    let dir = new_dir();
    let run = dir.join("run");
    let listener = listen(&run);
    let connections = Arc::new(AtomicU32::new(0));
    let count = Arc::clone(&connections);
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            count.fetch_add(1, Ordering::Relaxed);
            let mut bytes = vec![0; 4096];
            let Ok(n @ 1..) = stream.read(&mut bytes).await else { continue };
            let request = String::from_utf8_lossy(&bytes[..n]).into_owned();
            // The token of the request is the content.
            let token = request.split("Bearer ").nth(1).unwrap().split("\r\n").next().unwrap();
            let length = token.len();
            let answer = format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\n\r\n{token}");
            let answer = with_check(&answer, &bytes[..n]);
            stream.write_all(answer.as_bytes()).await.unwrap();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(50)).await;
                let _ = stream.write_all(answer.as_bytes()).await;
                let _ = stream.read_to_end(&mut Vec::new()).await;
            });
        }
    });
    let upstream = Upstream::new(Server::socket(run).unwrap());
    let memory = Memory::new(256 << 20);
    for name in ["lob_anna", "lob_bo"] {
        let token = ServerToken::new(Zeroizing::new(name.into())).unwrap();
        let answer = upstream.send(Call::Describe, &token, b"", memory.room(0), &|| true).await;
        assert_eq!(&answer.unwrap().unwrap().body[..], name.as_bytes());
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    assert_eq!(connections.load(Ordering::Relaxed), 2, "the second one needs a new connection");
}

#[test]
fn a_write_without_memory_for_its_answer_can_be_saved() {
    let told = |call, error: &anyhow::Error| {
        let reply = no_answer(call, error);
        let body: Json = serde_json::from_slice(&reply.body).unwrap();
        (reply.status.as_u16(), body["error"]["message"].as_str().unwrap().to_owned())
    };
    let full = anyhow::anyhow!("no place").context(Full);
    for call in [Call::Write, Call::Load, Call::PutFile] {
        let saved = "The answer did not arrive, so the change can be saved.";
        assert_eq!(told(call, &full), (502, saved.to_owned()));
    }
    for call in [Call::Query, Call::History, Call::Info, Call::Export, Call::GetFile] {
        assert_eq!(told(call, &full).0, 503, "a page can ask again");
    }
    let gone = anyhow::anyhow!("connection refused");
    for call in [Call::Write, Call::Query] {
        let (status, message) = told(call, &gone);
        assert!(status == 502 && message.contains("cannot reach the database server"), "{message}");
    }
}
