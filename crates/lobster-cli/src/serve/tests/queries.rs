//! Values in queries, and queries that nobody waits for.

use super::*;

async fn query(server: &Server, body: &Json) -> (u16, String) {
    server.send(Role::Read, "POST", "/v1/query", &body.to_string()).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_value_never_becomes_a_part_of_the_query() {
    let server = Server::start().await;
    let values = [
        "a\" or name != \"",
        "x\" | take 1 | select id",
        "$name",
        "a\\",
        "'; delete items",
        "\u{0}\u{1b}\u{9b}\n\r\u{202e}",
        "",
    ];
    for value in values {
        assert_eq!(server.insert(Role::Write, value).await.0, 200, "{value:?}");
    }
    for value in values {
        let text = "items | where name = $name | select name";
        let body = json!({ "query": text, "params": { "name": value } });
        let (status, answer) = query(&server, &body).await;
        assert_eq!(status, 200, "{answer}");
        let answer: Json = serde_json::from_str(&answer).unwrap();
        assert_eq!(answer["rows"], json!([[value]]));
        // The tool of an agent has the same parameters.
        let call = rpc("tools/call", &json!({ "name": "query", "arguments": body }));
        let (_, answer) = server.send(Role::Read, "POST", "/mcp", &call).await;
        let answer: Json = serde_json::from_str(&answer).unwrap();
        let text = answer["result"]["content"][0]["text"].as_str().unwrap();
        assert_eq!(serde_json::from_str::<Json>(text).unwrap()["rows"], json!([[value]]));
    }
    let list = json!({ "query": "items | where name in $names | agg count()",
        "params": { "names": values } });
    assert!(query(&server, &list).await.1.contains(r#"[["7"]]"#));
    // A parameter is not a name, an operator or a stage.
    for text in ["$name", "items | select $name", "items | $name"] {
        let body = json!({ "query": text, "params": { "name": "name" } });
        let (status, answer) = query(&server, &body).await;
        assert_eq!(status, 400, "{text}: {answer}");
        assert!(answer.contains(r#""code":""#), "{answer}");
    }
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_query_stops_when_its_client_goes_away() {
    let server = Server::start().await;
    server
        .db
        .change(|writer| {
            for _ in 0..50_000 {
                writer.insert("items", None, &[Value::Str("Some text".into())])?;
            }
            Ok(())
        })
        .unwrap();
    // It needs much longer than this test waits.
    let slow = vec!["lower(name) != \"b\""; 200].join(" and ");
    let body = json!({ "query": format!("items | where {slow} | agg count()") }).to_string();
    let head = server.login(Role::Read);
    let mut clients = Vec::new();
    for _ in 0..20 {
        let mut client = server.connect().await;
        let text = request("POST", "/v1/query", &head, &body);
        client.write_all(text.as_bytes()).await.unwrap();
        clients.push(client);
    }
    sleep(Duration::from_millis(500)).await;
    drop(clients);
    let start = Instant::now();
    let (status, answer) = query(&server, &json!({ "query": "items | take 1" })).await;
    assert_eq!(status, 200, "{answer}");
    assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
    server.stop().await;
}
