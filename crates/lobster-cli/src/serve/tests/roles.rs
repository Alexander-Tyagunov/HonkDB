//! A role whose rule does not work with the schema. No version of the program saves one, so the tests
//! write it into the file.

use lobster_store::Store;

use super::contract::whole;
use super::*;

const KEY: &str = "Zm9yIGEgcm9sZSB0aGF0IGlzIGJyb2tlbg";
const QUERY: &str = r#"{"query": "items"}"#;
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
    let (status, body) = server.send(Role::Admin, "POST", "/v1/write", &roles().to_string()).await;
    assert_eq!(status, 200, "{body}");
    let path = server.dir.join("shop.lobster");
    let secrets = [("anna", "clerk"), ("bert", "helper")]
        .map(|(name, role)| users::add_app(&path, name, Role::Write, Some(role), Some(1)).unwrap());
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

/// The call of a tool.
fn tool(name: &str, arguments: &Json) -> String {
    rpc("tools/call", &json!({ "name": name, "arguments": arguments }))
}

/// One request for each address, and the ones that could name something of the schema.
fn requests() -> [(&'static str, &'static str, String); 17] {
    [
        ("GET", "/v1/info", String::new()),
        ("GET", "/v1/describe", String::new()),
        ("GET", "/v1/schema", String::new()),
        ("GET", "/v1/rules", String::new()),
        ("POST", "/v1/query", QUERY.into()),
        ("POST", "/v1/query", r#"{"query": "no_such_thing"}"#.into()),
        ("POST", "/v1/export", QUERY.into()),
        ("POST", "/v1/write", insert("secret_word").to_string()),
        ("POST", "/v1/write", r#"{"changes": []}"#.into()),
        ("POST", "/v1/load", format!("{{}}\n{}\n", insert("a")["changes"][0])),
        ("POST", "/v1/history", "{}".into()),
        ("GET", "/v1/file?collection=items&id=1&field=name", String::new()),
        ("PUT", "/v1/file?collection=items&id=1&field=name", "x".into()),
        ("POST", "/mcp", rpc("tools/list", &json!({}))),
        ("POST", "/mcp", tool("describe", &json!({}))),
        ("POST", "/mcp", tool("query", &json!({ "query": "items" }))),
        ("POST", "/mcp", tool("write", &json!({ "changes": [] }))),
    ]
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
    for (method, path, body) in &requests() {
        // Always the same answer, also for a name that is not there.
        let answer = send(&server, &anna, method, path, body).await;
        assert_eq!(answer, refused, "{method} {path} {body}");
    }
    assert_eq!(with_key(&server).await, refused);
    assert_eq!(server.count(), "1");

    // The other role and the clients without a role see no difference.
    let seen = send(&server, &bert, "POST", "/v1/query", QUERY).await;
    assert!(seen.0 == 200 && seen.1.contains("secret_word"), "{}", seen.1);
    let saved = send(&server, &bert, "POST", "/v1/write", &insert("b").to_string()).await;
    assert_eq!(saved.0, 200, "{}", saved.1);
    assert_eq!(server.insert(Role::Write, "c").await.0, 200);

    // Only the owner sees the roles and their rules, which one does not work, and why.
    let describe = tool("describe", &json!({}));
    for role in [Role::Read, Role::Write, Role::Admin] {
        let http = server.send(role, "GET", "/v1/describe", "").await.1;
        let agent = server.send(role, "POST", "/mcp", &describe).await.1;
        for text in [http, agent] {
            assert!(text.contains("items"), "{role:?}: {text}");
            for word in ["does not work", "clerk", "helper", "secret_word"] {
                assert_eq!(text.contains(word), role == Role::Admin, "{role:?}, {word}: {text}");
            }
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
    assert!(gone.0 == 403 && gone.1.contains("does not work"), "{}", gone.1);
    assert_eq!(send(&server, &bert, "GET", "/v1/describe", "").await.0, 200);
    server.stop().await;
}

/// The lines of the head without the ones that differ for each request, and the body. `more` has more
/// lines for the head of the request.
async fn compared(
    server: &Server,
    secret: &str,
    more: &str,
    of: &(&str, &str, String),
) -> (String, String) {
    let (method, path, body) = of;
    let head = format!("Authorization: Bearer {secret}\r\n{more}");
    let (head, body) = whole(server, request(method, path, &head, body)).await;
    let own = ["date:", "lobster-request-id:"];
    let lines = head.lines().filter(|line| !own.iter().any(|name| line.starts_with(name)));
    (lines.collect::<Vec<_>>().join("\n"), body)
}

/// Which of the two it is would tell a client what the owner did.
#[tokio::test(flavor = "multi_thread")]
async fn a_missing_role_and_one_that_does_not_work_give_the_same_answer() {
    let (server, [anna, _]) = start().await;
    let server = server.restart_after(break_clerk).await;
    let path = server.dir.join("shop.lobster");
    let carl = users::add_app(&path, "carl", Role::Write, Some("no_such_role"), Some(1)).unwrap();
    for request in &requests() {
        let broken = compared(&server, &anna, "", request).await;
        assert!(broken.0.starts_with("http/1.1 403"), "{request:?}: {broken:?}");
        assert_eq!(broken, compared(&server, &carl, "", request).await, "{request:?}");
    }
    server.stop().await;
}

/// Neither the body, nor a new key, nor the kind of the role changes the answer.
#[tokio::test(flavor = "multi_thread")]
async fn the_answer_about_the_role_comes_before_the_body() {
    let (server, [anna, _]) = start().await;
    let server = server.restart_after(break_clerk).await;
    let path = server.dir.join("shop.lobster");
    let carl = users::add_app(&path, "carl", Role::Write, Some("no_such_role"), Some(1)).unwrap();
    let good = insert("a");
    let dry = json!({ "changes": good["changes"], "dry_run": true });
    let unknown = json!({ "changes": [{ "op": "delete", "collection": "gone", "id": 1 }] });
    let bodies = [
        String::new(),
        "{".into(),
        "[]".into(),
        r#"{"other": 1}"#.into(),
        "[".repeat(10_000),
        dry.to_string(),
        unknown.to_string(),
        good.to_string(),
        format!("{{}}\n{}\n", good["changes"][0]),
        format!("{{\"dry_run\": true}}\n{}\n", good["changes"][0]),
    ];
    let refused = compared(&server, &anna, "", &("GET", "/v1/describe", String::new())).await;
    assert!(refused.0.starts_with("http/1.1 403"), "{refused:?}");
    let key = format!("Idempotency-Key: {KEY}\r\n");
    for body in bodies {
        for path in ["/v1/write", "/v1/load"] {
            let request = ("POST", path, body.clone());
            for (secret, more) in [(&anna, ""), (&anna, &*key), (&carl, ""), (&carl, &*key)] {
                let answer = compared(&server, secret, more, &request).await;
                assert_eq!(answer, refused, "{more} {request:?}");
            }
        }
    }
    assert_eq!(server.count(), "0");
    server.stop().await;
}

/// Only the client that made a key learns that its write is saved.
#[tokio::test(flavor = "multi_thread")]
async fn a_client_without_its_role_learns_nothing_about_the_key_of_another_one() {
    let (server, [anna, bert]) = start().await;
    let body = insert("a").to_string();
    let load = format!("{{}}\n{}\n", insert("b")["changes"][0]);
    let load_key = KEY.to_lowercase();
    let ask = async |secret: &str, key: &str, path: &str, body: &str| {
        let head = format!("Authorization: Bearer {secret}\r\nIdempotency-Key: {key}\r\n");
        exchange(server.connect().await, request("POST", path, &head, body)).await
    };
    let with_key = async |secret: &str| ask(secret, KEY, "/v1/write", &body).await;
    let keep = async |roles: Json| {
        let changes = json!({ "changes": [{ "op": "set_roles", "roles": roles }] });
        let (status, body) =
            server.send(Role::Admin, "POST", "/v1/write", &changes.to_string()).await;
        assert_eq!(status, 200, "{body}");
    };
    let first = with_key(&bert).await;
    assert_eq!(first.0, 200, "{}", first.1);
    let first = ask(&bert, &load_key, "/v1/load", &load).await;
    assert_eq!(first.0, 200, "{}", first.1);

    // The role of anna is gone, and the one of bert is not.
    keep(json!([{ "name": "helper", "rule": "write items" }])).await;
    let refused = send(&server, &anna, "GET", "/v1/describe", "").await;
    assert!(refused.0 == 403 && refused.1.contains("does not work"), "{}", refused.1);
    assert_eq!(with_key(&anna).await, refused);
    assert_eq!(with_key(&bert).await.0, 200);

    // Now both are gone, and only bert made the key.
    keep(json!([])).await;
    assert_eq!(with_key(&anna).await, refused);
    let own = with_key(&bert).await;
    assert!(own.0 == 409 && own.1.contains("saved_answer_unavailable"), "{}", own.1);
    assert_eq!(ask(&bert, &load_key, "/v1/load", &load).await, own);
    // The key is known, but the request is another one, or it is no request at all.
    for other in [&*insert("c").to_string(), &load, "{", ""] {
        assert_eq!(ask(&bert, KEY, "/v1/write", other).await, refused, "{other}");
    }
    assert_eq!(ask(&bert, KEY, "/v1/load", &body).await, refused);
    assert_eq!(server.count(), "2");
    server.stop().await;
}

/// The owner must say yes before a role works again, because its clients then have their rights back.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_field_that_makes_a_role_work_needs_a_yes() {
    let (server, [anna, _]) = start().await;
    // The helper has no rights in `items` now, so only the role that does not work can need a yes.
    let changes = |file: &Path| {
        break_clerk(file);
        replace(file, r#""write items""#, r#""write goods""#);
    };
    let server = server.restart_after(changes).await;
    let add = |name: &str, yes: Option<bool>, is_dry: bool| {
        let fields = json!([{ "name": name, "type": "string" }]);
        let mut change = json!({ "op": "add_fields", "collection": "items", "fields": fields });
        if let Some(yes) = yes {
            change["roles_can_use"] = yes.into();
        }
        json!({ "changes": [change], "dry_run": is_dry }).to_string()
    };
    let write = async |body: &str| server.send(Role::Admin, "POST", "/v1/write", body).await;
    let describe = async || send(&server, &anna, "GET", "/v1/describe", "").await.0;

    // Another field changes no role.
    let (status, body) = write(&add("other", None, false)).await;
    assert_eq!(status, 200, "{body}");
    let (status, body) = write(&add("gone", None, true)).await;
    assert!(status == 200 && body.contains(r#""roles_changed":["clerk"]"#), "{body}");
    for yes in [None, Some(false)] {
        let (status, body) = write(&add("gone", yes, false)).await;
        assert_eq!(status, 409, "{body}");
        let answer: Json = serde_json::from_str(&body).unwrap();
        assert_eq!(answer["error"]["code"], "roles_can_use", "{body}");
        let message = answer["error"]["message"].as_str().unwrap();
        for part in ["the role 'clerk' works again", "It can read: items", "It can write: items"] {
            assert!(message.contains(part), "{part}: {message}");
        }
        assert_eq!(describe().await, 403);
    }
    let (status, body) = write(&add("gone", Some(true), false)).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(describe().await, 200);
    server.stop().await;
}

/// Without the owner, a client must not give a role its rights back, and must not learn which name the
/// rule needs.
#[tokio::test(flavor = "multi_thread")]
async fn only_the_owner_can_make_a_role_work_again() {
    let (server, [anna, _]) = start().await;
    let server = server.restart_after(break_clerk).await;
    let add = |name: &str, is_dry: bool| {
        let fields = json!([{ "name": name, "type": "string" }]);
        let change = json!({ "op": "add_fields", "collection": "items", "fields": fields,
            "roles_can_use": true });
        json!({ "changes": [change], "dry_run": is_dry }).to_string()
    };
    let refused = server.send(Role::Write, "POST", "/v1/write", &add("other", true)).await;
    assert!(refused.0 == 403 && refused.1.contains("owner_only"), "{}", refused.1);
    for word in ["other", "gone", "clerk", "secret_word"] {
        assert!(!refused.1.contains(word), "{word}: {}", refused.1);
    }
    // The rule needs the field `gone`.
    for (name, is_dry) in [("gone", true), ("gone", false), ("other", false)] {
        let answer = server.send(Role::Write, "POST", "/v1/write", &add(name, is_dry)).await;
        assert_eq!(answer, refused, "{name} {is_dry}");
    }
    let describe = async || send(&server, &anna, "GET", "/v1/describe", "").await;
    assert_eq!(describe().await.0, 403);
    assert_eq!(server.insert(Role::Write, "a").await.0, 200);

    // A rename by the owner goes through, and tells that this role stays as it is.
    for is_dry in [true, false] {
        let change = json!({ "op": "rename_field", "collection": "items", "field": "name",
            "to": "title" });
        let body = json!({ "changes": [change], "dry_run": is_dry }).to_string();
        let (status, body) = server.send(Role::Admin, "POST", "/v1/write", &body).await;
        assert_eq!(status, 200, "{body}");
        let answer: Json = serde_json::from_str(&body).unwrap();
        assert_eq!(answer["renamed"][0]["roles_not_changed"], json!(["clerk"]), "{body}");
        assert!(answer["roles_changed"].is_null(), "{body}");
    }
    assert_eq!(describe().await.0, 403);

    let (status, body) = server.send(Role::Admin, "POST", "/v1/write", &add("gone", true)).await;
    assert!(status == 200 && body.contains(r#""roles_changed":["clerk"]"#), "{body}");
    assert_eq!(describe().await.0, 403);
    let (status, body) = server.send(Role::Admin, "POST", "/v1/write", &add("gone", false)).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(describe().await.0, 200);
    server.stop().await;
}

/// A load can create the collection that a rule needs.
#[tokio::test(flavor = "multi_thread")]
async fn the_dry_run_of_a_load_tells_which_role_works_again() {
    let (server, [anna, _]) = start().await;
    let other = |file: &Path| replace(file, "write items where", "write goods where");
    let server = server.restart_after(other).await;
    let load = |is_dry: bool| {
        let fields = json!([{ "name": "name", "type": "string" }]);
        let create = json!({ "collection": "goods", "fields": fields });
        let line = json!({ "op": "insert", "collection": "goods", "record": { "name": "a" } });
        format!("{}\n{line}\n", json!({ "dry_run": is_dry, "create": create }))
    };
    for is_dry in [true, false] {
        let (status, body) = server.send(Role::Write, "POST", "/v1/load", &load(is_dry)).await;
        assert!(status == 403 && body.contains("owner_only"), "{body}");
        assert!(!body.contains("clerk"), "{body}");
    }
    let (status, body) = server.send(Role::Admin, "POST", "/v1/load", &load(true)).await;
    assert!(status == 200 && body.contains(r#""roles_changed":["clerk"]"#), "{body}");
    assert_eq!(send(&server, &anna, "GET", "/v1/describe", "").await.0, 403);
    let (status, body) = server.send(Role::Admin, "POST", "/v1/load", &load(false)).await;
    assert!(status == 200 && !body.contains("roles_changed"), "{body}");
    assert_eq!(send(&server, &anna, "GET", "/v1/describe", "").await.0, 200);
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
    let add = |role| users::add_app(&path, role, Role::Write, Some(role), Some(1));
    let error = add("clerk").unwrap_err().to_string();
    assert!(error.contains("does not work"), "{error}");
    assert!(!path.with_extension("lobster.users").exists());
    add("helper").unwrap();
    // While a server has the file open, the command cannot look into it. The server refuses the
    // client.
    let _open = Database::open(&path).unwrap();
    add("clerk").unwrap();
}
