//! Two servers with databases that differ only in data that a user cannot see.
//!
//! The user sends the same requests to both, on every path. An answer that differs would tell something
//! about the hidden data. SECURITY.md lists what a user can still learn, such as the number of records
//! from a new `id`. So both databases have the same number of them.

use super::*;
use crate::users::{Grant, Knowledge, Rights};

const QUERIES: usize = 400;

/// What the user of the first test can see.
const RULE: &str = "read customers where region = \"north\"; write orders where region = \"north\"";

struct Twins([Server; 2], [String; 2]);

impl Twins {
    /// Makes both databases. `differ` changes the second one only.
    async fn start(rights: &Rights, differ: &[Json]) -> Self {
        Self::start_with(rights, &shop(), differ).await
    }

    async fn start_with(rights: &Rights, shop: &Json, differ: &[Json]) -> Self {
        let servers = [Server::start().await, Server::start().await];
        let mut tokens = [String::new(), String::new()];
        for (number, server) in servers.iter().enumerate() {
            change(server, shop).await;
            // Something visible and something hidden in one change, also of the schema.
            let index = json!({ "op": "create_index", "collection": "orders", "field": "status" });
            let mut same = vec![update("orders", 5, &json!({ "total": 5 })), index];
            if number == 1 {
                same.extend(differ.iter().cloned());
            }
            change(server, &json!(same)).await;
            let path = server.dir.join("shop.honk");
            tokens[number] = users::add_app(&path, "anna", Role::Write, None, Some(1)).unwrap();
            users::set_rights(&path, "anna", rights.clone()).unwrap();
        }
        Self(servers, tokens)
    }

    /// Sends a request to both. Returns the status and the answer, which must be the same.
    async fn ask(&self, method: &str, path: &str, body: &str) -> (u16, String) {
        let mut answers = Vec::new();
        for (server, token) in self.0.iter().zip(&self.1) {
            let head = format!("Authorization: Bearer {token}\r\n");
            let request = request(method, path, &head, body);
            let (status, body) = exchange(server.connect().await, request).await;
            answers.push((status, plain(&body)));
        }
        assert_eq!(answers[0], answers[1], "{method} {path} {body}");
        answers.remove(0)
    }

    async fn stop(self) {
        for server in self.0 {
            server.stop().await;
        }
    }
}

async fn change(server: &Server, changes: &Json) {
    let body = json!({ "changes": changes }).to_string();
    let (status, answer) = server.send(Role::Admin, "POST", "/v1/write", &body).await;
    assert_eq!(status, 200, "{answer}");
}

/// Both servers have other clocks and other random names. The number of a change tells that others wrote
/// something, which SECURITY.md says.
fn plain(body: &str) -> String {
    let lines = body.lines().map(|line| {
        let Ok(mut json) = serde_json::from_str::<Json>(line) else { return line.to_owned() };
        clean(&mut json);
        json.to_string()
    });
    lines.collect::<Vec<_>>().join("\n")
}

fn clean(json: &mut Json) {
    match json {
        Json::Object(object) => {
            // For a user with a rule, it has a secret of the server in it. See the end of the first test.
            if object.get("caller").is_some_and(|caller| caller["database_role"].is_string()) {
                object.remove("version");
            }
            for name in ["elapsed_us", "instance", "state", "change", "time", "at"] {
                object.remove(name);
            }
            object.values_mut().for_each(clean);
        }
        Json::Array(all) => all.iter_mut().for_each(clean),
        // The answer of a tool is a text with JSON in it.
        Json::String(text) if text.starts_with('{') => *text = plain(text),
        _ => {}
    }
}

/// Each second customer and each second order is in the south, which the user cannot see.
fn shop() -> Json {
    let text = |name: &str| json!({ "name": name, "type": "string" });
    let mut all = vec![
        json!({ "op": "create_collection", "collection": "customers", "fields": [
            text("name"), text("region"), { "name": "size", "type": "int" }
        ] }),
        json!({ "op": "create_collection", "collection": "orders", "fields": [
            text("region"), text("status"), { "name": "total", "type": "int" },
            { "name": "customer", "type": "link customers" }, { "name": "scan", "type": "file" }
        ] }),
        json!({ "op": "create_collection", "collection": "hidden", "fields": [text("name")] }),
        json!({ "op": "create_index", "collection": "orders", "field": "total" }),
        json!({ "op": "create_memory" }),
        json!({ "op": "keep_history", "days": 30 }),
        json!({ "op": "set_roles", "roles": [{ "name": "north", "rule": RULE }] }),
    ];
    let region = |i: u64| if i.is_multiple_of(2) { "north" } else { "south" };
    for i in 0..20 {
        all.push(json!({ "op": "insert", "collection": "customers", "record": {
            "name": format!("customer {i}"), "region": region(i), "size": i
        } }));
    }
    for i in 0..200 {
        let status = ["new", "paid", "sent"][usize::try_from(i % 3).unwrap()];
        let scan = json!({ "name": "a.txt", "text": format!("page {i}") });
        all.push(json!({ "op": "insert", "collection": "orders", "record": {
            "region": region(i), "status": status,
            "total": i * 7 % 100, "customer": i % 20 + 1, "scan": scan
        } }));
    }
    all.push(json!({ "op": "insert", "collection": "hidden", "record": { "name": "a" } }));
    json!(all)
}

fn update(collection: &str, id: u64, record: &Json) -> Json {
    json!({ "op": "update", "collection": collection, "id": id, "record": record })
}

fn note(text: &str, about: &str) -> Json {
    json!({ "op": "remember", "topic": "base", "text": text, "about": about })
}

/// The requests for every path that a user without the right to manage can use.
fn requests() -> Vec<(&'static str, &'static str, String)> {
    let mut all: Vec<(&str, &str, String)> = Vec::new();
    for path in ["info", "describe", "schema", "rules", "views", "users", "history", "none"] {
        let path = ["/v1/", path].concat().leak();
        all.push(("GET", path, String::new()));
    }
    all.push(("GET", "/metrics", String::new()));
    for path in ["/v1/backup", "/v1/sign", "/v1/renew", "/v1/users"] {
        all.push(("POST", path, "{}".into()));
    }
    for text in ["giraffe", "customer", "orders"] {
        all.push(("POST", "/v1/recall", json!({ "text": text }).to_string()));
    }
    // A recall that starts at a record: an own one, a hidden one, and one that is not there.
    for id in ["1", "2", "9999"] {
        let place = json!({ "about": "orders", "record": id });
        let mut asked = place.clone();
        asked["text"] = "who pays for the giraffe?".into();
        asked["steps"] = true.into();
        for body in [place, asked] {
            all.push(("POST", "/v1/recall", body.to_string()));
            all.push((
                "POST",
                "/mcp",
                rpc("tools/call", &json!({ "name": "recall", "arguments": body })),
            ));
        }
    }
    all.push(("POST", "/v1/recall", json!({ "ids": ["1", "2"] }).to_string()));
    for ask in [
        json!({ "ask": "documents" }),
        json!({ "ask": "versions" }),
        json!({ "ask": "types" }),
        json!({ "ask": "settings" }),
        json!({ "ask": "pages" }),
        json!({ "ask": "find", "words": "giraffe" }),
        json!({ "ask": "outline", "document": 1 }),
    ] {
        all.push(("POST", "/v1/content", ask.to_string()));
        let call = json!({ "name": "content", "arguments": ask });
        all.push(("POST", "/mcp", rpc("tools/call", &call)));
    }
    for change in [
        json!({ "op": "add_document", "path": "new", "block": { "type": "page" } }),
        json!({ "op": "delete_block", "block": 1, "seen": 1 }),
        json!({ "op": "erase_version", "version": 1 }),
        json!({ "op": "set_settings", "name": "a", "settings": [{ "name": "a", "type": "text" }] }),
        json!({ "op": "delete_settings", "name": "a", "expected": "a" }),
        json!({ "op": "create_content" }),
        json!({ "op": "publish", "remove": [1], "expected": null }),
        json!({ "op": "insert", "collection": "content_media", "record": { "name": "a" } }),
    ] {
        for is_dry in [true, false] {
            let body = json!({ "changes": [change], "dry_run": is_dry });
            all.push(("POST", "/v1/write", body.to_string()));
        }
    }
    for body in [
        json!({}),
        json!({ "collection": "orders", "id": 2 }),
        json!({ "collection": "orders", "id": 1 }),
        json!({ "collection": "hidden", "id": 1 }),
        json!({ "collection": "memories", "id": 1 }),
    ] {
        all.push(("POST", "/v1/history", body.to_string()));
    }
    for query in ["orders | sort id", "customers | sort name desc", "hidden", "memories"] {
        all.push(("POST", "/v1/export", json!({ "query": query }).to_string()));
        all.push(("POST", "/v1/query", json!({ "query": query }).to_string()));
    }
    let pattern = json!({ "pattern": "[a-z]+", "values": ["giraffe"] });
    all.push(("POST", "/v1/pattern", pattern.to_string()));
    // An own file, a hidden one, one that is not there, and one of a hidden collection.
    for place in ["orders&id=1", "orders&id=2", "orders&id=9999", "hidden&id=1"] {
        let path = format!("/v1/file?collection={place}&field=scan").leak();
        all.push(("GET", path, String::new()));
        all.push(("PUT", path, "new text".into()));
    }
    let change = |op: &str, collection: &str, id: u64, record: Json| {
        let mut change = json!({ "op": op, "collection": collection, "id": id });
        if op != "delete" {
            change["record"] = record;
        }
        change
    };
    for id in [2, 3, 4, 9999] {
        for change in [
            change("update", "orders", id, json!({ "total": 5 })),
            change("update", "orders", id, json!({ "customer": id })),
            change("update", "customers", id, json!({ "size": 5 })),
            change("delete", "orders", id, Json::Null),
            change("delete", "customers", id, Json::Null),
            change("delete", "hidden", 1, Json::Null),
        ] {
            all.push(("POST", "/v1/write", json!({ "changes": [change] }).to_string()));
            all.push(("POST", "/v1/load", format!("{{}}\n{change}\n")));
        }
    }
    let new = json!({ "op": "insert", "collection": "orders",
        "record": { "region": "north", "status": "new", "total": 1, "customer": 1 } });
    for is_dry in [true, false] {
        let body = json!({ "changes": [new], "dry_run": is_dry });
        all.push(("POST", "/v1/write", body.to_string()));
    }
    let action = "update orders where total > 50 set status = \"old\"";
    let run = json!({ "changes": [{ "op": "run", "action": action }] });
    all.push(("POST", "/v1/write", run.to_string()));
    all.push(("POST", "/mcp", rpc("tools/list", &json!({}))));
    for (name, arguments) in [
        ("describe", json!({})),
        ("query", json!({ "query": "orders | agg n = count(), s = sum(total)" })),
        ("query", json!({ "query": "hidden" })),
        ("recall", json!({ "text": "giraffe" })),
        ("remember", json!({ "topic": "base", "text": "a giraffe", "about": "orders" })),
        ("write", json!({ "changes": [change("delete", "orders", 5, Json::Null)] })),
        ("read_file", json!({ "collection": "orders", "id": 1, "field": "scan" })),
        ("read_file", json!({ "collection": "orders", "id": 2, "field": "scan" })),
    ] {
        let call = json!({ "name": name, "arguments": arguments });
        all.push(("POST", "/mcp", rpc("tools/call", &call)));
    }
    all
}

/// Some thousand different queries come out of these parts.
fn query(number: usize) -> String {
    const FILTERS: [&str; 9] = [
        "id > 100",
        "status = \"paid\"",
        "status = \"secret\"",
        "total > 60",
        "customer.id = 4",
        "customer.region = \"south\"",
        "customer.name = \"giraffe\"",
        "id = 3",
        "region != \"north\"",
    ];
    const ENDS: [&str; 7] = [
        "agg n = count()",
        "agg s = sum(total), m = max(id), l = min(total)",
        "group status | agg n = count()",
        "group customer.name | agg n = count(), s = sum(total)",
        "sort total desc, id | take 5",
        "sort id desc | select id, status, customer.name, scan | take 9",
        "select nothing",
    ];
    let filter = FILTERS[number % FILTERS.len()];
    let other = FILTERS[number / FILTERS.len() % FILTERS.len()];
    let end = ENDS[number % ENDS.len()];
    match number % 5 {
        0 => format!("orders | where {filter} | {end}"),
        1 => format!("orders | where {filter} or {other} | {end}"),
        2 => format!("orders | where not ({filter}) and {other} | {end}"),
        3 => format!("customers | where has(orders) and id > {} | select id, name", number % 20),
        _ => format!("customers | where size > {} | agg n = count(), s = sum(size)", number % 20),
    }
}

/// Compares all answers. Returns how many requests worked.
async fn compare(twins: &Twins) -> usize {
    let mut good = 0;
    for number in 0..QUERIES {
        let body = json!({ "query": query(number) }).to_string();
        good += usize::from(twins.ask("POST", "/v1/query", &body).await.0 == 200);
    }
    for (method, path, body) in requests() {
        good += usize::from(twins.ask(method, path, &body).await.0 == 200);
    }
    good
}

#[tokio::test(flavor = "multi_thread")]
async fn a_user_with_a_rule_learns_nothing_about_hidden_data() {
    let mut differ = vec![
        json!({ "op": "insert", "collection": "hidden", "record": { "name": "giraffe" } }),
        note("a giraffe buys all", "hidden"),
        json!({ "op": "create_collection", "collection": "secret",
            "fields": [{ "name": "total", "type": "int" }] }),
        json!({ "op": "delete", "collection": "orders", "id": 2 }),
        // Only the second database has a website.
        json!({ "op": "create_content" }),
        json!({ "op": "set_type", "name": "page", "definition": { "document": true,
            "settings": [{ "name": "title", "type": "text" }], "head": { "title": "title", "lang": "en" },
            "template": [{ "value": "title" }] } }),
        json!({ "op": "add_document", "path": "index",
            "block": { "type": "page", "settings": { "title": "A giraffe" } } }),
    ];
    for id in (4..200).step_by(2) {
        differ.push(update("orders", id, &json!({ "status": "secret", "total": 99 })));
    }
    for id in (2..20).step_by(2) {
        differ.push(update("customers", id, &json!({ "name": "giraffe", "size": 1000 })));
    }
    let rights = Rights { grant: Grant::Some("north".into()), knowledge: Knowledge::None };
    let twins = Twins::start(&rights, &differ).await;
    let good = compare(&twins).await;
    assert!(good > QUERIES / 2, "{good}");

    // At a server that runs, a change of hidden data does not change the version of the schema.
    let (server, head) = (&twins.0[0], format!("Authorization: Bearer {}\r\n", twins.1[0]));
    let schema =
        async || exchange(server.connect().await, request("GET", "/v1/schema", &head, "")).await.1;
    let before = schema().await;
    let field = json!({ "name": "price", "type": "int" });
    change(server, &json!([{ "op": "add_fields", "collection": "hidden", "fields": [field] }]))
        .await;
    assert_eq!(schema().await, before);
    twins.stop().await;
}

/// The right to the notes is hidden until an admin gives it, also for a user of the complete database.
#[tokio::test(flavor = "multi_thread")]
async fn a_user_without_the_right_learns_nothing_about_the_notes() {
    let mut of_record = note("the giraffe pays", "orders");
    of_record["record"] = "1".into();
    let differ =
        [note("a giraffe buys all", "orders"), note("pay the giraffe", "customers"), of_record];
    for role in [Role::Read, Role::Write] {
        let rights = Rights { grant: Grant::All(role), knowledge: Knowledge::None };
        let twins = Twins::start(&rights, &differ).await;
        let good = compare(&twins).await;
        assert!(good > QUERIES / 2, "{good}");
        twins.stop().await;
    }
}

/// The first database has no memory at all, and the one of the second has names of its own.
#[tokio::test(flavor = "multi_thread")]
async fn a_user_without_the_right_does_not_learn_that_there_is_a_memory() {
    let mut shop = shop();
    let steps = shop.as_array_mut().unwrap();
    steps.retain(|step| step["op"] != "create_memory");
    let rename =
        |from: &str, to: &str| json!({ "op": "rename_collection", "collection": from, "to": to });
    let differ = [
        json!({ "op": "create_memory", "collection": "notebook" }),
        rename("notebook", "knowledge"),
        note("a giraffe buys all", "orders"),
    ];
    let rights = Rights { grant: Grant::All(Role::Write), knowledge: Knowledge::None };
    let twins = Twins::start_with(&rights, &shop, &differ).await;
    let write = async |change: Json| {
        let body = json!({ "changes": [change] }).to_string();
        twins.ask("POST", "/v1/write", &body).await
    };
    assert_eq!(write(json!({ "op": "undo", "change": 9 })).await.0, 400);
    for name in ["memories", "missing"] {
        write(rename(name, "other")).await;
        write(rename("hidden", "memories")).await;
        write(json!({ "op": "create_collection", "collection": "memories", "fields": [] })).await;
    }
    let good = compare(&twins).await;
    assert!(good > QUERIES / 2, "{good}");

    // SECURITY.md says it: a guess finds a name that is not free. The database stays good.
    let head = format!("Authorization: Bearer {}\r\n", twins.1[1]);
    for name in ["notebook", "knowledge"] {
        let body = json!({ "changes": [rename("customers", name)] }).to_string();
        let request = request("POST", "/v1/write", &head, &body);
        let (status, body) = exchange(twins.0[1].connect().await, request).await;
        assert!(status != 200 && body.contains("used before"), "{body}");
    }
    assert!(compare(&twins).await > QUERIES / 2);
    twins.stop().await;
}
