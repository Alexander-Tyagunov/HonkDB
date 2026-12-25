//! Each request in `docs/server.md` and `docs/fields.md` works.

use serde_json::{Value as Json, json};

use super::{Server, exchange, request};
use crate::token::Role;

const DOCUMENT: &str = concat!(
    include_str!("../../../../../docs/server.md"),
    include_str!("../../../../../docs/fields.md"),
);

/// The only JSON in the document that leaves out a part, so nobody can read it.
const SHORT: &str = r#"{"changes": [...]}"#;

/// The JSON objects in the text, but not the ones inside of another one. An object with a mistake
/// stops the test.
fn objects(mut text: &str) -> Vec<Json> {
    let mut found = Vec::new();
    while let Some(start) = text.find('{') {
        text = &text[start..];
        let mut values = serde_json::Deserializer::from_str(text).into_iter::<Json>();
        match values.next() {
            Some(Ok(value)) => {
                text = &text[values.byte_offset()..];
                found.push(value);
            }
            Some(Err(error))
                if text[1..].trim_start().starts_with('"') && !text.starts_with(SHORT) =>
            {
                panic!("{error}\n{}", text.lines().next().unwrap_or_default());
            }
            // Not JSON, such as the {year} of a number.
            _ => text = &text[1..],
        }
    }
    found
}

async fn write(server: &Server, body: &Json) -> Json {
    let (status, answer) = server.send(Role::Admin, "POST", "/v1/write", &body.to_string()).await;
    assert_eq!(status, 200, "{body}\n{answer}");
    serde_json::from_str(&answer).unwrap()
}

/// A server with the collections of the document. Returns the number of the last change too.
async fn shop(has_users: bool) -> (Server, Json) {
    let server = Server::start().await;
    let mut collections = vec![
        ("products", "name string, price decimal", json!({ "name": "Desk", "price": "19.9" })),
        ("orders", "total decimal, status string, owner string", json!({ "total": "120" })),
        (
            "bills",
            "number string, status choice [draft, sent, paid], total decimal, issued date, \
             due date, scan file",
            json!({ "status": "draft", "total": "5", "scan": { "name": "a.txt", "text": "a" } }),
        ),
        ("budgets", "customer int, month date", json!({})),
    ];
    if has_users {
        collections.push(("users", "email string", json!({ "email": "ada@example.com" })));
        collections.push(("customers", "name string", json!({ "name": "Ada" })));
    }
    let mut changes = vec![json!({ "op": "keep_history", "days": 90 })];
    for (name, fields, record) in collections {
        // A comma in the list of a choice does not end a field.
        let fields = fields.replace(", sent, ", "|sent|");
        let fields: Vec<Json> = fields
            .split(", ")
            .map(|field| field.trim().split_once(' ').unwrap())
            .map(|(name, kind)| json!({ "name": name, "type": kind.replace('|', ", ") }))
            .collect();
        changes.push(json!({ "op": "create_collection", "collection": name, "fields": fields }));
        let insert = json!({ "op": "insert", "collection": name, "record": record });
        changes.extend(vec![insert; 9]);
    }
    write(&server, &json!({ "changes": changes })).await;
    let pay =
        json!({ "op": "update", "collection": "orders", "id": 7, "record": { "total": "9" } });
    let change = write(&server, &json!({ "changes": [pay] })).await["change"].clone();
    assert!(change.is_u64(), "{change}");
    (server, change)
}

/// Gives values to the parts that the document leaves out.
fn complete(object: &Json, change: &Json) -> Json {
    let text = object
        .to_string()
        .replace("on update when …", "on update when new.total > 5 do delete bills where total = 1")
        .replace("every day at 09:00 do …", "every day at 09:00 do delete bills where total = 1")
        .replace(r#""query":"...""#, r#""query":"orders""#)
        .replace("1841", &change.to_string());
    serde_json::from_str(&text).unwrap()
}

#[tokio::test]
async fn the_requests_in_the_document_work() {
    let (mut writes, mut others) = (0, 0);
    for object in objects(DOCUMENT) {
        let has = |name: &str| object.get(name).is_some();
        let is_write = has("changes") || has("op");
        let is_history = has("limit") || has("change") || (has("collection") && has("id"));
        if !is_write && !is_history && !has("query") {
            continue; // It is a part of an answer, or the value of a field.
        }
        let (server, change) = shop(!object.to_string().contains("create_collection")).await;
        let body = complete(&object, &change);
        if is_write {
            let body = if has("op") { json!({ "changes": [body] }) } else { body };
            write(&server, &body).await;
            writes += 1;
        } else {
            let path = if has("query") { "/v1/query" } else { "/v1/history" };
            let (status, answer) = server.send(Role::Admin, "POST", path, &body.to_string()).await;
            assert_eq!(status, 200, "{path} {body}\n{answer}");
            others += 1;
        }
        server.stop().await;
    }
    assert!(writes >= 15 && others >= 5, "only {writes} writes and {others} others");
}

#[tokio::test]
async fn the_requests_for_files_in_the_document_work() {
    let (server, _) = shop(true).await;
    let mut count = 0;
    for line in DOCUMENT.lines().filter(|line| line.starts_with("curl -") && line.contains('?')) {
        let path = line.split("http://127.0.0.1:7600").nth(1).unwrap().split('"').next().unwrap();
        let (method, body) = if line.contains(" -T ") { ("PUT", "new") } else { ("GET", "") };
        let name = line.split("-H \"Lobster-").nth(1).and_then(|rest| rest.split('"').next());
        let name = name.map_or(String::new(), |name| format!("Lobster-{name}\r\n"));
        let head = format!("{}{name}", server.login(Role::Admin));
        let answer = exchange(server.connect().await, request(method, path, &head, body));
        let (status, answer) = answer.await;
        assert_eq!(status, 200, "{line}\n{answer}");
        assert!(method == "PUT" || answer.ends_with("new"), "{answer}");
        count += 1;
    }
    assert_eq!(count, 2);
    server.stop().await;
}
