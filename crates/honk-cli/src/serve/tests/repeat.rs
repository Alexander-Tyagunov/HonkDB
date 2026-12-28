//! Writes that a client sends more than one time with the same key.

use super::contract::whole;
use super::*;

const KEY: &str = "Zm9yIGEgdGVzdCBvbmx5XzE";
const REPLAYED: &str = "honk-replayed: yes";

struct Answer {
    status: u16,
    is_replay: bool,
    body: String,
}

/// Sends a write with a key and a secret.
async fn write(server: &Server, secret: &str, key: &str, path: &str, body: &str) -> Answer {
    let sign = server.sign(secret, "POST", path, body).await;
    let head = format!("Authorization: Bearer {secret}\r\nIdempotency-Key: {key}\r\n{sign}");
    let (head, body) = whole(server, request("POST", path, &head, body)).await;
    let status = head[9..12].parse().unwrap();
    Answer { status, is_replay: head.contains(REPLAYED), body }
}

fn orders(rule: &str) -> String {
    json!({ "changes": [{ "op": "set_roles", "roles": [{ "name": "own", "rule": rule }] }] })
        .to_string()
}

/// Adds a collection with owners, and returns the secret of a client with a role.
async fn add_orders(server: &Server) -> String {
    let changes = json!({ "changes": [{ "op": "create_collection", "collection": "orders",
        "fields": [
            { "name": "owner", "type": "string" },
            { "name": "status", "type": "choice [open, paid]", "default": "open" }] }] });
    let (status, body) = server.send(Role::Admin, "POST", "/v1/write", &changes.to_string()).await;
    assert_eq!(status, 200, "{body}");
    let roles = orders("write orders where owner = me()");
    assert_eq!(server.send(Role::Admin, "POST", "/v1/write", &roles).await.0, 200);
    let path = server.dir.join("shop.honk");
    users::add_app(&path, "anna", Role::Write, Some("own"), Some(1)).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_write_that_arrives_many_times_at_once_runs_once() {
    let server = Server::start().await;
    let secret = &server.tokens[1];
    for (round, path) in ["/v1/write", "/v1/load"].into_iter().enumerate() {
        let body = if round == 0 {
            insert("a").to_string()
        } else {
            format!("{{}}\n{}\n", insert("a")["changes"][0])
        };
        // A key belongs to one address, so each round needs another one.
        let key = format!("{KEY}{round}");
        let one = async || write(&server, secret, &key, path, &body).await;
        let all = tokio::join!(one(), one(), one(), one(), one(), one());
        let all = [all.0, all.1, all.2, all.3, all.4, all.5];
        for answer in &all {
            assert_eq!((answer.status, &answer.body), (200, &all[0].body));
        }
        assert_eq!(all.iter().filter(|answer| !answer.is_replay).count(), 1);
        assert_eq!(server.count(), (round + 1).to_string());
    }
    server.stop().await;
}

/// The clock of the computer jumps, and no time passes.
#[tokio::test(flavor = "multi_thread")]
async fn a_jump_of_the_clock_ends_a_key_only_after_a_new_start() {
    const DAY: u64 = 24 * 60 * 60;
    let mut server = Server::start().await;
    let secret = server.tokens[1].clone();
    let body = insert("a").to_string();
    let load = format!("{{}}\n{}\n", insert("a")["changes"][0]);
    // A key belongs to one address.
    let keys = [KEY, "Zm9yIGEgdGVzdCBvbmx5X2w"];
    let both = async |server: &Server| {
        let one = write(server, &secret, keys[0], "/v1/write", &body).await;
        let two = write(server, &secret, keys[1], "/v1/load", &load).await;
        assert_eq!((one.status, two.status), (200, 200), "{} {}", one.body, two.body);
        assert_eq!(one.is_replay, two.is_replay);
        one.is_replay
    };
    assert!(!both(&server).await);
    let mut count = 2;
    for (i, seconds) in [10 * 60, 6 * DAY, 8 * DAY].into_iter().enumerate() {
        server.clock.set_ahead(Duration::from_secs(seconds));
        // A new key removes the old ones of the same client.
        let new = format!("bmV3LWtleS1mb3ItYS10ZXN0{i}");
        assert!(!write(&server, &secret, &new, "/v1/write", &body).await.is_replay);
        count += 1;
        assert!(both(&server).await, "{seconds} s");
        assert_eq!(server.count(), count.to_string());
    }

    // The new server cannot know how long ago a write was, so 7 days by the clock end its key.
    server.clock.set_ahead(Duration::ZERO);
    server = server.restart().await;
    server.clock.set_ahead(Duration::from_secs(6 * DAY));
    assert!(both(&server).await);
    server.clock.set_ahead(Duration::from_secs(8 * DAY));
    assert!(!both(&server).await);
    assert_eq!(server.count(), (count + 2).to_string());
    // From now on, the keys are new ones.
    assert!(both(&server).await);
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_belongs_to_a_token_and_a_request() {
    let server = Server::start().await;
    let [_, secret, other] = &server.tokens;
    let body = insert("a").to_string();
    let first = write(&server, secret, KEY, "/v1/write", &body).await;
    assert!(first.status == 200 && !first.is_replay, "{}", first.body);

    // Another request: other bytes, or another address.
    let changed = write(&server, secret, KEY, "/v1/write", &insert("b").to_string()).await;
    assert_eq!(changed.status, 409);
    assert!(changed.body.contains("key_reused") && !changed.is_replay, "{}", changed.body);
    let load = format!("{{}}\n{}\n", insert("a")["changes"][0]);
    assert_eq!(write(&server, secret, KEY, "/v1/load", &load).await.status, 409);
    assert_eq!(server.count(), "1");

    // For another token, the key does not exist.
    let own = write(&server, other, KEY, "/v1/write", &body).await;
    assert!(own.status == 200 && !own.is_replay, "{}", own.body);
    assert_eq!(server.count(), "2");
    let again = write(&server, secret, KEY, "/v1/write", &body).await;
    assert!(again.is_replay && again.body == first.body, "{}", again.body);
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_saved_write_uses_its_key() {
    let server = Server::start().await;
    let secret = &server.tokens[1];
    let mut dry = insert("a");
    dry["dry_run"] = true.into();
    let tried = write(&server, secret, KEY, "/v1/write", &dry.to_string()).await;
    assert!(tried.status == 200 && tried.body.contains("\"dry_run\":true"), "{}", tried.body);
    let load = format!("{{\"dry_run\": true}}\n{}\n", dry["changes"][0]);
    assert_eq!(write(&server, secret, KEY, "/v1/load", &load).await.status, 200);
    let wrong = json!({ "changes": [{ "op": "insert", "collection": "items", "record": {} }] });
    assert_eq!(write(&server, secret, KEY, "/v1/write", &wrong.to_string()).await.status, 422);
    let saved = write(&server, secret, KEY, "/v1/write", &insert("a").to_string()).await;
    assert!(saved.status == 200 && !saved.is_replay, "{}", saved.body);
    // A dry run does not look for the key.
    let tried = write(&server, secret, KEY, "/v1/write", &dry.to_string()).await;
    assert!(tried.status == 200 && !tried.is_replay, "{}", tried.body);
    assert_eq!(server.count(), "1");
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_with_fewer_rights_gets_no_old_answer() {
    let server = Server::start().await;
    let secret = add_orders(&server).await;
    let changes = json!({ "changes": [
        { "op": "insert", "collection": "orders", "record": { "owner": "anna" } }] });
    let body = changes.to_string();
    let first = write(&server, &secret, KEY, "/v1/write", &body).await;
    assert!(first.status == 200 && first.body.contains("\"defaults\""), "{}", first.body);
    // The repeated answer has the id, but no value of the record.
    let again = write(&server, &secret, KEY, "/v1/write", &body).await;
    let short = r#"{"committed":true,"inserted_ids":["1"],"defaults_complete":false}"#;
    assert!(again.is_replay && again.body == short, "{}", again.body);

    let new = "bmV3LWtleS1mb3ItYS10ZXN0";
    for rule in ["read orders", "read items"] {
        let roles = orders(rule);
        assert_eq!(server.send(Role::Admin, "POST", "/v1/write", &roles).await.0, 200);
        // The client learns that its write is saved, but gets nothing of the answer.
        let old = write(&server, &secret, KEY, "/v1/write", &body).await;
        assert!(old.status == 409 && !old.is_replay, "{rule}: {}", old.body);
        assert!(old.body.contains("saved_answer_unavailable"), "{rule}: {}", old.body);
        assert!(!old.body.contains("orders") && !old.body.contains("inserted"), "{}", old.body);
        let other = write(&server, &secret, KEY, "/v1/write", &body.replace("anna", "bob")).await;
        assert!(other.status == 409 && other.body.contains("key_reused"), "{}", other.body);
        // A new write has the usual error.
        let fresh = write(&server, &secret, new, "/v1/write", &body).await;
        assert!(fresh.status >= 400 && !fresh.body.contains("saved_answer"), "{}", fresh.body);
    }
    // A client that cannot read the record any more does not get its id. It is the same when the
    // record is gone.
    let hidden = short.replace("[\"1\"]", "[\"0\"]");
    let roles = orders("write orders where status = \"paid\"");
    assert_eq!(server.send(Role::Admin, "POST", "/v1/write", &roles).await.0, 200);
    let old = write(&server, &secret, KEY, "/v1/write", &body).await;
    assert!(old.is_replay && old.body == hidden, "{}", old.body);
    // With its right back, the client gets the answer again.
    let roles = orders("write orders where owner = me()");
    assert_eq!(server.send(Role::Admin, "POST", "/v1/write", &roles).await.0, 200);
    assert_eq!(write(&server, &secret, KEY, "/v1/write", &body).await.body, short);
    let delete = json!({ "changes": [{ "op": "delete", "collection": "orders", "id": "1" }] });
    assert_eq!(server.send(Role::Admin, "POST", "/v1/write", &delete.to_string()).await.0, 200);
    assert_eq!(write(&server, &secret, KEY, "/v1/write", &body).await.body, hidden);
    // Without the token, nobody gets it.
    let path = server.dir.join("shop.honk");
    users::run(users::Command::Remove { at: users::At::file(path), name: "anna".into() }).unwrap();
    assert_eq!(write(&server, &secret, KEY, "/v1/write", &body).await.status, 401);
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repeated_comparison_does_not_look_at_the_record() {
    let server = Server::start().await;
    let secret = &server.tokens[1];
    assert_eq!(server.insert(Role::Write, "a").await.0, 200);
    let changes = json!({ "changes": [{ "op": "update", "collection": "items", "id": "1",
        "expected": { "name": "a" }, "record": { "name": "b" } }] });
    let body = changes.to_string();
    assert!(!write(&server, secret, KEY, "/v1/write", &body).await.is_replay);
    // The name is `b` now, so a new write would be refused.
    let fresh = write(&server, secret, "YW5vdGhlci1rZXktZm9yLWl0", "/v1/write", &body).await;
    assert_eq!(fresh.status, 409);
    let again = write(&server, secret, KEY, "/v1/write", &body).await;
    assert!(again.status == 200 && again.is_replay, "{}", again.body);
    // The same is true when the record is gone.
    let delete = json!({ "changes": [{ "op": "delete", "collection": "items", "id": "1" }] });
    assert_eq!(server.send(Role::Write, "POST", "/v1/write", &delete.to_string()).await.0, 200);
    assert!(write(&server, secret, KEY, "/v1/write", &body).await.is_replay);
    server.stop().await;
}

/// A repeated write has the old names. The answer belongs to the collection and not to its name.
#[tokio::test(flavor = "multi_thread")]
async fn a_repeat_after_a_rename_gets_its_answer() {
    let server = Server::start().await;
    let secret = add_orders(&server).await;
    let insert = json!({ "op": "insert", "collection": "orders", "record": { "owner": "anna" } });
    let body = json!({ "changes": [insert] }).to_string();
    let load = format!("{{}}\n{insert}\n");
    let keys = [KEY, "Zm9yIGEgdGVzdCBvbmx5X2w"];
    assert_eq!(write(&server, &secret, keys[0], "/v1/write", &body).await.status, 200);
    assert_eq!(write(&server, &secret, keys[1], "/v1/load", &load).await.status, 200);
    let both = async || {
        let one = write(&server, &secret, keys[0], "/v1/write", &body).await;
        (one, write(&server, &secret, keys[1], "/v1/load", &load).await)
    };
    let admin = async |changes: Json| {
        let body = json!({ "changes": changes }).to_string();
        let (status, body) = server.send(Role::Admin, "POST", "/v1/write", &body).await;
        assert_eq!(status, 200, "{body}");
    };
    admin(json!([
        { "op": "rename_collection", "collection": "orders", "to": "bills" },
        { "op": "rename_field", "collection": "bills", "field": "owner", "to": "person" },
    ]))
    .await;
    let (one, two) = both().await;
    assert!(one.is_replay && one.body.contains(r#""inserted_ids":["1"]"#), "{}", one.body);
    assert!(two.is_replay && two.body.contains(r#""inserted":1"#), "{}", two.body);

    // Another collection with the old name changes nothing.
    admin(json!([{ "op": "create_collection", "collection": "orders",
        "fields": [{ "name": "a", "type": "int" }], "reuse_names": ["orders"] }]))
    .await;
    let (one, two) = both().await;
    assert!(one.is_replay && two.is_replay, "{} {}", one.body, two.body);
    let rule = "write orders; read bills";
    admin(json!([{ "op": "set_roles", "roles": [{ "name": "own", "rule": rule }] }])).await;
    let (one, two) = both().await;
    for answer in [one, two] {
        assert_eq!(answer.status, 409, "{}", answer.body);
        assert!(answer.body.contains("saved_answer_unavailable"), "{}", answer.body);
    }
    server.stop().await;
}

/// The client learns that its write is saved, or it would send the write again with another key.
#[tokio::test(flavor = "multi_thread")]
async fn a_repeat_after_the_role_is_gone_tells_that_the_write_is_saved() {
    let server = Server::start().await;
    let secret = add_orders(&server).await;
    let insert = json!({ "op": "insert", "collection": "orders", "record": { "owner": "anna" } });
    let requests = [
        (KEY, "/v1/write", json!({ "changes": [insert] }).to_string()),
        ("Zm9yIGEgdGVzdCBvbmx5X2w", "/v1/load", format!("{{}}\n{insert}\n")),
    ];
    for (key, path, body) in &requests {
        assert_eq!(write(&server, &secret, key, path, body).await.status, 200);
    }
    server.set_roles(json!([]));
    for (key, path, body) in &requests {
        let old = write(&server, &secret, key, path, body).await;
        assert!(old.status == 409 && !old.is_replay, "{path}: {}", old.body);
        assert!(old.body.contains("saved_answer_unavailable"), "{path}: {}", old.body);
        let fresh = write(&server, &secret, "bmV3LWtleS1mb3ItYS10ZXN0", path, body).await;
        let text = "the role of this client does not work";
        assert!(fresh.status == 403 && fresh.body.contains(text), "{}", fresh.body);
    }
    server.stop().await;
}

/// The bytes of the key and of the token must not be in the file.
#[tokio::test(flavor = "multi_thread")]
#[cfg_attr(windows, ignore = "Windows lets no other handle read a file that is locked")]
async fn the_file_has_only_hashes_of_a_key() {
    let server = Server::start().await;
    let secret = &server.tokens[1];
    let body = insert("a value of a record").to_string();
    assert_eq!(write(&server, secret, KEY, "/v1/write", &body).await.status, 200);
    let bytes = fs::read(server.dir.join("shop.honk")).unwrap();
    for text in [KEY, secret.as_str(), "idempotency"] {
        assert!(!bytes.windows(text.len()).any(|part| part == text.as_bytes()), "{text}");
    }
    server.stop().await;
}
