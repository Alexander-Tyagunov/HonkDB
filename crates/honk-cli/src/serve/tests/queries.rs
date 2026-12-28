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

#[tokio::test(flavor = "multi_thread")]
async fn a_pattern_explains_itself_and_tries_values() {
    let server = Server::start().await;
    let ask = async |role, body: Json| {
        let (status, body) = server.send(role, "POST", "/v1/pattern", &body.to_string()).await;
        (status, serde_json::from_str::<Json>(&body).unwrap())
    };
    let changes = json!({ "changes": [
        { "op": "create_collection", "collection": "parts", "fields": [
            { "name": "code", "type": "string" }, { "name": "n", "type": "int" }
        ] },
        { "op": "insert", "collection": "parts", "record": { "code": "DE-1" } },
        { "op": "insert", "collection": "parts", "record": { "code": "DE_2" } },
        { "op": "insert", "collection": "parts", "record": {} },
    ] });
    let saved = server.send(Role::Write, "POST", "/v1/write", &changes.to_string()).await;
    assert_eq!(saved.0, 200);
    let column = json!({ "collection": "parts", "field": "code" });
    let body = json!({ "pattern": r"[A-Z]+-\d", "values": ["A-1", "é", "A"], "column": column });
    let (status, answer) = ask(Role::Read, body).await;
    assert_eq!(status, 200, "{answer}");
    assert!(answer["parts"].as_array().unwrap().len() >= 3, "{answer}");
    let values = json!([{ "fits": true }, { "fits": false, "stops_at": 0 }, { "fits": false }]);
    assert_eq!(answer["values"], values);
    assert_eq!(
        answer["column"],
        json!({
            "fits": 1, "breaks": 1, "empty": 1,
            "examples": [{ "id": "2", "value": "DE_2", "cut": false, "fits": false, "stops_at": 2 }],
            "condition": r#"code = null or code matches "[A-Z]+-\d""#,
        })
    );
    // The condition works as a check, and the wrong record stops it.
    let condition = answer["column"]["condition"].clone();
    let check = json!({ "changes": [
        { "op": "delete", "collection": "parts", "id": 2 },
        { "op": "set_checks", "collection": "parts", "checks": [{ "condition": condition }] },
    ] });
    let saved = server.send(Role::Admin, "POST", "/v1/write", &check.to_string()).await;
    assert_eq!(saved.0, 200, "{}", saved.1);

    let (status, answer) = ask(Role::Read, json!({ "pattern": "ab(c" })).await;
    assert_eq!((status, &answer["error"]["start"]), (400, &json!(2)), "{answer}");
    for body in [
        json!({ "pattern": "a", "values": vec!["a"; 21] }),
        json!({ "pattern": "a", "values": ["a".repeat(70_000)] }),
        json!({ "pattern": "a", "column": { "collection": "parts", "field": "n" } }),
        json!({ "pattern": "a", "column": { "collection": "none", "field": "n" } }),
        json!({ "pattern": "a", "other": 1 }),
    ] {
        assert_eq!(ask(Role::Read, body.clone()).await.0, 400, "{body}");
    }
    server.stop().await;
}
