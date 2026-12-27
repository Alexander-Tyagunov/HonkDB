//! The operations that change one trigger, scheduled action or role, and `/v1/rules`.

use super::*;

const TRIGGER: &str = "on insert do update items where id = 9 set name = \"x\"";
const EVERY: &str = "every day at 09:00 do insert items { name: \"run\" }";

async fn write(server: &Server, role: Role, change: &Json, is_dry: bool) -> (u16, Json) {
    let body = json!({ "changes": [change], "dry_run": is_dry }).to_string();
    let (status, body) = server.send(role, "POST", "/v1/write", &body).await;
    (status, serde_json::from_str(&body).unwrap())
}

async fn rules(server: &Server, role: Role) -> Json {
    let (status, body) = server.send(role, "GET", "/v1/rules", "").await;
    assert_eq!(status, 200, "{body}");
    serde_json::from_str(&body).unwrap()
}

fn trigger(name: &str, rule: &Json) -> Json {
    json!({ "op": "set_trigger", "collection": "items", "name": name, "rule": rule })
}

fn schedule(name: &str, rule: &Json) -> Json {
    json!({ "op": "set_schedule", "name": name, "rule": rule })
}

fn role(name: &str, rule: &Json, expected: &Json) -> Json {
    json!({ "op": "set_role", "name": name, "rule": rule, "expected": expected })
}

fn count(server: &Server) -> usize {
    server.db.query("items", &QueryOptions::default()).unwrap().rows.len()
}

#[tokio::test(flavor = "multi_thread")]
async fn one_entry_changes_and_the_others_stay() {
    let server = Server::start().await;
    let save = async |change: Json| {
        let (status, answer) = write(&server, Role::Admin, &change, false).await;
        assert_eq!(status, 200, "{change}: {answer}");
    };
    let one = |name: &str, rule: &str| json!({ "collection": "items", "name": name, "rule": rule });
    // Two people at the same time do not lose the change of the other one.
    let (first, second) = (json!(TRIGGER), json!("on delete do delete items where id = 8"));
    tokio::join!(save(trigger("a", &first)), save(trigger("b", &second)));
    save(trigger("c", &first)).await;
    save(trigger("b", &first)).await;
    let mut shown = rules(&server, Role::Read).await["triggers"].clone();
    assert_eq!(shown[2], one("c", TRIGGER));
    shown.as_array_mut().unwrap().sort_by_key(|entry| entry["name"].to_string());
    assert_eq!(shown, json!([one("a", TRIGGER), one("b", TRIGGER), one("c", TRIGGER)]));
    for name in ["a", "b"] {
        save(trigger(name, &Json::Null)).await;
    }
    let shown = rules(&server, Role::Admin).await;
    assert_eq!(shown["triggers"], json!([one("c", TRIGGER)]));

    for name in ["one", "two"] {
        save(schedule(name, &json!(EVERY))).await;
        save(role(name, &json!("read items"), &Json::Null)).await;
    }
    save(schedule("one", &Json::Null)).await;
    save(role("one", &Json::Null, &json!("read items"))).await;
    save(role("two", &json!("write items"), &json!("read items"))).await;
    let shown = rules(&server, Role::Admin).await;
    let list = shown["schedules"].as_array().unwrap();
    assert_eq!((list.len(), &list[0]["name"], &list[0]["rule"]), (1, &json!("two"), &json!(EVERY)));
    assert!(list[0]["next"].is_string() && list[0]["last"].is_null(), "{shown}");
    let two = json!([{ "name": "two", "rule": "write items", "error": null }]);
    assert_eq!(shown["roles"], two);

    save(json!({ "op": "run_schedule", "name": "two" })).await;
    assert_eq!(count(&server), 1);
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mistake_changes_nothing() {
    let server = Server::start().await;
    for change in [trigger("a", &json!(TRIGGER)), schedule("a", &json!(EVERY))] {
        assert_eq!(write(&server, Role::Admin, &change, false).await.0, 200);
    }
    assert_eq!(
        write(&server, Role::Admin, &role("a", &json!("read items"), &Json::Null), false).await.0,
        200
    );
    let before = rules(&server, Role::Admin).await;
    for (change, reason) in [
        // Only a clear null removes.
        (json!({ "op": "set_trigger", "collection": "items", "name": "a" }), "rule"),
        (json!({ "op": "set_schedule", "name": "a" }), "rule"),
        (json!({ "op": "set_role", "name": "a", "expected": "read items" }), "rule"),
        (json!({ "op": "set_role", "name": "a", "rule": "write items" }), "expected"),
        (role("a", &json!(""), &json!("read items")), ""),
        // Somebody changed the role after the client read it.
        (role("a", &json!("write items"), &json!("read others")), "another rule now"),
        (role("a", &json!("write items"), &Json::Null), "another rule now"),
        (role("a", &Json::Null, &json!("write items")), "another rule now"),
        (role("b", &json!("read items"), &json!("read items")), "another rule now"),
        (trigger("b", &Json::Null), "has no trigger 'b'"),
        (schedule("b", &Json::Null), "no scheduled action 'b'"),
        (role("b", &Json::Null, &Json::Null), "no role 'b'"),
        (json!({ "op": "run_schedule", "name": "b" }), "'b'"),
        (trigger("b", &json!("on insert do delete nothing where id = 1")), "nothing"),
        (role("b", &json!("read nothing"), &Json::Null), "nothing"),
    ] {
        let (status, answer) = write(&server, Role::Admin, &change, false).await;
        assert!((400..500).contains(&status), "{change}: {answer}");
        assert!(answer["error"]["message"].as_str().unwrap().contains(reason), "{answer}");
    }
    let two = r#"{"changes": [{"op": "set_role", "name": "a", "expected": "read items", "rule": "read items", "rule": null}]}"#;
    assert_eq!(server.send(Role::Admin, "POST", "/v1/write", two).await.0, 400);
    let run = json!({ "op": "run_schedule", "name": "a" });
    let body = json!({ "changes": [run, run] }).to_string();
    let (status, body) = server.send(Role::Admin, "POST", "/v1/write", &body).await;
    assert!(status == 400 && body.contains("the only change"), "{body}");
    assert_eq!(count(&server), 0);
    assert_eq!(rules(&server, Role::Admin).await, before);
    server.stop().await;
}

/// The rules run later with the rights of the database, so only the owner saves them.
#[tokio::test(flavor = "multi_thread")]
async fn only_an_admin_saves_a_rule_and_a_role_learns_nothing() {
    let server = Server::start().await;
    let every = json!("every day at 09:00 do insert items { name: \"secret run\" }");
    assert_eq!(write(&server, Role::Admin, &schedule("a", &every), false).await.0, 200);
    assert_eq!(write(&server, Role::Admin, &trigger("a", &json!(TRIGGER)), false).await.0, 200);
    let all = role("all", &json!("write items"), &Json::Null);
    assert_eq!(write(&server, Role::Admin, &all, false).await.0, 200);
    let run = json!({ "op": "run_schedule", "name": "a" });
    let changes = [
        trigger("b", &json!(TRIGGER)),
        schedule("b", &json!(EVERY)),
        trigger("a", &Json::Null),
        schedule("a", &Json::Null),
        role("b", &json!("read items"), &Json::Null),
        role("all", &Json::Null, &json!("write items")),
        run,
    ];
    for (i, change) in changes.iter().enumerate() {
        for is_dry in [false, true] {
            assert_eq!(write(&server, Role::Read, change, is_dry).await.0, 403, "{change}");
            let expected = if is_dry && i < 4 { 200 } else { 403 };
            let (status, answer) = write(&server, Role::Write, change, is_dry).await;
            assert_eq!(status, expected, "{change} {is_dry}: {answer}");
        }
        for of in [Role::Write, Role::Admin] {
            let args = json!({ "changes": [change] });
            let call = rpc("tools/call", &json!({ "name": "write", "arguments": args }));
            let (_, body) = server.send(of, "POST", "/mcp", &call).await;
            assert!(body.contains("is not for agents"), "{body}");
        }
    }
    let tried = write(&server, Role::Write, &schedule("b", &json!(EVERY)), true).await.1;
    assert!(tried.to_string().contains("run"), "a dry run shows what the action does: {tried}");
    assert!(rules(&server, Role::Write).await.get("roles").is_none());
    assert!(rules(&server, Role::Write).await["schedules"][0]["rule"] == every);

    for of in [Role::Write, Role::Admin] {
        let call = rpc("tools/call", &json!({ "name": "rules", "arguments": {} }));
        let (_, body) = server.send(of, "POST", "/mcp", &call).await;
        assert!(!body.contains("secret run"), "{body}");
    }
    let path = server.dir.join("shop.lobster");
    let token = users::add_app(&path, "anna", Role::Write, Some("all"), Some(1)).unwrap();
    let head = format!("Authorization: Bearer {token}\r\n");
    let limited = exchange(server.connect().await, request("GET", "/v1/rules", &head, "")).await;
    assert!(limited.0 == 403 && !limited.1.contains("secret run"), "{limited:?}");
    // The answer is the same for a name that is there and one that is not.
    let mut answers = Vec::new();
    for change in
        changes.iter().chain([&role("?", &json!("?"), &Json::Null), &trigger("?", &json!("?"))])
    {
        let body = json!({ "changes": [change], "dry_run": true }).to_string();
        let request = request("POST", "/v1/write", &head, &body);
        answers.push(exchange(server.connect().await, request).await);
    }
    assert_eq!(answers[0].0, 403, "{answers:?}");
    assert!(answers.iter().all(|answer| *answer == answers[0]), "{answers:?}");
    assert_eq!(count(&server), 0);
    server.stop().await;
}
