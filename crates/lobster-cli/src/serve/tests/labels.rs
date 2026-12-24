//! Loads with a new collection and with labels.

use super::*;

const CREATE: &str = r#"{"create": {"collection": "people", "fields": [
    {"name": "name", "type": "string"}, {"name": "boss", "type": "link people"}]}}"#;

/// The first line of a load must have no line end inside.
fn create() -> String {
    CREATE.replace('\n', " ") + "\n"
}

fn person(label: &str, boss: &str) -> String {
    let boss = json!({ "ref": boss });
    let boss = if boss["ref"] == "" { Json::Null } else { boss };
    let record = json!({ "name": label, "boss": boss });
    json!({ "op": "insert", "collection": "people", "ref": label, "record": record }).to_string()
        + "\n"
}

async fn load(server: &Server, role: Role, body: &str) -> (u16, Json) {
    let (status, answer) = server.send(role, "POST", "/v1/load", body).await;
    (status, serde_json::from_str(&answer).unwrap())
}

fn rows(server: &Server, query: &str) -> String {
    let result = server.db.query(query, &QueryOptions::default()).unwrap();
    let texts = result
        .rows
        .iter()
        .map(|row| row.iter().map(ToString::to_string).collect::<Vec<_>>().join(" "));
    texts.collect::<Vec<_>>().join(", ")
}

/// Adds a token with a role that can do what `rule` says.
async fn limited(server: &Server, rule: &str) -> String {
    let roles =
        json!({ "changes": [{ "op": "set_roles", "roles": [{ "name": "own", "rule": rule }] }] });
    let (status, body) = server.send(Role::Admin, "POST", "/v1/write", &roles.to_string()).await;
    assert_eq!(status, 200, "{body}");
    let path = server.dir.join("shop.lobster");
    let secret = token::add(&path, "anna", Role::Write, Some("own"), Some(1)).unwrap();
    format!("Authorization: Bearer {secret}\r\n")
}

async fn send(server: &Server, head: &str, body: &str) -> (u16, String) {
    exchange(server.connect().await, request("POST", "/v1/load", head, body)).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_load_makes_a_collection_and_links_its_records() {
    let server = Server::start().await;
    let body = create() + &person("ada", "") + &person("bo", "ada") + &person("cy", "bo");
    // A dry run has no labels in its answer, and leaves nothing.
    let dry = body.replacen("{\"create\"", "{\"dry_run\": true, \"create\"", 1);
    let (status, answer) = load(&server, Role::Write, &dry).await;
    assert_eq!(status, 200, "{answer}");
    let want =
        json!({ "committed": false, "inserted": 3, "updated": 0, "deleted": 0, "dry_run": true });
    assert_eq!(answer, want);
    assert!(server.db.read().unwrap().catalog().collection("people").is_err());

    let (status, answer) = load(&server, Role::Write, &body).await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["refs"], json!({ "ada": "1", "bo": "2", "cy": "3" }));
    assert_eq!(rows(&server, "people | select name, boss.name"), "ada null, bo ada, cy bo");

    // The same name again. The old collection stays as it is.
    let (status, answer) = load(&server, Role::Write, &body).await;
    assert_eq!((status, &answer["error"]["position"]), (400, &json!(1)), "{answer}");
    assert_eq!(rows(&server, "people | agg n = count()"), "3");

    // An update can use a label too. Without labels, there is no `refs`.
    let update =
        r#"{"op":"update","collection":"people","id":"1","record":{"boss":{"ref":"dee"}}}"#;
    let (status, answer) =
        load(&server, Role::Write, &format!("{{}}\n{}{update}\n", person("dee", ""))).await;
    assert_eq!((status, &answer["refs"]), (200, &json!({ "dee": "4" })), "{answer}");
    assert_eq!(rows(&server, "people | where id = 1 | select boss.name"), "dee");
    let (_, answer) = load(
        &server,
        Role::Write,
        &format!("{{}}\n{update}\n").replace("{\"ref\":\"dee\"}", "null"),
    )
    .await;
    assert_eq!((&answer["updated"], answer.get("refs")), (&json!(1), None), "{answer}");
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_first_line_makes_nothing() {
    let server = Server::start().await;
    let cases = [
        (CREATE.replace("\"fields\"", "\"other\": 1, \"fields\""), "invalid_request"),
        (CREATE.replace("\"boss\", ", "\"boss\", \"size\": 1, "), "invalid_request"),
        (CREATE.replace("link people", "link nobody"), "unknown_name"),
        (format!("{{\"reason\": \"{}\"}}", "x".repeat(1 << 20)), "request_too_large"),
    ];
    for (head, code) in cases {
        let body = head.replace('\n', " ") + "\n" + &person("ada", "");
        let (_, answer) = load(&server, Role::Write, &body).await;
        assert_eq!(answer["error"]["code"], code, "{answer}");
        assert_eq!(answer["error"]["position"], 1, "{answer}");
    }
    assert!(server.db.read().unwrap().catalog().collection("people").is_err());
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_with_a_role_cannot_make_a_collection() {
    let server = Server::start().await;
    let head = limited(&server, "write items").await;
    // A new name, one that exists, and a wrong definition: the same answer.
    let names = [CREATE.into(), CREATE.replace("people\", \"fields", "items\", \"fields")];
    let [new, old] = names.map(|text: String| text.replace('\n', " ") + "\n");
    let wrong = new.replace("\"fields\"", "\"other\": 1, \"fields\"");
    let first = send(&server, &head, &new).await;
    assert!(first.0 == 403 && first.1.contains("not_allowed"), "{first:?}");
    for body in [old, wrong] {
        assert_eq!(send(&server, &head, &body).await, first);
    }
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_label_that_cannot_be_used_stops_the_load() {
    let server = Server::start().await;
    assert_eq!(load(&server, Role::Write, &create()).await.0, 200);
    let item = r#"{"op":"insert","collection":"items","ref":"it","record":{"name":"a"}}"#;
    let with_id = person("ada", "").replace("{\"boss\"", "{\"id\":\"9\",\"boss\"");
    let with_id = with_id.replace("{\"name\"", "{\"id\":\"9\",\"name\"");
    let cases = [
        // No line has it, a later line has it, and the record itself.
        (person("ada", "none"), 2),
        (person("ada", "bo") + &person("bo", ""), 2),
        (person("ada", "ada"), 2),
        // The record is in another collection.
        (format!("{item}\n{}", person("ada", "it")), 3),
        (person("ada", "") + &person("ada", ""), 3),
        (person("a b", ""), 2),
        (person(&"x".repeat(65), ""), 2),
        (with_id, 2),
    ];
    let mut texts = Vec::new();
    for (lines, position) in cases {
        let (status, answer) = load(&server, Role::Write, &format!("{{}}\n{lines}")).await;
        let error = &answer["error"];
        assert_eq!((status, &error["code"]), (400, &json!("invalid_input")), "{lines} {answer}");
        assert_eq!(error["position"], position, "{lines} {answer}");
        let text = answer.to_string();
        assert!(
            !["ada", "none", "it\"", "a b", "xxx"].iter().any(|word| text.contains(word)),
            "{text}"
        );
        texts.push(error["message"].as_str().unwrap().replace("change 3", "change 2"));
    }
    // They do not tell why a label has no record.
    assert!(texts[..4].iter().all(|text| *text == texts[0]), "{texts:?}");
    assert_eq!(rows(&server, "people | agg n = count()"), "0");
    assert_eq!(server.count(), "0");
    // Another request does not know labels.
    let write = json!({ "changes": [serde_json::from_str::<Json>(&person("ada", "")).unwrap()] });
    assert_eq!(server.send(Role::Write, "POST", "/v1/write", &write.to_string()).await.0, 400);
    server.stop().await;
}

/// The engine finds such links at the end. The error has the line, and never an id.
#[tokio::test(flavor = "multi_thread")]
async fn a_late_error_about_a_link_has_a_line_and_no_id() {
    let server = Server::start().await;
    let first = create() + &person("ada", "").repeat(1) + &person("bo", "ada");
    assert_eq!(load(&server, Role::Write, &first).await.0, 200);
    let plain = |boss: u64| {
        json!({ "op": "insert", "collection": "people", "record": { "name": "x", "boss": boss.to_string() } })
            .to_string()
            + "\n"
    };
    let delete = r#"{"op":"delete","collection":"people","id":"1"}"#;
    let cases =
        [(person("cy", "") + &plain(7777) + &person("dee", ""), 3), (person("cy", "") + delete, 3)];
    for role in [Role::Write, Role::Admin] {
        for (lines, position) in &cases {
            let (status, answer) = load(&server, role, &format!("{{}}\n{lines}")).await;
            let error = &answer["error"];
            assert_eq!((status, &error["code"]), (409, &json!("broken_link")), "{answer}");
            assert_eq!(error["position"], *position, "{answer}");
            assert!(!answer.to_string().contains("7777"), "{answer}");
            assert!(error["hint"].is_null(), "{answer}");
        }
    }

    // A trigger deletes the record of a label, so the label has no record.
    let rule = "on insert when new.name = \"gone\" do delete people where id = new.id";
    let trigger = json!({ "changes": [{ "op": "set_triggers", "collection": "people",
        "triggers": [{ "name": "remove", "rule": rule }] }] });
    let (status, body) = server.send(Role::Admin, "POST", "/v1/write", &trigger.to_string()).await;
    assert_eq!(status, 200, "{body}");
    let lines = person("gone", "") + &person("cy", "") + &person("dee", "gone");
    let late = load(&server, Role::Write, &format!("{{}}\n{lines}")).await;
    let lines = person("cy", "") + &person("eve", "") + &person("dee", "none");
    let missing = load(&server, Role::Write, &format!("{{}}\n{lines}")).await;
    assert_eq!(late, missing);
    assert_eq!((late.0, &late.1["error"]["position"]), (400, &json!(4)), "{}", late.1);
    // Nobody links to it, so the load is correct. A record that is gone has no id in the answer.
    let (status, answer) =
        load(&server, Role::Write, &format!("{{}}\n{}", person("gone", ""))).await;
    assert_eq!((status, &answer["refs"]), (200, &json!({})), "{answer}");

    // A trigger writes the broken link. No line has it, so the error has no line.
    let rule =
        "on insert when new.name = \"lost\" do update people where id = new.id set boss = 7777";
    let trigger = json!({ "changes": [{ "op": "set_triggers", "collection": "people",
        "triggers": [{ "name": "link", "rule": rule }] }] });
    let (status, body) = server.send(Role::Admin, "POST", "/v1/write", &trigger.to_string()).await;
    assert_eq!(status, 200, "{body}");
    for lines in [person("lost", ""), person("cy", "") + &person("lost", "cy")] {
        let (status, answer) = load(&server, Role::Write, &format!("{{}}\n{lines}")).await;
        let error = &answer["error"];
        assert_eq!((status, &error["code"]), (409, &json!("broken_link")), "{answer}");
        assert!(error.get("position").is_none(), "{answer}");
        assert!(!answer.to_string().contains("7777"), "{answer}");
    }
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_with_a_role_uses_labels_but_no_guessed_id() {
    let server = Server::start().await;
    let first = create() + &person("bob", "").repeat(1) + &person("bo", "bob");
    assert_eq!(load(&server, Role::Write, &first).await.0, 200);
    let head = limited(&server, "write people where name = me() or name = \"x\"").await;
    let mine = |label: &str, boss: &Json| {
        let record = json!({ "name": "anna", "boss": boss });
        json!({ "op": "insert", "collection": "people", "ref": label, "record": record })
            .to_string()
            + "\n"
    };
    let body = format!("{{}}\n{}{}", mine("t1", &Json::Null), mine("t2", &json!({ "ref": "t1" })));
    let (status, answer) = send(&server, &head, &body).await;
    assert_eq!(status, 200, "{answer}");
    let want =
        r#"{"committed":true,"inserted":2,"updated":0,"deleted":0,"refs":{"t1":"3","t2":"4"}}"#;
    assert_eq!(answer, want);

    // The next record gets the id 5. A correct guess, a wrong one and a hidden record look the same,
    // also in a line that has a label for another field.
    let mut answers = Vec::new();
    for guess in ["5", "6", "99", "1"] {
        for dry_run in [false, true] {
            let lines = mine("t1", &Json::Null) + &mine("t2", &json!(guess));
            let body = format!("{{\"dry_run\": {dry_run}}}\n{lines}");
            answers.push(send(&server, &head, &body).await);
        }
    }
    assert!(answers.iter().all(|answer| *answer == answers[0]), "{answers:?}");
    assert!(answers[0].0 == 409 && answers[0].1.contains("\"position\":3"), "{answers:?}");
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repeated_load_has_no_labels() {
    let server = Server::start().await;
    let head = server.login(Role::Write) + "Idempotency-Key: bG9hZC13aXRoLWxhYmVscw\r\n";
    let body = create() + &person("ada", "") + &person("bo", "ada");
    let (status, first) = send(&server, &head, &body).await;
    assert!(status == 200 && first.contains("\"refs\":{"), "{first}");
    let (status, again) = send(&server, &head, &body).await;
    let again: Json = serde_json::from_str(&again).unwrap();
    assert_eq!((status, &again["committed"], &again["inserted"]), (200, &json!(true), &json!(2)));
    assert_eq!((&again["refs_complete"], again.get("refs")), (&json!(false), None), "{again}");
    assert_eq!(rows(&server, "people | agg n = count()"), "2");
    server.stop().await;
}

/// The memory for a long answer comes before the write, so a busy server saves nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_load_without_memory_for_its_answer_saves_nothing() {
    use crate::serve::limits::Kind;

    let limits = Arc::new(Limits::new(256 << 20));
    let user = limits.user("a", true);
    // One token can take at least one answer of the most labels.
    let most = 256 + 100_000 * (64 + 25);
    assert!(limits.take_bytes(&user, Kind::Responses, most).await.is_some());

    let server = Server::start().await;
    let label = |i: usize| format!("{i:0>64}");
    let lines: String = (0..2000).map(|i| person(&label(i), "")).collect();
    let (status, answer) = load(&server, Role::Write, &(create() + &lines)).await;
    assert_eq!((status, answer["refs"].as_object().unwrap().len()), (200, 2000));
    assert_eq!(answer["refs"][label(1999)], "2000");
    server.stop().await;
}
