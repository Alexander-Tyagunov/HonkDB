//! WEB-17, WEB-19: a person never gets the answer to another request.

use zeroize::Zeroizing;

use super::*;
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

/// WEB-09: the database server saved the records, and the web server has no memory for the answer. The
/// person must not hear that nothing was saved.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_without_its_answer_can_be_saved() {
    const RECORDS: usize = 3000;
    const LOST: &str = "The answer did not arrive, so the change can be saved.";
    let web = Web::start().await;
    let anna = web.sign_in("anna").await;
    let insert = json!({ "op": "insert", "collection": "items", "record": { "name": "a" } });
    let count = async || {
        let rows = web.rows(&anna, "items | agg count()").await;
        rows[0][0].to_string().trim_matches('"').to_owned()
    };
    let error = |answer: &Answer| {
        let message = answer.json()["error"]["message"].as_str().unwrap().to_owned();
        (answer.status, message)
    };
    // All the memory for answers. The ids of the new records need a part of it.
    let held = web.app.memory.answer(MEMORY / 4).await.unwrap();
    let changes = vec![insert.clone(); RECORDS];
    let answer = web.call(&anna, "/api/write", &json!({ "changes": changes })).await;
    drop(held);
    assert_eq!(error(&answer), (502, LOST.to_owned()));
    assert_eq!(count().await, RECORDS.to_string());

    // The same without a good answer. After a dry run, nothing can be saved.
    // A new session does not look at its token soon, so only the writes get the false answer.
    let person = web.sign_in("anna").await;
    tokio::time::sleep(OLD).await;
    web.answer_with("200 OK", "Lobster-Api-Version: 1\r\n", "{}");
    for (is_dry, is_lost) in [(json!(false), true), (Json::Null, true), (json!(true), false)] {
        let mut body = json!({ "changes": [insert] });
        if !is_dry.is_null() {
            body["dry_run"] = is_dry;
        }
        let (status, message) = error(&web.call(&person, "/api/write", &body).await);
        assert_eq!((status, message == LOST), (502, is_lost), "{body}: {message}");
    }
    *web.false_answer.text.lock().unwrap() = None;
    assert_eq!(count().await, RECORDS.to_string());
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

/// The rules are only in the text of the structure, as before. A frame refuses a new member of the schema.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_does_not_get_the_list_of_the_rules() {
    let web = Web::start().await;
    let set = |writer: &mut Writer<'_>| {
        writer.set_trigger("items", "a", Some("on insert do delete items where id = 9"))?;
        writer.set_schedule("b", Some("every day at 09:00 do delete items where id = 9"))?;
        writer.set_role("c", Some("read items"))
    };
    web.database.change(set).unwrap();
    let anna = web.sign_in("anna").await;
    let rules = web.call(&anna, "/api/rules", &json!({})).await;
    assert_eq!(rules.status, 404, "{}", rules.body);
    let schema = web.call(&anna, "/api/schema", &json!({})).await;
    assert_eq!(schema.status, 200, "{}", schema.body);
    for name in ["triggers", "schedules", "roles", "on insert", "every day", "read items"] {
        assert!(!schema.body.contains(name), "{name}: {}", schema.body);
    }
}

/// The Web view and the web app cannot run a line of LobsterQuery that changes data.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_cannot_run_an_action() {
    let web = Web::start().await;
    let anna = web.sign_in("anna").await;
    let insert = json!({ "op": "insert", "collection": "items", "record": { "name": "a" } });
    let run = json!({ "op": "run", "action": "insert items { name: \"b\" }" });
    for changes in [json!([run]), json!([insert, run])] {
        let answer = web.call(&anna, "/api/write", &json!({ "changes": changes })).await;
        assert_eq!(answer.status, 403, "{}", answer.body);
    }
    assert_eq!(web.rows(&anna, "items | agg count()").await, json!([["0"]]));
}
