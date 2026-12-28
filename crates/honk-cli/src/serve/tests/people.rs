//! People at the server: joining, the signature of a change, and the management of the users.

use super::*;
use crate::ring::keys::Keys;
use crate::users::people::{NewKeys, invite, setup};

/// Sends JSON with a token and more lines in the head.
pub(super) async fn ask(
    server: &Server,
    token: &str,
    path: &str,
    head: &str,
    body: &str,
) -> (u16, Json) {
    let head = format!("Authorization: Bearer {token}\r\n{head}");
    let (status, body) = exchange(server.connect().await, request("POST", path, &head, body)).await;
    (status, serde_json::from_str(&body).unwrap_or(Json::Null))
}

pub(super) async fn join(
    server: &Server,
    keys: &Keys,
    password: &str,
    computer: &str,
) -> (u16, Json) {
    let body = serde_json::to_string(&keys.joining(password, None, computer).unwrap()).unwrap();
    let (status, body) =
        exchange(server.connect().await, request("POST", "/v1/join", "", &body)).await;
    (status, serde_json::from_str(&body).unwrap())
}

/// Signs a request with the keys of a person.
pub(super) async fn sign(server: &Server, keys: &Keys, path: &str, body: &str) -> String {
    let (status, to_sign) = ask(server, &keys.token, "/v1/sign", "", "").await;
    assert_eq!(status, 200, "{to_sign}");
    let to_sign = serde_json::from_value(to_sign).unwrap();
    let sign = keys.confirm.sign(&to_sign, "POST", path, body.as_bytes()).unwrap();
    format!("Honk-Signature: {sign}\r\n")
}

/// Changes the users as the admin.
async fn order(server: &Server, order: &Json) -> (u16, Json) {
    let body = order.to_string();
    let (status, body) = server.send(Role::Admin, "POST", "/v1/users", &body).await;
    (status, serde_json::from_str(&body).unwrap())
}

fn path(server: &Server) -> std::path::PathBuf {
    server.dir.join("shop.honk")
}

const ROLES: &str = r#"{"changes": [{"op": "set_roles", "roles": []}]}"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_joins_with_a_one_time_password() {
    let server = Server::start().await;
    let (status, done) = order(
        &server,
        &json!({ "op": "add", "name": "anna", "person": true, "role": "write", "days": null }),
    )
    .await;
    assert_eq!(status, 200, "{done}");
    let password = done["password"].as_str().unwrap();
    let keys = Keys::new().unwrap();
    let (status, answer) = join(&server, &keys, password, "laptop").await;
    assert_eq!((status, &answer["user"], &answer["role"]), (200, &"anna".into(), &"write".into()));
    // The answer can get lost, so the same computer can ask again.
    assert_eq!(join(&server, &keys, password, "laptop").await, (200, answer));
    // Another one learns that somebody was there before.
    let (status, answer) = join(&server, &Keys::new().unwrap(), password, "laptop").await;
    assert_eq!((status, &answer["error"]["code"]), (409, &"already_used".into()));
    assert!(answer["error"]["hint"].as_str().unwrap().contains("--end-others"));

    let body = insert("a").to_string();
    assert_eq!(ask(&server, &keys.token, "/v1/write", "", &body).await.0, 200);
    let (_, list) = server.send(Role::Admin, "GET", "/v1/users", "").await;
    let list: Json = serde_json::from_str(&list).unwrap();
    let anna = &list["users"][3];
    assert_eq!((&anna["name"], &anna["computers"][0]["name"]), (&"anna".into(), &"laptop".into()));
    for secret in [password, &keys.token, &crate::token::hash(&keys.token)] {
        assert!(!list.to_string().contains(secret));
    }

    let forget = json!({ "op": "forget", "name": "anna", "computer": "laptop" });
    assert_eq!(order(&server, &forget).await.0, 200);
    assert_eq!(ask(&server, &keys.token, "/v1/write", "", &body).await.0, 401);
    assert_eq!(join(&server, &keys, password, "laptop").await.0, 409, "it does not come back");
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_request_to_join_tells_nothing_and_must_wait() {
    let server = Server::start().await;
    let keys = Keys::new().unwrap();
    let wrong = join(&server, &keys, "0000-0000-0000-0000-0000-0000", "laptop").await;
    assert_eq!(wrong.0, 401);
    let old = setup_old(&server);
    assert_eq!(join(&server, &keys, &old, "laptop").await, wrong, "an old one is the same");
    let send = async |head: &str, body: &str| {
        exchange(server.connect().await, request("POST", "/v1/join", head, body)).await
    };
    let secret = r#"{"password": "my-secret", "computer": 5}"#;
    let (status, answer) = send("Honk-Error-Values: yes\r\n", secret).await;
    assert_eq!(status, 400);
    assert!(!answer.contains("my-secret"));
    assert_eq!(send("", &" ".repeat(5000)).await.0, 413);
    assert_eq!(send("Origin: http://a.example\r\n", "{}").await.0, 403);
    let mut last = 0;
    for _ in 0..30 {
        last = join(&server, &keys, "0", "laptop").await.0;
    }
    assert_eq!(last, 429);
    // A right one works also then.
    let password = invite(&path(&server), "Admin", false).unwrap();
    assert_eq!(join(&server, &keys, &password, "phone").await.0, 200);
    server.stop().await;
}

/// A person whose one-time password is too old.
fn setup_old(server: &Server) -> String {
    let file = server.dir.join("shop.honk.users");
    let other = server.dir.join("other.honk");
    fs::write(&other, "").unwrap();
    let (_, password) = setup(&other, "old").unwrap();
    let text = fs::read_to_string(server.dir.join("other.honk.users")).unwrap();
    let old: Json = serde_json::from_str(&text).unwrap();
    let mut all: Json = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    let mut user = old["users"][0].clone();
    user["invitation"]["until"] = 1000.into();
    all["users"].as_array_mut().unwrap().push(user);
    fs::write(&file, all.to_string()).unwrap();
    password
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_of_the_rules_needs_a_signature_for_exactly_this_request() {
    let server = Server::start().await;
    let app = users::add_app(&path(&server), "app", Role::Admin, None, Some(1)).unwrap();
    let admin = ADMIN.token.as_str();
    let write = async |token: &str, head: &str, body: &str| {
        let (status, answer) = ask(&server, token, "/v1/write", head, body).await;
        (status, answer["error"]["code"].as_str().unwrap_or_default().to_owned())
    };
    let refused = |code: &str| (403, code.to_owned());
    // No key alone can do it, and an app cannot sign.
    for token in [&app, admin] {
        for op in [
            json!({ "op": "set_roles", "roles": [] }),
            json!({ "op": "set_role", "name": "a", "rule": "read items", "expected": null }),
            json!({ "op": "set_triggers", "collection": "items", "triggers": [] }),
            json!({ "op": "set_trigger", "collection": "items", "name": "a", "rule": null }),
            json!({ "op": "set_schedules", "schedules": [] }),
            json!({ "op": "set_schedule", "name": "a", "rule": null }),
        ] {
            // Also behind a change that needs none.
            let mut changes = insert("a");
            changes["changes"].as_array_mut().unwrap().push(op);
            assert_eq!(write(token, "", &changes.to_string()).await, refused("not_allowed"));
        }
        let arguments = json!({ "changes": [{ "op": "set_roles", "roles": [] }] });
        let call = rpc("tools/call", &json!({ "name": "write", "arguments": arguments }));
        let (_, answer) = ask(&server, token, "/mcp", "", &call).await;
        assert_eq!(answer["result"]["isError"], true, "{answer}");
        let dry = ROLES.replace("]}]", "]}], \"dry_run\": true");
        assert_eq!(write(token, "", &dry).await.0, 200, "to try it needs none");
    }
    assert_eq!(server.count(), "0");
    assert_eq!(ask(&server, &app, "/v1/sign", "", "").await.0, 403);
    assert_eq!(server.send(Role::Write, "POST", "/v1/sign", "").await.0, 403);

    let wrong = refused("wrong_signature");
    let signed = sign(&server, &ADMIN, "/v1/write", ROLES).await;
    let other = ROLES.replace("[]}", "[ ]}");
    assert_eq!(write(admin, &signed, &other).await, wrong, "another body");
    assert_eq!(write(admin, &signed, ROLES).await, wrong, "the value is used up");
    let signed = sign(&server, &ADMIN, "/v1/users", ROLES).await;
    assert_eq!(write(admin, &signed, ROLES).await, wrong, "another address");
    let keys = Keys { token: ADMIN.token.clone(), confirm: Keys::new().unwrap().confirm };
    let signed = sign(&server, &keys, "/v1/write", ROLES).await;
    assert_eq!(write(admin, &signed, ROLES).await, wrong, "another key");
    let signed = sign(&server, &ADMIN, "/v1/write", ROLES).await;
    assert_eq!(write(admin, &signed.repeat(2), ROLES).await, wrong, "two signatures");
    assert_eq!(write(admin, "Honk-Signature: x\r\n", ROLES).await, wrong);
    let signed = sign(&server, &ADMIN, "/v1/write", ROLES).await;
    assert_eq!(write(&app, &signed, ROLES).await, refused("forbidden"), "an app cannot use it");
    assert_eq!(write(admin, &signed, ROLES).await.0, 200, "and the value was not lost by that");
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_signed_admin_manages_the_users() {
    let server = Server::start().await;
    let app = users::add_app(&path(&server), "app", Role::Admin, None, Some(1)).unwrap();
    let add = json!({ "op": "add", "name": "site", "role": "read", "days": 90 });
    for token in [&server.tokens[0], &server.tokens[1]] {
        assert_eq!(ask(&server, token, "/v1/users", "", &add.to_string()).await.0, 403);
        let head = format!("Authorization: Bearer {token}\r\n");
        let list = request("GET", "/v1/users", &head, "");
        assert_eq!(exchange(server.connect().await, list).await.0, 403);
    }
    for token in [app.as_str(), &ADMIN.token] {
        assert_eq!(ask(&server, token, "/v1/users", "", &add.to_string()).await.0, 403);
    }
    let (status, done) = order(&server, &add).await;
    assert_eq!((status, &done["user"]["role"]), (200, &"read".into()), "{done}");
    let token = done["token"].as_str().unwrap().to_owned();
    let query = r#"{"query": "items"}"#;
    assert_eq!(ask(&server, &token, "/v1/query", "", query).await.0, 200);
    for (wrong, part) in [
        (add.clone(), "already"),
        (json!({ "op": "add", "name": "b", "role": "own", "days": 1 }), "no role"),
        (json!({ "op": "add", "name": "b", "role": "admin", "days": null }), "needs an end"),
        (json!({ "op": "add", "name": "b", "role": "read" }), "missing field"),
        (json!({ "op": "change", "name": "site" }), "say what to change"),
        (json!({ "op": "token", "name": "Admin" }), "is a person"),
        (json!({ "op": "invite", "name": "site" }), "is an app"),
        (json!({ "op": "remove", "name": "nobody" }), "no user"),
    ] {
        let (status, answer) = order(&server, &wrong).await;
        assert_eq!(status, 400, "{answer}");
        assert!(answer["error"]["message"].as_str().unwrap().contains(part), "{answer}");
    }
    let change = json!({ "op": "change", "name": "site", "role": "write", "knowledge": "use" });
    let (_, done) = order(&server, &change).await;
    assert_eq!(
        (&done["user"]["role"], &done["user"]["knowledge"]),
        (&"write".into(), &"use".into())
    );
    assert_eq!(order(&server, &json!({ "op": "remove", "name": "site" })).await.0, 200);
    assert_eq!(ask(&server, &token, "/v1/query", "", query).await.0, 401);
    // A damaged file refuses everybody, and the client does not learn its path.
    fs::write(server.dir.join("shop.honk.users"), "{").unwrap();
    assert_eq!(server.send(Role::Admin, "GET", "/v1/users", "").await.0, 401);
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_role_with_a_user_stays_at_the_server_too() {
    let server = Server::start().await;
    let set = |roles: Json| json!({ "changes": [{ "op": "set_roles", "roles": roles }] });
    let send =
        async |body: Json| server.send(Role::Admin, "POST", "/v1/write", &body.to_string()).await;
    let own = json!([{ "name": "own", "rule": "read items" }]);
    assert_eq!(send(set(own)).await.0, 200);
    let add = json!({ "op": "add", "name": "anna", "role": "own", "days": 1 });
    assert_eq!(order(&server, &add).await.0, 200);
    let one = json!({ "changes": [
        { "op": "set_role", "name": "own", "rule": null, "expected": "read items" }] });
    for body in [set(json!([])), one] {
        let (status, answer) = send(body).await;
        assert_eq!(status, 409, "{answer}");
        assert!(answer.contains("role_in_use") && answer.contains("anna"), "{answer}");
    }
    let other = json!([{ "name": "own", "rule": "read items where id > 1" }]);
    assert_eq!(send(set(other)).await.0, 200, "another rule is no other role");
    assert_eq!(order(&server, &json!({ "op": "remove", "name": "anna" })).await.0, 200);

    // A repeated request gets its saved answer, also when a user has a new role with this name.
    let body = set(json!([])).to_string();
    let remove = async || {
        let key = "Idempotency-Key: 0123456789abcdef01234567\r\n";
        let head = format!("{key}{}", sign(&server, &ADMIN, "/v1/write", &body).await);
        ask(&server, &ADMIN.token, "/v1/write", &head, &body).await
    };
    let first = remove().await;
    assert_eq!(first.0, 200, "{}", first.1);
    let own = json!([{ "name": "own", "rule": "read items" }]);
    assert_eq!(send(set(own)).await.0, 200);
    let add = json!({ "op": "add", "name": "ben", "role": "own", "days": 1 });
    assert_eq!(order(&server, &add).await.0, 200);
    assert_eq!(remove().await, first);
    assert_eq!(send(set(json!([]))).await.0, 409, "a new request still finds the user");
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_changes_its_keys_with_a_signature_of_the_old_one() {
    let server = Server::start().await;
    // Each person can do it, also one who can do nothing else with a request.
    let add = json!({ "op": "add", "name": "bo", "person": true, "role": "backup", "days": null });
    let (_, done) = order(&server, &add).await;
    let [old, new, other] = [(); 3].map(|()| Keys::new().unwrap());
    join(&server, &old, done["password"].as_str().unwrap(), "laptop").await;
    let body = |keys: &Keys| serde_json::to_string(&keys.public().unwrap()).unwrap();
    let renew = async |keys: &Keys, head: &str, body: &str| {
        ask(&server, &keys.token, "/v1/renew", head, body).await
    };
    let known = async |keys: &Keys| {
        let head = format!("Authorization: Bearer {}\r\n", *keys.token);
        exchange(server.connect().await, request("GET", "/v1/info", &head, "")).await.0
    };
    assert_eq!(renew(&old, "", &body(&new)).await.0, 403, "a token is not enough");
    let app = &server.tokens[1];
    assert_eq!(ask(&server, app, "/v1/renew", "", &body(&new)).await.0, 403);
    let signed = sign(&server, &old, "/v1/renew", &body(&other)).await;
    assert_eq!(renew(&old, &signed, &body(&new)).await.0, 403, "a signature for other keys");
    let half = NewKeys { key_sha256: crate::token::hash(app), ..new.public().unwrap() };
    let half = serde_json::to_string(&half).unwrap();
    let signed = sign(&server, &old, "/v1/renew", &half).await;
    assert_eq!(renew(&old, &signed, &half).await.0, 400, "the key of another user");
    assert_eq!((known(&old).await, known(&new).await), (200, 401));

    let signed = sign(&server, &old, "/v1/renew", &body(&new)).await;
    assert_eq!(renew(&old, &signed, &body(&new)).await, (200, json!({ "user": "bo" })));
    assert_eq!((known(&old).await, known(&new).await), (401, 200));
    let signed = sign(&server, &new, "/v1/renew", &body(&other)).await;
    assert_eq!(renew(&new, &signed, &body(&other)).await.0, 200, "the new one signs now");
    let (_, list) = server.send(Role::Admin, "GET", "/v1/users", "").await;
    let list: Json = serde_json::from_str(&list).unwrap();
    assert_eq!(list["users"][3]["computers"].as_array().unwrap().len(), 1);
    server.stop().await;
}

/// Strangers can keep connections open, but not the places for the people that join.
#[tokio::test(flavor = "multi_thread")]
async fn slow_bodies_do_not_stop_others_from_joining() {
    let server = Server::start().await;
    let mut slow = Vec::new();
    for _ in 0..20 {
        let mut one = server.connect().await;
        let head = "POST /v1/join HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 200\r\n\r\n{";
        one.write_all(head.as_bytes()).await.unwrap();
        slow.push(one);
    }
    sleep(Duration::from_millis(200)).await;
    let password = invite(&path(&server), "Admin", false).unwrap();
    assert_eq!(join(&server, &Keys::new().unwrap(), &password, "phone").await.0, 200);
    drop(slow);
    server.stop().await;
}

/// Another program holds the file of the users at the first moment of a day.
#[tokio::test(flavor = "multi_thread")]
async fn many_requests_at_a_locked_file_leave_the_others_alone() {
    let server = Server::start().await;
    let users = path(&server).with_file_name("shop.honk.users");
    let text = fs::read_to_string(&users).unwrap();
    let mut json: Json = serde_json::from_str(&text).unwrap();
    for user in json["users"].as_array_mut().unwrap() {
        for key in user["keys"].as_array_mut().unwrap() {
            key["used"] = (key["used"].as_i64().unwrap() - 1).into();
        }
    }
    fs::write(&users, json.to_string()).unwrap();
    let lock = honk_views::files::lock(&users).unwrap();
    // More than the threads of the runtime for such work, which are 512.
    for _ in 0..600 {
        assert_eq!(server.send(Role::Read, "GET", "/v1/info", "").await.0, 200);
    }
    let body = insert("a").to_string();
    let write = server.send(Role::Admin, "POST", "/v1/write", &body);
    let (status, _) = timeout(Duration::from_secs(5), write).await.unwrap();
    assert_eq!(status, 200);
    drop(lock);
    server.stop().await;
}

/// The pages in a browser send `Honk-Most`, so a script in such a page has no more than `write`.
#[tokio::test(flavor = "multi_thread")]
async fn an_admin_who_asks_for_less_gets_the_same_as_a_writer() {
    let server = Server::start().await;
    assert_eq!(server.insert(Role::Write, "a").await.0, 200);
    let write = |change: Json| json!({ "changes": [change] }).to_string();
    let most = "Honk-Most: write\r\n";
    for (method, path, body, is_only_for_admins) in [
        ("GET", "/v1/schema", String::new(), false),
        ("POST", "/v1/query", json!({ "query": "items" }).to_string(), false),
        ("POST", "/v1/write", insert("b").to_string(), false),
        (
            "POST",
            "/v1/write",
            write(json!({ "op": "purge", "collection": "items", "id": 1 })),
            true,
        ),
        (
            "POST",
            "/v1/write",
            write(json!({ "op": "set_role", "name": "x", "rule": "read items", "expected": null })),
            true,
        ),
        ("POST", "/v1/backup", String::new(), true),
        ("GET", "/v1/users", String::new(), true),
        ("POST", "/v1/users", json!({ "op": "remove", "name": "Read" }).to_string(), true),
    ] {
        // Also with a good signature.
        let sign = server.sign(ADMIN.token.as_str(), method, path, &body).await;
        let head = server.login(Role::Admin) + &sign + most;
        let answer = exchange(server.connect().await, request(method, path, &head, &body)).await;
        let expected = server.send(Role::Write, method, path, &body).await;
        let is_same = answer.0 == expected.0;
        assert!(is_same, "{path} {body}: {answer:?} {expected:?}");
        assert_eq!(answer.0 != 200, is_only_for_admins, "{path} {body}: {answer:?}");
    }
    let info = |role, most: &'static str| {
        let (head, server) = (server.login(role) + most, &server);
        async move { exchange(server.connect().await, request("GET", "/v1/info", &head, "")).await }
    };
    let role = |(status, body): (u16, String)| {
        assert_eq!(status, 200, "{body}");
        serde_json::from_str::<Json>(&body).unwrap()["token"]["role"].clone()
    };
    assert_eq!(role(info(Role::Admin, most).await), "write");
    assert_eq!(role(info(Role::Read, most).await), "read", "it never gives more");
    for wrong in
        ["Honk-Most: admin\r\n", "Honk-Most: \r\n", "Honk-Most: write\r\nHonk-Most: write\r\n"]
    {
        assert_eq!(info(Role::Admin, wrong).await.0, 400, "{wrong}");
    }
    server.stop().await;
}
