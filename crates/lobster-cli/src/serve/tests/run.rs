//! The operation `run`: one line of LobsterQuery that changes many records.

use super::*;

const ALL: &str = "update items where true set name = \"new\"";

async fn run(server: &Server, role: Role, action: &str, is_dry: bool) -> (u16, Json) {
    let change = json!({ "op": "run", "action": action });
    let body = json!({ "changes": [change], "dry_run": is_dry, "reason": "a test" });
    let (status, body) = server.send(role, "POST", "/v1/write", &body.to_string()).await;
    (status, serde_json::from_str(&body).unwrap())
}

fn names(server: &Server) -> Vec<String> {
    let result = server.db.query("items | sort id | select name", &QueryOptions::default());
    result.unwrap().rows.iter().map(|row| row[0].to_string()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_changes_records_and_the_history_has_who_and_why() {
    let server = Server::start().await;
    let keep = json!({ "changes": [{ "op": "keep_history" }] }).to_string();
    assert_eq!(server.send(Role::Admin, "POST", "/v1/write", &keep).await.0, 200);
    for name in ["a", "b"] {
        assert_eq!(server.insert(Role::Write, name).await.0, 200);
    }
    assert_eq!(run(&server, Role::Read, ALL, false).await.0, 403);
    let (status, tried) = run(&server, Role::Write, ALL, true).await;
    assert_eq!((status, &tried["ran"][0]["writes"]), (200, &json!(2)), "{tried}");
    assert_eq!(tried["records"].as_array().unwrap().len(), 2, "{tried}");
    assert_eq!(names(&server), ["a", "b"]);

    let (status, saved) = run(&server, Role::Write, ALL, false).await;
    let ran = json!([{ "writes": 2, "changed": { "items": ["1", "2"] } }]);
    assert_eq!((status, &saved["ran"]), (200, &ran), "{saved}");
    assert_eq!(names(&server), ["new", "new"]);
    let history = server.db.read().unwrap().changes(None, 1).unwrap();
    let last = &history[0];
    assert_eq!((last.by.as_deref(), last.reason.as_deref()), (Some("Write"), Some("a test")));

    let several = "insert items { name: \"c\" }; delete items where id = 1";
    assert_eq!(run(&server, Role::Admin, several, false).await.0, 200);
    assert_eq!(names(&server), ["new", "c"]);
    let undo = json!({ "changes": [{ "op": "undo", "change": last.number + 1 }] }).to_string();
    assert_eq!(server.send(Role::Write, "POST", "/v1/write", &undo).await.0, 200);
    assert_eq!(names(&server), ["new", "new"]);
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_has_limits_and_is_alone() {
    let server = Server::start().await;
    assert_eq!(server.insert(Role::Write, "a").await.0, 200);
    let error = async |action: &str| {
        let (status, body) = run(&server, Role::Admin, action, false).await;
        assert!((400..500).contains(&status), "{action:.80}: {body}");
        body["error"]["message"].as_str().unwrap().to_owned()
    };
    let long = format!("{ALL}{}", " ".repeat(4000));
    assert!(error(&long).await.contains("too long"));
    let many = vec!["delete items where id = 9"; 21].join("; ");
    assert!(error(&many).await.contains("at most 20 actions"));
    error("items | take 1").await;
    let wrong = run(&server, Role::Write, "delete items where nam = 1", false).await.1;
    assert_eq!(wrong["error"]["start"], json!(19), "{wrong}");

    let change = json!({ "op": "run", "action": ALL });
    let insert = json!({ "op": "insert", "collection": "items", "record": { "name": "b" } });
    for changes in [json!([change, change]), json!([insert, change]), json!([change, insert])] {
        let body = json!({ "changes": changes }).to_string();
        let (status, body) = server.send(Role::Admin, "POST", "/v1/write", &body).await;
        assert!(status == 400 && body.contains("the only change"), "{body}");
    }
    let body = format!("{{}}\n{change}\n");
    assert_eq!(server.send(Role::Admin, "POST", "/v1/load", &body).await.0, 400);

    // The memory has its own operations.
    let memory = json!({ "changes": [{ "op": "create_memory" }] }).to_string();
    assert_eq!(server.send(Role::Admin, "POST", "/v1/write", &memory).await.0, 200);
    assert!(error("delete memories where true").await.contains("cannot write to memories"));

    let mut writer = server.db.write().unwrap();
    for _ in 0..100_000 {
        writer.insert("items", None, &[Value::Str("x".into())]).unwrap();
    }
    writer.commit().unwrap();
    error(ALL).await;
    assert_eq!(names(&server)[0], "a");
    server.stop().await;
}

/// The answer is the same for a good and for a wrong action, so it tells nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_role_and_an_agent_cannot_run() {
    let server = Server::start().await;
    assert_eq!(server.insert(Role::Write, "a").await.0, 200);
    let roles = json!([{ "name": "all", "rule": "write items" }]);
    let body = json!({ "changes": [{ "op": "set_roles", "roles": roles }] }).to_string();
    assert_eq!(server.send(Role::Admin, "POST", "/v1/write", &body).await.0, 200);
    let path = server.dir.join("shop.lobster");
    let token = users::add_app(&path, "anna", Role::Write, Some("all"), Some(1)).unwrap();
    let mut answers = Vec::new();
    for action in [ALL, "delete secrets where true", "?"] {
        let body = json!({ "changes": [{ "op": "run", "action": action }] }).to_string();
        let head = format!("Authorization: Bearer {token}\r\n");
        let request = request("POST", "/v1/write", &head, &body);
        answers.push(exchange(server.connect().await, request).await);
    }
    assert_eq!(answers[0].0, 403, "{answers:?}");
    assert!(answers.iter().all(|answer| *answer == answers[0]), "{answers:?}");

    for role in [Role::Write, Role::Admin] {
        for action in [ALL, "?"] {
            let args = json!({ "changes": [{ "op": "run", "action": action }] });
            let call = rpc("tools/call", &json!({ "name": "write", "arguments": args }));
            let (_, body) = server.send(role, "POST", "/mcp", &call).await;
            assert!(body.contains("run is not for agents"), "{body}");
        }
    }
    assert_eq!(names(&server), ["a"]);
    server.stop().await;
}
