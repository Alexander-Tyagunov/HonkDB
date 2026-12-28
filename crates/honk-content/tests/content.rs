//! Single promises of the website content: limits, rights, power cuts, damaged files, and what an
//! agent reads.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]
#![allow(clippy::needless_pass_by_value, reason = "json! makes a value")]

use honk_content::{
    Ask, BLOCKS, Batch, DOCUMENTS, FILES, MAX_BLOCKS, MAX_LEVELS, Operation, answer, check,
    create_in,
};
use honk_core::{Access, Database, File, QueryOptions, Result, Role, Value};
use serde_json::{Value as Json, json};

#[path = "../../test_dir.rs"]
mod test_dir;

#[allow(unreachable_pub, reason = "the journal needs this module")]
mod common {
    use super::test_dir::TestDir;

    pub struct TestDb(TestDir);

    impl TestDb {
        pub fn new(name: &str) -> Self {
            Self(TestDir::new(name))
        }

        pub fn path(&self, name: &str) -> std::path::PathBuf {
            self.0.join(name)
        }
    }
}
use common::TestDb;

#[path = "../../honk-core/tests/common/journal.rs"]
mod journal;

/// Runs one request, and saves it when all of it works.
fn write_as(db: &Database, access: Option<&Access>, operations: &[Json]) -> Result<Vec<Json>> {
    let mut writer = db.write()?;
    if let Some(access) = access {
        writer.limit_to(access)?;
    }
    let mut batch = Batch::new("test", false);
    let mut out = Vec::new();
    for operation in operations {
        let operation: Operation = serde_json::from_value(operation.clone()).unwrap();
        out.push(batch.run(&mut writer, &operation)?);
    }
    writer.commit()?;
    Ok(out)
}

fn write(db: &Database, operation: Json) -> Result<Json> {
    write_as(db, None, &[operation]).map(|mut all| all.remove(0))
}

fn ask_as(db: &Database, access: Option<&Access>, ask: Json) -> Result<Json> {
    let ask: Ask = serde_json::from_value(ask).unwrap();
    answer(&db.read_as(access)?, &ask, 40_000, &QueryOptions::default())
}

fn ask(db: &Database, question: Json) -> Result<Json> {
    ask_as(db, None, question)
}

/// The only page of an answer.
fn live_page(db: &Database, path: &str) -> Json {
    ask(db, json!({ "ask": "pages", "path": path })).unwrap()["pages"][0].clone()
}

/// Publishes documents as a person does: first a dry run.
fn publish(db: &Database, access: Option<&Access>, documents: &[u64]) -> Result<Json> {
    let live = ask(db, json!({ "ask": "versions" }))?["live"].clone();
    let mut change = json!({ "op": "publish", "documents": documents, "expected": live });
    let mut writer = db.write()?;
    if let Some(access) = access {
        writer.limit_to(access)?;
    }
    let operation: Operation = serde_json::from_value(change.clone()).unwrap();
    let dry = Batch::new("test", true).run(&mut writer, &operation)?;
    drop(writer);
    change["sha256"] = dry["sha256"].clone();
    write_as(db, access, &[change]).map(|mut all| all.remove(0))
}

fn start(db: &Database) {
    create_in(db).unwrap();
    let types = json!({
        "page": { "document": true, "slots": [{ "name": "main" }],
            "settings": [{ "name": "title", "type": "text" }],
            "head": { "title": "title", "lang": "en" }, "template": [{ "slot": "main" }] },
        "part": { "document": true, "slots": [{ "name": "main" }], "template": [{ "slot": "main" }] },
        "box": { "slots": [{ "name": "in" }],
            "template": [{ "tag": "div", "children": [{ "slot": "in" }] }] },
        "show": { "settings": [{ "name": "document", "type": "document" }],
            "template": [{ "document": "document" }] },
        "text": { "help": "A paragraph.", "settings": [
                { "name": "text", "type": "text", "required": true },
                { "name": "picture", "type": "media" },
                { "name": "note", "type": "text", "private": true }],
            "template": [{ "tag": "p", "children": [{ "value": "text" }] },
                { "tag": "img", "attributes": { "src": { "value": "picture" } } }] },
    });
    for (name, definition) in types.as_object().unwrap() {
        write(db, json!({ "op": "set_type", "name": name, "definition": definition })).unwrap();
    }
}

fn new(name: &str) -> (TestDb, Database) {
    let dir = TestDb::new(name);
    let db = Database::create_with_history(dir.path("a.honk")).unwrap();
    start(&db);
    (dir, db)
}

fn text(text: &str) -> Json {
    json!({ "type": "text", "settings": { "text": text } })
}

/// A document with a block in `main`. Returns the ids of the document and the blocks.
fn add(db: &Database, path: &str, kind: &str, blocks: Json) -> (u64, Vec<u64>) {
    let block = json!({ "type": kind, "slots": { "main": blocks } });
    let done = write(db, json!({ "op": "add_document", "path": path, "block": block })).unwrap();
    let ids = done["blocks"].as_array().unwrap().iter().map(|id| id.as_u64().unwrap()).collect();
    (done["document"].as_u64().unwrap(), ids)
}

#[track_caller]
fn fails<T: std::fmt::Debug>(result: Result<T>, part: &str) {
    let error = result.unwrap_err().to_string();
    assert!(error.contains(part), "{error}");
}

#[test]
fn many_blocks_at_one_place_keep_their_order_and_nobody_has_to_read_again() {
    let (_dir, db) = new("content-ranks");
    let (document, ids) = add(&db, "a", "page", json!([text("first"), text("last")]));
    let revision =
        ask(&db, json!({ "ask": "outline", "document": document })).unwrap()["revision"].clone();
    // The distance between two ranks is used up after 32 times.
    for i in 0..100 {
        let blocks = [text(&format!("{i}"))];
        write(&db, json!({ "op": "add_blocks", "at": { "after": ids[1] }, "blocks": blocks }))
            .unwrap();
    }
    let draft = ask(&db, json!({ "ask": "draft", "document": document })).unwrap();
    let texts: Vec<_> = draft["blocks"].as_array().unwrap()[1..]
        .iter()
        .map(|block| block["settings"]["text"].as_str().unwrap().to_owned())
        .collect();
    let middle = (0..100).rev().map(|i| i.to_string());
    let all: Vec<_> =
        ["first".to_owned()].into_iter().chain(middle).chain(["last".to_owned()]).collect();
    assert_eq!(texts, all);
    // The last block got new ranks and did not change for a client.
    let change = json!({ "op": "set_block", "block": ids[2], "seen": revision, "settings": { "text": "x" } });
    write(&db, change.clone()).unwrap();
    fails(write(&db, change), "changed after revision");
    check(&db.read().unwrap()).unwrap();
}

#[test]
fn a_document_has_limits_for_its_levels_and_blocks() {
    let (_dir, db) = new("content-limits");
    let deep = |levels: usize| {
        (0..levels).fold(
            json!({ "type": "box" }),
            |inner, _| json!({ "type": "box", "slots": { "in": [inner] } }),
        )
    };
    // The page and the blocks in it.
    let (_, ids) = add(&db, "a", "page", json!([deep(MAX_LEVELS - 2)]));
    assert_eq!(ids.len(), MAX_LEVELS);
    let below = |id: u64| json!({ "op": "add_blocks", "at": { "into": id, "slot": "in" }, "blocks": [{ "type": "box" }] });
    fails(write(&db, below(ids[MAX_LEVELS - 1])), "at most 64 levels");
    let block = json!({ "type": "page", "slots": { "main": [deep(MAX_LEVELS - 1)] } });
    fails(
        write(&db, json!({ "op": "add_document", "path": "b", "block": block })),
        "at most 64 levels",
    );
    // A move counts the levels of all blocks in it.
    let (_, other) = add(&db, "c", "page", json!([deep(40), deep(30)]));
    let change = json!({ "op": "move_block", "block": other[1], "seen": 9, "at": { "into": other[41 + 30], "slot": "in" } });
    fails(write(&db, change), "at most 64 levels");

    let many = |count: usize| -> Json { (0..count).map(|_| json!({ "type": "box" })).collect() };
    let (_, ids) = add(&db, "many", "page", many(MAX_BLOCKS - 1));
    let more = |id: u64, slot: &str| json!({ "op": "add_blocks", "at": { "into": id, "slot": slot }, "blocks": many(1) });
    fails(write(&db, more(ids[0], "main")), "at most 10000 blocks");
    let outline = ask(&db, json!({ "ask": "outline", "path": "many" })).unwrap();
    assert_eq!(
        (outline["block_count"].as_u64(), outline["left_out"].as_u64()),
        (Some(10_000), Some(9_800))
    );
    check(&db.read().unwrap()).unwrap();
}

#[test]
fn documents_that_show_each_other_cannot_make_a_huge_page() {
    let (_dir, db) = new("content-expansion");
    let mut all = Vec::new();
    let mut last = add(&db, "p0", "part", json!([text("x")])).0;
    all.push(last);
    for i in 1..=20 {
        let show = json!({ "type": "show", "settings": { "document": last } });
        last = add(&db, &format!("p{i}"), "part", json!([show, show])).0;
        all.push(last);
    }
    // Two times as many for each level: the thirteenth has more than 10,000 blocks.
    fails(publish(&db, None, &all), "10000 blocks");
    fails(ask(&db, json!({ "ask": "preview", "document": last })), "10000 blocks");
    publish(&db, None, &all[..=10]).unwrap();
    // A circle.
    let show = json!([{ "type": "show", "settings": { "document": all[10] } }]);
    write(&db, json!({ "op": "add_blocks", "at": { "into": 1, "slot": "main" }, "blocks": show }))
        .unwrap();
    fails(publish(&db, None, &all[..=10]), "in a circle");
    fails(ask(&db, json!({ "ask": "preview", "document": all[3] })), "in a circle");
}

#[test]
fn a_preview_is_what_the_publish_makes() {
    let (_dir, db) = new("content-preview");
    let png = Value::File(Box::new(File::new("a.png", None, png("Berlin")).unwrap()));
    let mut writer = db.write().unwrap();
    let id = writer.insert(FILES, None, &[Value::Null, png, Value::Str("A <cat>".into())]).unwrap();
    writer.commit().unwrap();
    let block =
        json!({ "type": "text", "settings": { "text": "a & b", "picture": id, "note": "secret" } });
    let (footer, _) = add(&db, "footer", "part", json!([text("foot")]));
    let show = json!({ "type": "show", "settings": { "document": footer } });
    let (page, ids) = add(&db, "index", "page", json!([block, show]));
    let preview = ask(&db, json!({ "ask": "preview", "document": page })).unwrap();
    fails(publish(&db, None, &[page]), "is not on the site");
    publish(&db, None, &[page, footer]).unwrap();
    let live = live_page(&db, "index");
    assert_eq!(live["html"], preview["html"]);
    let html = live["html"].as_str().unwrap();
    assert!(
        html.contains("<p>a &amp; b</p>")
            && html.contains("A &lt;cat&gt;")
            && html.contains("foot")
    );
    assert!(!live.to_string().contains("secret") && !preview.to_string().contains("secret"));
    // The preview says which record has the picture.
    let address = preview["media"].as_object().unwrap().keys().next().unwrap().clone();
    assert!(html.contains(&address) && preview["media"][&address] == id);

    // A later change is only in the draft, and the comparison shows it.
    let change =
        json!({ "op": "set_block", "block": ids[1], "seen": 9, "settings": { "text": "new" } });
    write(&db, change).unwrap();
    assert_eq!(live_page(&db, "index")["html"], live["html"]);
    let changes = ask(&db, json!({ "ask": "changes", "document": page })).unwrap();
    assert_eq!(changes["changed"], json!([ids[1]]));
    let id = ids[1].to_string();
    assert_eq!(changes["settings"][&id], json!({ "text": { "before": "a & b", "now": "new" } }));
}

/// A picture with a text of a camera.
fn png(secret: &str) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    for (name, body) in [
        (b"IHDR", &[0, 0, 0, 4, 0, 0, 0, 3, 8, 6, 0, 0, 0][..]),
        (b"tEXt", secret.as_bytes()),
        (b"IDAT", b"pixels"),
        (b"IEND", b""),
    ] {
        out.extend(u32::try_from(body.len()).unwrap().to_be_bytes());
        out.extend(name);
        out.extend(body);
        out.extend([0; 4]);
    }
    out
}

#[test]
fn an_erased_version_is_gone_also_from_the_history() {
    let (_dir, db) = new("content-erase");
    let (page, ids) = add(&db, "index", "page", json!([text("a wrong price")]));
    let first = publish(&db, None, &[page]).unwrap()["version"].clone();
    fails(
        write(&db, json!({ "op": "erase_version", "version": first })),
        "visitors see this version",
    );
    let change =
        json!({ "op": "set_block", "block": ids[1], "seen": 9, "settings": { "text": "good" } });
    write(&db, change).unwrap();
    publish(&db, None, &[page]).unwrap();
    let bodies = |time: &str| {
        let text = format!("content_published {time} | where body != null | select body");
        format!("{:?}", db.query(&text, &QueryOptions::default()).unwrap().rows)
    };
    assert!(bodies("").contains("a wrong price"));
    write(&db, json!({ "op": "erase_version", "version": first })).unwrap();
    assert!(!bodies("").contains("a wrong price"));
    // The changes before the erase are still in the log, without these records.
    let snapshot = db.read().unwrap();
    let last = snapshot.changes(None, 1).unwrap()[0].number;
    let mut found = 0;
    for change in 1..=last {
        let text = format!("content_published as of change {change} | select body");
        if let Ok(rows) = db.query(&text, &QueryOptions::default()) {
            found += rows.rows.len();
            assert!(!format!("{:?}", rows.rows).contains("a wrong price"));
        }
    }
    assert!(found > 0);
    check(&db.read().unwrap()).unwrap();
}

#[test]
fn each_role_can_do_only_its_part() {
    let (_dir, db) = new("content-roles");
    let role = |name: &str, rule: &str| Role { name: name.into(), rule: rule.into() };
    let drafts = "content_documents, content_blocks";
    let public =
        "content_published, content_facts, content_public_media, content_versions, content_site";
    let mut writer = db.write().unwrap();
    writer
        .set_roles(vec![
            role("editor", &format!("read content_types, {public}; write {drafts}, content_media")),
            role(
                "publisher",
                &format!("read content_types, {drafts}, content_media; write {public}"),
            ),
            role(
                "designer",
                &format!("read {public}; write content_types, {drafts}, content_media"),
            ),
            role("program", &format!("read {public}")),
            role("part", &format!("read content_types; write {drafts} where revision < 5")),
        ])
        .unwrap();
    writer.commit().unwrap();
    let access = |role: &str| Access { role: role.into(), user: "u".into() };
    let (page, ids) = add(&db, "index", "page", json!([text("x")]));
    let new_type = json!({ "op": "set_type", "name": "new", "definition": {} });
    let edit = |text: &str| json!({ "op": "set_block", "block": ids[1], "seen": 99, "settings": { "text": text } });
    let outline = json!({ "ask": "outline", "document": page });
    let live = json!({ "ask": "pages", "path": "index" });
    let can = |role: &str| {
        let access = access(role);
        let publish = publish(&db, Some(&access), &[page]).is_ok();
        [
            write_as(&db, Some(&access), &[edit(role)]).is_ok(),
            write_as(&db, Some(&access), std::slice::from_ref(&new_type)).is_ok(),
            publish,
            ask_as(&db, Some(&access), outline.clone()).is_ok(),
            ask_as(&db, Some(&access), live.clone()).is_ok(),
        ]
    };
    assert_eq!(can("publisher"), [false, false, true, true, true]);
    assert_eq!(can("editor"), [true, false, false, true, true]);
    assert_eq!(can("designer"), [true, true, false, true, true]);
    assert_eq!(can("program"), [false, false, false, false, true]);
    assert_eq!(can("part"), [false; 5]);
}

#[test]
fn a_power_cut_leaves_the_old_or_the_new_version() {
    let live = |db: &Database| {
        let site = db.read().unwrap();
        check(&site).unwrap();
        let page = live_page(db, "index");
        page["html"].as_str().unwrap().contains("new")
    };
    journal::crash(
        "content-power",
        |db| {
            start(db);
            let (page, ids) = add(db, "index", "page", json!([text("old")]));
            publish(db, None, &[page]).unwrap();
            let change = json!({ "op": "set_block", "block": ids[1], "seen": 9, "settings": { "text": "new" } });
            write(db, change).unwrap();
        },
        |db| drop(publish(db, None, &[1]).unwrap()),
        live,
    );
}

/// Somebody changed the file with another program. All reads and writes must end with an error.
#[test]
fn a_damaged_tree_gives_an_error() {
    let field = |name: &str| {
        ["document", "parent", "slot", "rank"].iter().position(|f| *f == name).unwrap()
    };
    let damages: [(&str, u64, Value<'static>); 5] = [
        ("parent", 2, Value::Int(3)),
        ("parent", 1, Value::Int(3)),
        ("parent", 2, Value::Null),
        ("document", 3, Value::Int(2)),
        ("slot", 3, Value::Str("other".into())),
    ];
    for (i, (name, block, value)) in damages.into_iter().enumerate() {
        let (_dir, db) = new("content-damaged");
        let inner = json!({ "type": "box", "slots": { "in": [{ "type": "box" }] } });
        let (page, ids) = add(&db, "a", "page", json!([inner]));
        add(&db, "b", "page", json!([]));
        assert_eq!(ids, [1, 2, 3]);
        let mut writer = db.write().unwrap();
        writer.write_content(BLOCKS, |w| w.update(BLOCKS, block, &[(field(name), value)])).unwrap();
        writer.commit().unwrap();
        fails(check(&db.read().unwrap()).map(drop), "");
        for question in ["outline", "draft", "preview", "changes"] {
            let _ = ask(&db, json!({ "ask": question, "document": page }));
        }
        // The last two are only in the complete check: a block that is not in the document any more, and
        // the name of a slot.
        assert!(publish(&db, None, &[page]).is_err() || i >= 3, "{i}");
        for block in 1..=3 {
            let _ = ask(&db, json!({ "ask": "block", "block": block }));
            let at = json!({ "into": 3, "slot": "in" });
            let _ = write(&db, json!({ "op": "move_block", "block": block, "seen": 9, "at": at }));
            let _ = write(&db, json!({ "op": "delete_block", "block": block, "seen": 9 }));
        }
    }
    // A document without its first block.
    let (_dir, db) = new("content-damaged");
    add(&db, "a", "page", json!([]));
    let mut writer = db.write().unwrap();
    writer
        .write_content(DOCUMENTS, |w| {
            w.insert(DOCUMENTS, None, &[Value::Str("c".into()), Value::Int(1), Value::Int(0)])
        })
        .unwrap();
    writer.commit().unwrap();
    fails(check(&db.read().unwrap()).map(drop), "needs one first block");
}

#[test]
fn an_agent_finds_a_block_and_reads_only_what_it_needs() {
    let (_dir, db) = new("content-reads");
    let inner = json!({ "type": "box", "slots": { "in": [text("Opening HOURS on Sunday"), text("Prices")] } });
    let (document, ids) = add(&db, "about/us", "page", json!([inner]));
    let outline = ask(&db, json!({ "ask": "outline", "path": "about/us" })).unwrap();
    assert_eq!(
        outline["outline"],
        "1 page\n  2 main: box\n    3 in: text \"Opening HOURS on Sunday\"\n    4 in: text \"Prices\"\n"
    );
    let found = ask(&db, json!({ "ask": "find", "words": "sunday hours" })).unwrap();
    assert_eq!(
        found["blocks"],
        json!([{ "block": 3, "type": "text", "document": document, "path": "about/us", "revision": 1,
            "inside": ["1 page", "2 box"], "text": "Opening HOURS on Sunday" }])
    );
    let block = ask(&db, json!({ "ask": "block", "block": ids[3] })).unwrap();
    assert_eq!((&block["previous"], &block["following"]), (&json!(3), &Json::Null));
    assert_eq!(block["settings"], json!({ "text": "Prices" }));
    let types = ask(&db, json!({ "ask": "types", "names": ["text"], "schema": true })).unwrap();
    assert_eq!(types["types"][0]["schema"]["required"], json!(["text"]));

    // An error says what is possible.
    let wrong = |settings: Json| {
        write(&db, json!({ "op": "set_block", "block": 3, "seen": 1, "settings": settings }))
    };
    fails(wrong(json!({ "txet": "x" })), "did you mean 'text'");
    fails(wrong(json!({ "text": 5 })), "write it as a text in quotes");
    fails(wrong(json!({ "text": null })), "'text' needs a value");

    // A long list has parts.
    for i in 0..30 {
        add(&db, &format!("p/{i:02}"), "page", json!([text("many")]));
    }
    let mut after = 0;
    let mut count = 0;
    loop {
        let part =
            ask(&db, json!({ "ask": "find", "words": "many", "type": "text", "after": after }))
                .unwrap();
        count += part["blocks"].as_array().unwrap().len();
        let Some(next) = part["next"]["after"].as_u64() else { break };
        after = next;
    }
    assert_eq!(count, 30);
    let list = ask(&db, json!({ "ask": "documents", "prefix": "p/", "after": "p/27" })).unwrap();
    assert_eq!(list["documents"].as_array().unwrap().len(), 2);
}
