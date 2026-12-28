//! New fields in a collection, and who can use them.

use super::*;

async fn write(server: &Server, role: Role, changes: Json, dry_run: bool) -> (u16, Json) {
    let body = json!({ "changes": changes, "dry_run": dry_run }).to_string();
    let (status, answer) = server.send(role, "POST", "/v1/write", &body).await;
    (status, serde_json::from_str(&answer).unwrap())
}

fn add(name: &str) -> Json {
    json!({ "op": "add_fields", "collection": "items", "fields": [{ "name": name, "type": "string" }] })
}

fn agreed(name: &str) -> Json {
    let mut change = add(name);
    change["roles_can_use"] = json!(true);
    change
}

fn fields(server: &Server) -> usize {
    server.db.read().unwrap().catalog().collection("items").unwrap().fields.len()
}

fn roles(rule: &str) -> Json {
    json!({ "op": "set_roles", "roles": [{ "name": "secret_role", "rule": rule }] })
}

#[tokio::test(flavor = "multi_thread")]
async fn the_roles_at_the_end_of_the_request_decide() {
    let server = Server::start().await;
    // Without a role, nobody needs to say yes.
    let (status, answer) = write(&server, Role::Write, json!([add("a")]), false).await;
    assert_eq!(status, 200, "{answer}");
    let dry = write(&server, Role::Admin, json!([add("b")]), true).await.1;
    assert_eq!(dry["added_fields"][0]["visible_to_roles"], json!([]));

    // A role that comes in the same request counts, also after the new field.
    let with_role = json!([add("b"), roles("read items")]);
    let (status, answer) = write(&server, Role::Admin, with_role, false).await;
    assert_eq!((status, &answer["error"]["code"]), (409, &json!("roles_can_use")), "{answer}");
    assert_eq!(fields(&server), 2);

    // And so does one that came after the dry run.
    let set = write(&server, Role::Admin, json!([roles("read items")]), false).await;
    assert_eq!(set.0, 200, "{}", set.1);
    let (status, answer) = write(&server, Role::Admin, json!([add("b")]), false).await;
    assert_eq!(status, 409, "{answer}");
    assert!(answer.to_string().contains("secret_role"), "{answer}");
    // Another client does not see the name of the role.
    for dry_run in [true, false] {
        let (status, answer) = write(&server, Role::Write, json!([add("b")]), dry_run).await;
        assert_eq!(status, if dry_run { 200 } else { 409 }, "{answer}");
        assert!(!answer.to_string().contains("secret_role"), "{answer}");
    }
    assert_eq!(fields(&server), 2);

    // A role that goes away in the same request does not count.
    let without = json!([add("b"), { "op": "set_roles", "roles": [] }]);
    let (status, answer) = write(&server, Role::Admin, without, false).await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(fields(&server), 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_word_of_a_rule_can_be_a_name_and_no_rule_leaks() {
    let server = Server::start().await;
    let rule = "read items where name = \"secret_word\"";
    let parts = json!({ "op": "create_collection", "collection": "parts",
        "fields": [{ "name": "item", "type": "link items" }] });
    let set = write(&server, Role::Admin, json!([parts, roles(rule)]), false).await;
    assert_eq!(set.0, 200, "{}", set.1);
    let (status, answer) = write(&server, Role::Write, json!([agreed("secret_word")]), false).await;
    assert_eq!(status, 200, "{answer}");

    let trigger =
        json!({ "name": "secret_rule", "rule": "on insert do delete items where has(parts)" });
    let set = json!([{ "op": "set_triggers", "collection": "items", "triggers": [trigger] }]);
    let set = write(&server, Role::Admin, set, false).await;
    assert_eq!(set.0, 200, "{}", set.1);
    let link = json!({ "op": "add_fields", "collection": "parts",
        "fields": [{ "name": "other", "type": "link items" }] });
    let (status, answer) = write(&server, Role::Write, json!([link]), false).await;
    assert_eq!(status, 400, "{answer}");
    let text = answer.to_string();
    assert!(text.contains("a saved rule") && !text.contains("secret_rule"), "{text}");
    let (_, answer) = write(&server, Role::Admin, json!([link]), false).await;
    assert!(answer.to_string().contains("secret_rule"), "{answer}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_undo_says_that_the_new_field_stays() {
    let server = Server::start().await;
    let insert = json!({ "op": "insert", "collection": "items", "record": { "name": "x" } });
    let undo = |answer: &Json| json!([{ "op": "undo", "change": answer["change"] }]);
    let keep = json!([{ "op": "keep_history" }]);
    let (status, answer) = write(&server, Role::Admin, keep, false).await;
    assert_eq!(status, 200, "{answer}");

    let (status, only_records) = write(&server, Role::Write, json!([insert]), false).await;
    assert_eq!(status, 200, "{only_records}");
    let (status, mixed) = write(&server, Role::Write, json!([add("a"), insert]), false).await;
    assert_eq!(status, 200, "{mixed}");
    for dry_run in [true, false] {
        let (status, answer) = write(&server, Role::Write, undo(&mixed), dry_run).await;
        assert_eq!((status, &answer["schema_kept"]), (200, &json!(true)), "{answer}");
        // A dry run shows the records themselves.
        let count = (!dry_run).then(|| json!(1));
        assert_eq!(answer.get("undone_records"), count.as_ref(), "{answer}");
        let (status, answer) = write(&server, Role::Write, undo(&only_records), dry_run).await;
        assert_eq!((status, answer.get("schema_kept")), (200, None), "{answer}");
    }
    assert_eq!(fields(&server), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn two_clients_that_add_the_same_field_give_one_field() {
    let server = Server::start().await;
    let (first, second) = tokio::join!(
        write(&server, Role::Write, json!([add("a")]), false),
        write(&server, Role::Admin, json!([add("a")]), false)
    );
    let mut found = [first.0, second.0];
    found.sort_unstable();
    assert_eq!(found, [200, 400], "{} {}", first.1, second.1);
    assert_eq!(fields(&server), 2);
}

fn rename(field: &str, to: &str) -> Json {
    json!({ "op": "rename_field", "collection": "items", "field": field, "to": to })
}

#[tokio::test(flavor = "multi_thread")]
async fn two_clients_that_rename_the_same_field_give_one_name() {
    let server = Server::start().await;
    let (first, second) = tokio::join!(
        write(&server, Role::Write, json!([rename("name", "a")]), false),
        write(&server, Role::Admin, json!([rename("name", "b")]), false)
    );
    let mut found = [first.0, second.0];
    found.sort_unstable();
    assert_eq!(found, [200, 400], "{} {}", first.1, second.1);
    assert_eq!(fields(&server), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rename_shows_no_rule_to_others() {
    let server = Server::start().await;
    let rule = "read items where name = \"secret_word\"";
    let set = write(&server, Role::Admin, json!([roles(rule)]), false).await;
    assert_eq!(set.0, 200, "{}", set.1);
    for dry_run in [true, false] {
        let (status, answer) =
            write(&server, Role::Write, json!([rename("name", "title")]), dry_run).await;
        assert_eq!((status, &answer["error"]["code"]), (403, &json!("owner_only")), "{answer}");
        let text = answer.to_string();
        assert!(text.contains("a saved rule") && !text.contains("secret_"), "{text}");
    }
    let (_, answer) = write(&server, Role::Admin, json!([rename("name", "title")]), true).await;
    assert!(answer["renamed"][0]["rules"][0].to_string().contains("secret_role"), "{answer}");
    let (status, answer) =
        write(&server, Role::Admin, json!([rename("name", "title")]), false).await;
    assert_eq!(status, 200, "{answer}");

    // The time of the old name and the name of today are only for the owner.
    let old = json!([agreed("name")]);
    let (status, answer) = write(&server, Role::Write, old.clone(), false).await;
    assert_eq!((status, &answer["error"]["code"]), (409, &json!("name_retired")), "{answer}");
    assert!(!answer.to_string().contains("title"), "{answer}");
    let (_, answer) = write(&server, Role::Admin, old, false).await;
    assert!(answer.to_string().contains("title"), "{answer}");
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_owner_sees_renames_in_the_history() {
    let server = Server::start().await;
    let keep = json!([{ "op": "keep_history" }]);
    assert_eq!(write(&server, Role::Admin, keep, false).await.0, 200);
    let (status, answer) =
        write(&server, Role::Write, json!([rename("name", "title")]), false).await;
    assert_eq!(status, 200, "{answer}");
    let tool = rpc("tools/call", &json!({ "name": "history", "arguments": {} }));
    for role in [Role::Write, Role::Admin] {
        for (path, body) in [("/v1/history", "{}"), ("/mcp", tool.as_str())] {
            let (status, text) = server.send(role, "POST", path, body).await;
            assert_eq!(status, 200, "{text}");
            assert_eq!(text.contains("renamed"), role == Role::Admin, "{role:?} {path}: {text}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_owner_can_change_what_a_role_shows() {
    let server = Server::start().await;
    let computed = |expression: &str| {
        json!([{ "op": "set_computed", "collection": "items",
            "computed": [{ "name": "secret_name", "expression": expression }] }])
    };
    let set = write(&server, Role::Admin, computed("lower(name)"), false).await;
    assert_eq!(set.0, 200, "{}", set.1);
    let rule = "read items where secret_name = \"a\"";
    let set = write(&server, Role::Admin, json!([roles(rule)]), false).await;
    assert_eq!(set.0, 200, "{}", set.1);

    let none = json!([{ "op": "set_computed", "collection": "items", "computed": [] }]);
    for changes in [computed("name"), none.clone()] {
        for dry_run in [true, false] {
            let (status, answer) = write(&server, Role::Write, changes.clone(), dry_run).await;
            assert!(status >= 400, "{answer}");
            assert!(!answer.to_string().contains("secret_role"), "{answer}");
        }
    }
    let (status, answer) = write(&server, Role::Admin, computed("name"), true).await;
    assert_eq!((status, &answer["roles_changed"]), (200, &json!(["secret_role"])), "{answer}");
    let (status, answer) = write(&server, Role::Admin, computed("name"), false).await;
    assert_eq!((status, answer.get("roles_changed")), (200, None), "{answer}");
    // Without the field, the role would not work, so the owner must change the role first.
    let (status, answer) = write(&server, Role::Admin, none, false).await;
    assert!(status >= 400 && answer.to_string().contains("secret_role"), "{answer}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_uses_the_new_name_after_the_rename() {
    let server = Server::start().await;
    assert_eq!(server.insert(Role::Write, "x").await.0, 200);
    let changes = json!([
        { "op": "update", "collection": "items", "id": "1", "record": { "name": "y" } },
        rename("name", "title"),
        { "op": "rename_collection", "collection": "items", "to": "things" },
        { "op": "update", "collection": "things", "id": "1",
          "expected": { "title": "y" }, "record": { "title": "z" } },
    ]);
    // The record before the request has the new names too, so a reader can compare.
    let (status, dry) = write(&server, Role::Write, changes.clone(), true).await;
    assert_eq!(status, 200, "{dry}");
    let records = dry["records"].to_string();
    assert_eq!(dry["records"].as_array().unwrap().len(), 1, "{dry}");
    assert!(records.contains("title") && !records.contains("name"), "{records}");
    assert!(records.contains("\"x\"") && records.contains("\"z\""), "{records}");
    let (status, answer) = write(&server, Role::Write, changes, false).await;
    assert_eq!((status, answer["renamed"].as_array().unwrap().len()), (200, 2), "{answer}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_adds_a_field_with_the_same_rules() {
    let server = Server::start().await;
    let set = write(&server, Role::Admin, json!([roles("write items")]), false).await;
    assert_eq!(set.0, 200, "{}", set.1);
    let call = async |change: Json, dry_run: bool| {
        let arguments = json!({ "changes": [change], "dry_run": dry_run });
        let call = json!({ "name": "write", "arguments": arguments });
        server.send(Role::Write, "POST", "/mcp", &rpc("tools/call", &call)).await.1
    };
    let dry = call(add("a"), true).await;
    assert!(dry.contains("visible_to_roles") && !dry.contains("secret_role"), "{dry}");
    let refused = call(add("a"), false).await;
    assert!(refused.contains("roles_can_use"), "{refused}");
    assert_eq!(fields(&server), 1);
    let done = call(agreed("a"), false).await;
    assert!(done.contains("added_fields"), "{done}");
    assert_eq!(fields(&server), 2);
}
