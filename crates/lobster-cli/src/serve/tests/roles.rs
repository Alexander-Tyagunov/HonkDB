//! A role whose rule does not work with the schema. No version of the program saves one, so the tests
//! write it into the file.

use lobster_store::Store;

use super::*;

const KEY: &str = "Zm9yIGEgcm9sZSB0aGF0IGlzIGJyb2tlbg";
/// The field `name` is in the first rule only, so the tests can break this one alone.
const ROLES: [(&str, &str); 2] =
    [("clerk", "write items where name = \"secret_word\""), ("helper", "write items")];

fn roles() -> Json {
    let roles = ROLES.map(|(name, rule)| json!({ "name": name, "rule": rule }));
    json!({ "changes": [{ "op": "set_roles", "roles": roles }] })
}

/// Changes the text of the saved schema.
fn replace(file: &Path, old: &str, new: &str) {
    let store = Store::open(file).unwrap();
    let bytes = store.read().unwrap().tree("schema").unwrap().get(b"catalog").unwrap().unwrap();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(text.contains(old), "{text}");
    let mut txn = store.write().unwrap();
    txn.put("schema", b"catalog", text.replace(old, new).as_bytes()).unwrap();
    txn.commit().unwrap();
}

fn break_clerk(file: &Path) {
    replace(file, "where name =", "where gone =");
}

/// A server with both roles, and the secrets of a client of each one.
async fn start() -> (Server, [String; 2]) {
    let server = Server::start().await;
    let (status, body) =
        server.send(Role::Admin, "POST", "/v1/write", &roles().to_string()).await;
    assert_eq!(status, 200, "{body}");
    let path = server.dir.join("shop.lobster");
    let secrets = [("anna", "clerk"), ("bert", "helper")]
        .map(|(name, role)| token::add(&path, name, Role::Write, Some(role), Some(1)).unwrap());
    (server, secrets)
}

async fn send(
    server: &Server,
    secret: &str,
    method: &str,
    path: &str,
    body: &str,
) -> (u16, String) {
    let head = format!("Authorization: Bearer {secret}\r\n");
    exchange(server.connect().await, request(method, path, &head, body)).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_role_that_does_not_work_stops_only_its_own_clients() {
    let (server, [anna, bert]) = start().await;
    let body = insert("secret_word").to_string();
    let with_key = async |server: &Server| {
        let head = format!("Authorization: Bearer {anna}\r\nIdempotency-Key: {KEY}\r\n");
        exchange(server.connect().await, request("POST", "/v1/write", &head, &body)).await
    };
    let first = with_key(&server).await;
    assert_eq!(first.0, 200, "{}", first.1);
    assert_eq!(with_key(&server).await.0, 200);

    let server = server.restart_after(break_clerk).await;
    let refused = send(&server, &anna, "GET", "/v1/describe", "").await;
    assert_eq!(refused.0, 403, "{}", refused.1);
    let answer: Json = serde_json::from_str(&refused.1).unwrap();
    assert_eq!(answer["error"]["message"], "the role of this client does not work");
    for word in ["items", "name", "gone", "secret", "clerk", "helper"] {
        assert!(!refused.1.contains(word), "{word}: {}", refused.1);
    }
    let query = r#"{"query": "items"}"#;
    let load = format!("{{}}\n{}\n", insert("a")["changes"][0]);
    let empty = r#"{"changes": []}"#;
    let tool = |name: &str, arguments: Json| {
        rpc("tools/call", &json!({ "name": name, "arguments": arguments }))
    };
    let requests = [
        ("GET", "/v1/info", String::new()),
        ("GET", "/v1/describe", String::new()),
        ("GET", "/v1/schema", String::new()),
        ("POST", "/v1/query", query.into()),
        ("POST", "/v1/query", r#"{"query": "no_such_thing"}"#.into()),
        ("POST", "/v1/export", query.into()),
        ("POST", "/v1/write", body.clone()),
        ("POST", "/v1/write", empty.into()),
        ("POST", "/v1/load", load),
        ("POST", "/v1/history", "{}".into()),
        ("GET", "/v1/file?collection=items&id=1&field=name", String::new()),
        ("PUT", "/v1/file?collection=items&id=1&field=name", "x".into()),
        ("POST", "/mcp", rpc("tools/list", &json!({}))),
        ("POST", "/mcp", tool("describe", json!({}))),
        ("POST", "/mcp", tool("query", json!({ "query": "items" }))),
        ("POST", "/mcp", tool("write", json!({ "changes": [] }))),
    ];
    for (method, path, body) in &requests {
        // Always the same answer, also for a name that is not there.
        let answer = send(&server, &anna, method, path, body).await;
        assert_eq!(answer, refused, "{method} {path} {body}");
    }
    assert_eq!(with_key(&server).await, refused);
    assert_eq!(server.count(), "1");

    // The other role and the clients without a role see no difference.
    let seen = send(&server, &bert, "POST", "/v1/query", query).await;
    assert!(seen.0 == 200 && seen.1.contains("secret_word"), "{}", seen.1);
    let saved = send(&server, &bert, "POST", "/v1/write", &insert("b").to_string()).await;
    assert_eq!(saved.0, 200, "{}", saved.1);
    assert_eq!(server.insert(Role::Write, "c").await.0, 200);

    // Only the owner learns which role it is, and why.
    let describe = tool("describe", json!({}));
    for role in [Role::Read, Role::Write, Role::Admin] {
        let http = server.send(role, "GET", "/v1/describe", "").await.1;
        let agent = server.send(role, "POST", "/mcp", &describe).await.1;
        for text in [http, agent] {
            assert_eq!(text.contains("does not work"), role == Role::Admin, "{role:?}: {text}");
        }
    }

    // The owner can correct it, and the client has its rights again.
    let fixed = server.send(Role::Admin, "POST", "/v1/write", &roles().to_string()).await;
    assert_eq!(fixed.0, 200, "{}", fixed.1);
    assert_eq!(send(&server, &anna, "GET", "/v1/describe", "").await.0, 200);
    assert_eq!(with_key(&server).await.0, 200);
    assert_eq!(server.count(), "3");
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_owner_can_remove_a_role_that_does_not_work() {
    let (server, [anna, bert]) = start().await;
    let server = server.restart_after(break_clerk).await;
    let changes = json!({ "changes": [{ "op": "set_roles",
        "roles": [{ "name": "helper", "rule": "read items" }] }] });
    let removed = server.send(Role::Admin, "POST", "/v1/write", &changes.to_string()).await;
    assert_eq!(removed.0, 200, "{}", removed.1);
    let gone = send(&server, &anna, "GET", "/v1/describe", "").await;
    assert!(gone.0 == 403 && gone.1.contains("has no role"), "{}", gone.1);
    assert_eq!(send(&server, &bert, "GET", "/v1/describe", "").await.0, 200);
    server.stop().await;
}

#[test]
fn a_role_that_does_not_work_gets_no_token() {
    let dir = new_dir();
    let path = dir.join("shop.lobster");
    let db = Database::create(&path).unwrap();
    db.change(|writer| {
        let fields = json!([{ "name": "name", "type": "string" }]);
        writer.create_collection("items", serde_json::from_value(fields).unwrap())?;
        writer.set_roles(serde_json::from_value(roles()["changes"][0]["roles"].clone()).unwrap())
    })
    .unwrap();
    drop(db);
    break_clerk(&path);
    let add = |role| token::add(&path, role, Role::Write, Some(role), Some(1));
    let error = add("clerk").unwrap_err().to_string();
    assert!(error.contains("does not work"), "{error}");
    assert!(!path.with_extension("lobster.tokens").exists());
    add("helper").unwrap();
    // While a server has the file open, the command cannot look into it. The server refuses the
    // client.
    let _open = Database::open(&path).unwrap();
    add("clerk").unwrap();
}
