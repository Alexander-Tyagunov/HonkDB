//! Files in use, pages that leave the site, new documents that link to each other.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]
#![allow(clippy::needless_pass_by_value, reason = "json! makes a value")]

use common::run::{ask, code, publish, run, run_as};
use honk_content::{Batch, FILES, Operation, USES, check, create, create_in};
use honk_core::{Access, Database, ErrorCode, File, Result, Role, Value};
use serde_json::{Value as Json, json};

mod common {
    pub mod run;
}

#[path = "../../test_dir.rs"]
mod test_dir;
use test_dir::TestDir;

/// Any bytes that are no picture. They go out as they are.
fn file(text: &str) -> Value<'static> {
    Value::File(Box::new(File::new("a.txt", None, text.as_bytes().to_vec()).unwrap()))
}

fn upload(db: &Database, text: &str) -> u64 {
    let mut writer = db.write().unwrap();
    let id = writer.insert(FILES, None, &[Value::Null, file(text), Value::Null]).unwrap();
    writer.commit().unwrap();
    id
}

fn replace(db: &Database, id: u64, text: &str) {
    let mut writer = db.write().unwrap();
    writer.update(FILES, id, &[(1, file(text))]).unwrap();
    writer.commit().unwrap();
}

fn delete(db: &Database, id: u64) -> Result<()> {
    let mut writer = db.write()?;
    writer.delete(FILES, id)?;
    writer.commit()
}

/// The text of the file that visitors get.
fn live_text(db: &Database) -> String {
    let page = ask(db, json!({ "ask": "pages", "path": "a" })).unwrap()["pages"][0].clone();
    let id = page["files"].as_object().unwrap().values().next().unwrap()["id"].as_u64().unwrap();
    let snapshot = db.read().unwrap();
    let file = snapshot.file("content_public_media", id, "file").unwrap();
    String::from_utf8(snapshot.content(&file).unwrap()).unwrap()
}

fn new(name: &str) -> (TestDir, Database) {
    let dir = TestDir::new(name);
    let db = Database::create_with_history(dir.join("a.honk")).unwrap();
    create_in(&db).unwrap();
    let page = json!({ "document": true, "settings": [
        { "name": "file", "type": "file" },
        { "name": "list", "type": "list", "items": [
            { "name": "file", "type": "file" }, { "name": "to", "type": "document" }] },
        { "name": "secret", "type": "file", "private": true },
        { "name": "to", "type": "document" },
        { "name": "text", "type": "rich" }] });
    run(&db, json!([{ "op": "set_type", "name": "page", "definition": page }])).unwrap();
    (dir, db)
}

fn page(db: &Database, path: &str, settings: Json) -> u64 {
    let block = json!({ "type": "page", "settings": settings });
    let done = run(db, json!([{ "op": "add_document", "path": path, "block": block }]));
    done.unwrap()[0]["document"].as_u64().unwrap()
}

fn restore(db: &Database, version: u64) -> Json {
    let change =
        json!([{ "op": "restore_document", "document": 1, "version": version, "seen": 99 }]);
    run(db, change).unwrap()[0].clone()
}

#[test]
fn a_file_in_use_cannot_go_away_in_any_way() {
    let (_dir, db) = new("uses-delete");
    let files: Vec<u64> = ["a", "b", "c", "d"].map(|text| upload(&db, text)).into();
    let settings = json!({ "file": files[0], "list": [{ "file": files[1] }, { "file": files[0] }],
        "secret": files[2] });
    page(&db, "a", settings);
    for id in &files[..3] {
        assert_eq!(code(delete(&db, *id)), ErrorCode::BrokenLink);
    }
    delete(&db, files[3]).unwrap();
    // The undo of the upload, and a query.
    let snapshot = db.read().unwrap();
    let change = snapshot.record_history(FILES, files[0], 1).unwrap()[0].change.number;
    let mut writer = db.write().unwrap();
    writer.undo(change).unwrap();
    assert_eq!(code(writer.commit()), ErrorCode::BrokenLink);
    let mut writer = db.write().unwrap();
    writer.run_action(&format!("delete {FILES} where id = {}", files[1])).unwrap();
    assert_eq!(code(writer.commit()), ErrorCode::BrokenLink);
    // Nobody writes the list of uses directly.
    let mut writer = db.write().unwrap();
    assert_eq!(code(writer.delete(USES, 1)), ErrorCode::NotAllowed);
    drop(writer);
    // Without the value, the file can go. A value comes only with its file.
    let none = json!([{ "op": "set_block", "block": 1, "seen": 1, "settings": { "list": null } }]);
    run(&db, none).unwrap();
    delete(&db, files[1]).unwrap();
    let gone =
        json!([{ "op": "set_block", "block": 1, "seen": 2, "settings": { "file": files[1] } }]);
    assert_eq!(code(run(&db, gone)), ErrorCode::RecordNotFound);
    run(&db, json!([{ "op": "delete_document", "document": 1, "seen": 2 }])).unwrap();
    delete(&db, files[0]).unwrap();
    check(&db.read().unwrap()).unwrap();
}

#[test]
fn a_restore_has_the_files_of_its_version() {
    let (_dir, db) = new("uses-restore");
    let id = upload(&db, "old");
    page(&db, "a", json!({ "file": id, "list": [{ "file": id }] }));
    let first = publish(&db, &[1], &[]).unwrap();
    assert_eq!(first[0]["change"], "new");
    let sha256 = |version: u64| {
        ask(&db, json!({ "ask": "version", "version": version })).unwrap()["sha256"].clone()
    };

    // Another file in the same record changes no block, and the dry run tells it.
    replace(&db, id, "new");
    let draft = json!({ "ask": "changes", "document": 1 });
    assert_eq!(ask(&db, draft.clone()).unwrap()["media"], json!([id]));
    let line = publish(&db, &[1], &[]).unwrap()[0].clone();
    assert_eq!((&line["change"], &line["media"]), (&json!("changed"), &json!([id])));
    assert_eq!(live_text(&db), "new");

    // The way back does not touch the record, because other pages can use it.
    let done = restore(&db, 1);
    let copy = done["media_ids"][id.to_string()].as_u64().unwrap();
    assert_ne!(copy, id);
    publish(&db, &[1], &[]).unwrap();
    assert_eq!(live_text(&db), "old");
    // A second time finds the copy.
    assert_eq!(restore(&db, 1)["media_ids"][id.to_string()], copy);
    assert_eq!(db.read().unwrap().all_content_ids(FILES).unwrap(), [id, copy]);

    // A deleted file comes back with its id, and then the version has the same SHA-256.
    run(&db, json!([{ "op": "delete_document", "document": 1, "seen": 99 }])).unwrap();
    delete(&db, id).unwrap();
    delete(&db, copy).unwrap();
    assert_eq!(restore(&db, 1)["media_ids"], json!({ id.to_string(): id }));
    publish(&db, &[1], &[]).unwrap();
    assert_eq!(live_text(&db), "old");
    assert_eq!(sha256(4), sha256(1));
    assert_eq!(restore(&db, 1).get("media_ids"), None);
    check(&db.read().unwrap()).unwrap();
}

#[test]
fn a_new_type_finds_the_files_in_old_values() {
    let (_dir, db) = new("uses-type");
    let id = upload(&db, "a");
    let set = |kind: &str| {
        let types = ask(&db, json!({ "ask": "types", "names": ["note"] }));
        let expected = types.map_or(Json::Null, |types| types["types"][0]["sha256"].clone());
        let definition = json!({ "document": true, "settings": [{ "name": "n", "type": kind }] });
        run(
            &db,
            json!([{ "op": "set_type", "name": "note", "definition": definition,
            "expected": expected }]),
        )
    };
    set("number").unwrap();
    for (path, n) in [("a", id), ("b", 77)] {
        let block = json!({ "type": "note", "settings": { "n": n } });
        run(&db, json!([{ "op": "add_document", "path": path, "block": block }])).unwrap();
    }
    let error = set("file").unwrap_err().to_string();
    assert!(error.contains("block 2") && error.contains("no record 77"), "{error}");
    run(&db, json!([{ "op": "delete_document", "document": 2, "seen": 1 }])).unwrap();
    set("file").unwrap();
    assert_eq!(code(delete(&db, id)), ErrorCode::BrokenLink);
    set("number").unwrap();
    delete(&db, id).unwrap();
}

#[test]
fn a_page_leaves_the_site_and_keeps_its_draft() {
    let (_dir, db) = new("uses-remove");
    let a = page(&db, "a", json!({}));
    let b = page(&db, "b", json!({ "to": a }));
    let draft = page(&db, "c", json!({}));
    publish(&db, &[a, b], &[]).unwrap();
    // The link to it must go in the same version, and both need one publish.
    let error = publish(&db, &[], &[a]).unwrap_err().to_string();
    assert!(error.contains("is not on the site"), "{error}");
    let change = json!([{ "op": "set_block", "block": 2, "seen": 1, "settings": { "to": null } }]);
    run(&db, change).unwrap();
    let lines = publish(&db, &[b], &[a]).unwrap();
    assert_eq!(
        lines[0],
        json!({ "document": a, "path": "a", "change": "removed", "still_in": [1] })
    );

    // Not for visitors, but a client that reads the versions can still ask for the first one.
    let find =
        |version: Option<u64>| ask(&db, json!({ "ask": "pages", "path": "a", "version": version }));
    assert!(find(None).is_err() && find(Some(1)).is_ok());
    assert_eq!(ask(&db, json!({ "ask": "draft", "document": a })).unwrap()["revision"], 1);
    run(&db, json!([{ "op": "erase_version", "version": 1 }])).unwrap();
    assert!(find(Some(1)).is_err());

    assert_eq!(code(publish(&db, &[], &[a])), ErrorCode::RecordNotFound);
    assert_eq!(code(publish(&db, &[], &[draft])), ErrorCode::RecordNotFound);
    assert_eq!(code(publish(&db, &[b], &[b])), ErrorCode::InvalidValue);
    assert_eq!(code(publish(&db, &[], &[b, b])), ErrorCode::InvalidValue);
    publish(&db, &[a], &[]).unwrap();
    assert!(find(None).is_ok());
}

#[test]
fn new_documents_link_to_each_other() {
    let (_dir, db) = new("uses-names");
    let link = |name: &str| {
        json!({ "to": name, "list": [{ "to": name }], "text": [
        { "type": "p", "text": ["See ", { "text": "it", "document": name }] },
        { "type": "ul", "items": [[{ "text": "it", "document": name }]] }] })
    };
    let add = |name: &str, settings: Json| {
        json!({ "op": "add_document", "path": name, "as": name,
        "block": { "type": "page", "as": name, "settings": settings } })
    };
    let circle = json!([add("a", json!({})), add("b", link("a")),
        { "op": "set_block", "block": "a", "settings": link("b") }]);
    let done = run(&db, circle).unwrap();
    let [a, b] = [0, 1].map(|i| done[i]["document"].clone());
    let read = ask(&db, json!({ "ask": "drafts" })).unwrap();
    for (i, other) in [&b, &a].into_iter().enumerate() {
        // Only ids are saved.
        let settings = &read["documents"][i]["blocks"][0]["settings"];
        assert_eq!((&settings["to"], &settings["list"][0]["to"]), (other, other));
        assert_eq!(&settings["text"][0]["text"][1]["document"], other);
        assert_eq!(&settings["text"][1]["items"][0][0]["document"], other);
    }
    publish(&db, &[a.as_u64().unwrap(), b.as_u64().unwrap()], &[]).unwrap();

    // A name is for later operations of one request, and it is no name of a block.
    for bad in [
        json!([add("c", link("c"))]),
        json!([add("c", link("a"))]),
        json!([add("c", link("d")), add("d", json!({}))]),
        json!([{ "op": "add_document", "path": "c", "block": { "type": "page", "as": "x" } },
            add("d", link("x"))]),
        json!([add("c", json!({})), { "op": "add_document", "path": "d", "as": "c",
            "block": { "type": "page" } }]),
    ] {
        assert_eq!(code(run(&db, bad)), ErrorCode::InvalidValue);
    }
    // A restored draft can link to a deleted document, and the answer says so.
    run(&db, json!([{ "op": "delete_document", "document": b, "seen": 9 }])).unwrap();
    assert_eq!(restore(&db, 1)["deleted_documents"], json!([b]));
}

#[test]
fn an_editor_needs_no_right_for_the_list_of_uses() {
    let (_dir, db) = new("uses-roles");
    let role = |name: &str, rule: &str| Role { name: name.into(), rule: rule.into() };
    let access = |role: &str| Access { role: role.into(), user: "u".into() };
    let rule = "read content_types, content_versions, content_published, content_facts, \
                content_public_media, content_site; write content_documents, content_blocks";
    let files = format!("{rule}, content_media");
    let mut writer = db.write().unwrap();
    writer
        .set_roles(vec![
            role("editor", &files),
            role("blind", rule),
            role("words", &format!("{rule}; read content_media")),
        ])
        .unwrap();
    writer.commit().unwrap();
    let editor = access("editor");
    let id = upload(&db, "a");
    let add = json!([{ "op": "add_document", "path": "a",
        "block": { "type": "page", "settings": { "file": id } } }]);
    run_as(&db, Some(&editor), &add, false).unwrap();
    publish(&db, &[1], &[]).unwrap();
    let mut writer = db.write().unwrap();
    writer.limit_to(&editor).unwrap();
    writer.delete(FILES, id).unwrap();
    assert_eq!(code(writer.commit()), ErrorCode::BrokenLink);
    let mut writer = db.write().unwrap();
    writer.limit_to(&editor).unwrap();
    assert!(writer.delete(USES, 1).is_err());
    drop(writer);

    // A role that cannot read the files gets the same answer for each id, and learns nothing.
    for id in [id, 77] {
        let name = json!([{ "op": "set_block", "block": 1, "seen": 1,
            "settings": { "secret": id } }]);
        assert_eq!(code(run_as(&db, Some(&access("blind")), &name, false)), ErrorCode::UnknownName);
    }
    let mut writer = db.write().unwrap();
    writer.limit_to(&access("blind")).unwrap();
    assert_ne!(code(create(&mut writer)), ErrorCode::ContentExists);
    drop(writer);

    replace(&db, id, "b");
    let back = json!([{ "op": "restore_document", "document": 1, "version": 1, "seen": 9 }]);
    // A restore that must bring back a file needs the right to write files.
    assert_eq!(code(run_as(&db, Some(&access("words")), &back, false)), ErrorCode::NotAllowed);
    run_as(&db, Some(&editor), &back, false).unwrap();
}

#[test]
fn a_program_can_ask_if_there_is_content() {
    let dir = TestDir::new("uses-codes");
    let db = Database::create(dir.join("a.honk")).unwrap();
    let types = json!({ "ask": "types" });
    assert_eq!(code(ask(&db, types.clone())), ErrorCode::NoContent);
    assert_eq!(
        code(run(&db, json!([{ "op": "erase_version", "version": 1 }]))),
        ErrorCode::NoContent
    );
    create_in(&db).unwrap();
    ask(&db, types).unwrap();
    assert_eq!(code(create(&mut db.write().unwrap())), ErrorCode::ContentExists);
}

/// The memory that a server gives to one request.
const MEMORY: u64 = 128 << 20;

fn run_within(db: &Database, operation: Json, dry: bool) -> Json {
    let mut writer = db.write().unwrap();
    writer.limit_memory(MEMORY);
    let operation: Operation = serde_json::from_value(operation).unwrap();
    let answer = Batch::new("test", dry).run(&mut writer, &operation).unwrap();
    if !dry {
        writer.commit().unwrap();
    }
    answer
}

#[test]
fn a_page_with_many_changed_files_comes_back() {
    let (_dir, db) = new("uses-many-files");
    let files: Vec<u64> = (0..1000).map(|i| upload(&db, &format!("old {i}"))).collect();
    let list: Vec<Json> = files.iter().map(|id| json!({ "file": id })).collect();
    page(&db, "a", json!({ "list": list }));
    publish(&db, &[1], &[]).unwrap();
    for (i, id) in files.iter().enumerate() {
        replace(&db, *id, &format!("new {i}"));
    }
    let back = json!({ "op": "restore_document", "document": 1, "version": 1, "seen": 99 });
    let first = run_within(&db, back.clone(), false);
    assert_eq!(first["media_ids"].as_object().unwrap().len(), 1000);
    // The copies of the first time are found again.
    assert_eq!(run_within(&db, back, false)["media_ids"], first["media_ids"]);
    assert_eq!(db.read().unwrap().all_content_ids(FILES).unwrap().len(), 2000);
}

#[test]
fn many_pages_leave_a_site_with_many_versions() {
    let (_dir, db) = new("uses-many-pages");
    let pages: Vec<u64> = (0..300).map(|i| page(&db, &format!("p{i}"), json!({}))).collect();
    publish(&db, &pages, &[]).unwrap();
    for _ in 1..60 {
        publish(&db, &pages[..1], &[]).unwrap();
    }
    let remove = json!({ "op": "publish", "remove": &pages[1..], "expected": 60 });
    let dry = run_within(&db, remove, true);
    let lines = dry["changes"].as_array().unwrap();
    assert_eq!(lines.len(), 299);
    let newest: Vec<u64> = (41..=60).rev().collect();
    assert!(lines.iter().all(|line| line["still_in"] == json!(newest)), "{}", lines[0]);
}
