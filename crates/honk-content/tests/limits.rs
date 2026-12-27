//! Small requests that would need much memory or much time: each one ends with an error, and fast.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use honk_content::{Ask, Batch, Operation, answer, check, create_in};
use honk_core::{Database, ErrorCode, QueryOptions, Result};
use serde_json::{Value as Json, json};

#[path = "../../test_dir.rs"]
mod test_dir;
use test_dir::TestDir;

fn run(db: &Database, operations: &[Json], is_dry: bool) -> Result<Vec<Json>> {
    let mut writer = db.write()?;
    let mut batch = Batch::new("test", is_dry);
    let mut out = Vec::new();
    for operation in operations {
        let operation: Operation = serde_json::from_value(operation.clone()).unwrap();
        out.push(batch.run(&mut writer, &operation)?);
    }
    if !is_dry {
        writer.commit()?;
    }
    Ok(out)
}

fn ask_with(db: &Database, ask: &Json, options: &QueryOptions) -> Result<Json> {
    let ask: Ask = serde_json::from_value(ask.clone()).unwrap();
    answer(&db.read()?, &ask, 16 << 20, options)
}

fn new(name: &str) -> (TestDir, Database) {
    let dir = TestDir::new(name);
    let db = Database::create_with_history(dir.join("a.honk")).unwrap();
    create_in(&db).unwrap();
    (dir, db)
}

fn fails<T: std::fmt::Debug>(result: Result<T>, part: &str) {
    let error = format!("{:?}", result.unwrap_err());
    assert!(error.contains(part), "{error}");
}

fn set_type(name: &str, definition: &Json) -> Json {
    json!({ "op": "set_type", "name": name, "definition": definition })
}

/// A page with this number of blocks of the type `x`.
fn site(x: &Json, count: usize) -> Vec<Json> {
    let page = json!({ "document": true, "slots": [{ "name": "main" }], "template": [{ "slot": "main" }] });
    let blocks = vec![json!({ "type": "x" }); count];
    vec![
        set_type("page", &page),
        set_type("x", x),
        json!({ "op": "add_document", "path": "a", "block": { "type": "page", "slots": { "main": blocks } } }),
    ]
}

const PUBLISH: &str = r#"{"op":"publish","documents":[1],"expected":null}"#;

#[test]
fn a_small_request_cannot_need_much_memory_or_time() {
    let publish: Json = serde_json::from_str(PUBLISH).unwrap();
    let list = |count: usize| {
        json!({ "name": "l", "type": "list", "items": [{ "name": "a", "type": "number" }],
            "default": vec![json!({ "a": 1 }); count] })
    };
    // Each block gets a copy of the default.
    let large = json!({ "settings": [list(1000)], "template": ["x"] });
    // Nodes that write nothing, for each item of a list.
    let nothing = vec![json!({ "if": "item.a", "is": 2 }); 1900];
    let slow = json!({ "settings": [list(5)], "template": [{ "each": "l", "children": nothing }] });
    // Attributes with one long text.
    let long = json!({ "settings": [{ "name": "t", "type": "text", "max": 50_000, "default": "x".repeat(30_000) }],
        "template": [{ "tag": "p", "attributes": { "title": vec![json!({ "value": "t" }); 1900] } }] });
    // Many empty slots over many blocks.
    let slots: Vec<_> = (0..20).map(|i| format!("s{i}")).collect();
    let names: Vec<_> = slots.iter().map(|name| json!({ "name": name })).collect();
    let loops: Vec<_> = (0..900).map(|i| json!({ "each_block": slots[i % 20] })).collect();
    let wide = json!({ "slots": names, "template": loops });
    for (name, kind, count, part) in [
        ("limit-memory", large, 5000, "the values of the page need more than 16 MB"),
        ("limit-time", slow, 3000, "need more than 2000000 steps"),
        ("limit-text", long, 1, "more than 4 MB"),
        ("limit-slots", wide, 1, "need more than 2000000 steps"),
    ] {
        let (_dir, db) = new(name);
        let mut all = site(&kind, count);
        if name == "limit-slots" {
            let inside = vec![json!({ "type": "x" }); 5000];
            all[2]["block"]["slots"]["main"][0]["slots"] = json!({ "s0": inside });
        }
        let start = Instant::now();
        fails(run(&db, &[&all[..], std::slice::from_ref(&publish)].concat(), true), part);
        run(&db, &all, false).unwrap();
        let options = QueryOptions::default();
        fails(ask_with(&db, &json!({ "ask": "preview", "document": 1 }), &options), part);
        // It takes less than a second without the checks of a debug build.
        assert!(start.elapsed() < Duration::from_secs(60), "{name}: {:?}", start.elapsed());
        check(&db.read().unwrap()).unwrap();
    }
}

/// Many documents on one page count together, and each of them alone is small.
#[test]
fn the_documents_of_a_page_have_one_limit() {
    let (_dir, db) = new("limit-shown");
    let part = json!({ "document": true, "template": ["x"],
        "settings": [{ "name": "t", "type": "text", "max": 50_000, "default": "x".repeat(50_000) }] });
    let page = json!({ "document": true, "settings": [{ "name": "l", "type": "list",
            "items": [{ "name": "d", "type": "document" }] }],
        "template": [{ "each": "l", "children": [{ "document": "item.d" }] }] });
    let mut all = vec![set_type("part", &part), set_type("page", &page)];
    let add =
        |path: String, block: Json| json!({ "op": "add_document", "path": path, "block": block });
    all.extend((1..=400).map(|i| add(format!("p{i}"), json!({ "type": "part" }))));
    let shown = |count: u64| (1..=count).map(|id| json!({ "d": id })).collect::<Json>();
    all.push(add("few".into(), json!({ "type": "page", "settings": { "l": shown(300) } })));
    all.push(add("many".into(), json!({ "type": "page", "settings": { "l": shown(400) } })));
    run(&db, &all, false).unwrap();
    let options = QueryOptions::default();
    let few = ask_with(&db, &json!({ "ask": "preview", "document": 401 }), &options).unwrap();
    assert_eq!(few["html"], "x".repeat(300));
    let error = "the values of the page need more";
    fails(ask_with(&db, &json!({ "ask": "preview", "document": 402 }), &options), error);
    let publish = |last: u64| {
        let ids: Vec<u64> = (1..=400).chain([last]).collect();
        run(&db, &[json!({ "op": "publish", "documents": ids, "expected": null })], true)
    };
    publish(401).unwrap();
    fails(publish(402), error);
}

/// The size of a draft is a sum that each change corrects. `check` counts it again.
#[test]
fn a_draft_has_a_limit_and_can_always_become_smaller() {
    let (_dir, db) = new("limit-draft");
    let x = json!({ "settings": [{ "name": "t", "type": "data" }] });
    let all = site(&x, 1);
    run(&db, &all, false).unwrap();
    // The shortest JSON for much memory: 7 bytes, and about 600 in the memory.
    let data = |count: usize| json!({ "t": vec![json!({ "a": 0 }); count] });
    let set = |id: u64, count| json!({ "op": "set_block", "block": id, "seen": 99, "settings": data(count) });
    let error = "the values of the document need more than 16 MB";
    fails(run(&db, &[set(2, 40_000)], false), error);
    run(&db, &[set(2, 20_000)], false).unwrap();
    let more = |count| json!({ "op": "add_blocks", "at": { "after": 2 }, "blocks": [{ "type": "x", "settings": data(count) }] });
    fails(run(&db, &[more(10_000)], false), error);
    // The same in one request, where the first change makes room for the second one.
    run(&db, &[set(2, 1), more(20_000)], false).unwrap();
    check(&db.read().unwrap()).unwrap();
    fails(run(&db, &[set(2, 20_000)], false), error);
    run(&db, &[json!({ "op": "delete_block", "block": 3, "seen": 99 }), set(2, 20_000)], false)
        .unwrap();
    check(&db.read().unwrap()).unwrap();
}

#[test]
fn a_read_stops_when_its_time_is_over_or_nobody_waits() {
    let (_dir, db) = new("limit-stop");
    let list = json!({ "name": "l", "type": "list", "items": [{ "name": "a", "type": "number" }],
        "default": vec![json!({ "a": 1 }); 10] });
    let x = json!({ "settings": [list], "template": [{ "each": "l", "children": ["x"] }] });
    run(&db, &site(&x, 5000), false).unwrap();
    let stopped =
        QueryOptions { cancel: Some(Arc::new(AtomicBool::new(true))), ..QueryOptions::default() };
    let late = QueryOptions { timeout: Some(Duration::from_millis(1)), ..QueryOptions::default() };
    for ask in [
        json!({ "ask": "preview", "document": 1 }),
        json!({ "ask": "changes", "document": 1 }),
        json!({ "ask": "outline", "document": 1 }),
        json!({ "ask": "drafts" }),
    ] {
        for (options, code) in [(&stopped, ErrorCode::Canceled), (&late, ErrorCode::QueryTimeout)] {
            let honk_core::Error::Input(error) = ask_with(&db, &ask, options).unwrap_err() else {
                panic!("{ask}");
            };
            assert_eq!(error.code, code, "{ask}");
        }
    }
    let mut writer = db.write().unwrap();
    writer.stop_when(&[Arc::new(AtomicBool::new(true))]);
    let publish: Operation = serde_json::from_str(PUBLISH).unwrap();
    fails(Batch::new("test", true).run(&mut writer, &publish), "stopped");
}
