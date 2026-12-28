//! Groups and shared settings.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]
#![allow(clippy::needless_pass_by_value, reason = "json! makes a value")]

use common::run::{ask, code, publish, run, run_as};
use honk_content::{BlockType, MAX_DEFINITION, SETTINGS, check, create_in};
use honk_core::{Access, Database, ErrorCode, Role, Value};
use serde_json::{Value as Json, json};

mod common {
    pub mod run;
}

#[path = "../../test_dir.rs"]
mod test_dir;
use test_dir::TestDir;

fn new(name: &str) -> (TestDir, Database) {
    let dir = TestDir::new(name);
    let db = Database::create(dir.join("a.honk")).unwrap();
    create_in(&db).unwrap();
    (dir, db)
}

/// One operation, and its answer or the text of its error.
fn one(db: &Database, operation: Json) -> Result<Json, String> {
    run(db, json!([operation])).map(|done| done[0].clone()).map_err(|error| error.to_string())
}

fn refuse(db: &Database, operation: Json, part: &str) {
    let error = one(db, operation).unwrap_err();
    assert!(error.contains(part), "{error}");
}

fn read_type(db: &Database, name: &str) -> Json {
    ask(db, json!({ "ask": "types", "names": [name] })).unwrap()["types"][0].clone()
}

fn html(db: &Database, document: u64) -> String {
    let page = ask(db, json!({ "ask": "preview", "document": document })).unwrap();
    page["html"].as_str().unwrap().to_owned()
}

fn page_type(more: Json) -> Json {
    let mut out = json!({ "document": true, "settings": [{ "name": "title", "type": "text" }],
        "head": { "title": "title", "lang": "en" }, "template": [] });
    out.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    out
}

#[test]
fn a_group_is_one_object_in_a_block_a_template_and_a_schema() {
    let (_dir, db) = new("shared-group");
    let link = json!({ "name": "link", "type": "group", "items": [
        { "name": "label", "type": "text", "required": true, "max": 5 },
        { "name": "url", "type": "url", "default": "/start" },
        { "name": "hint", "type": "text", "private": true },
        { "name": "look", "type": "group", "items": [
            { "name": "color", "type": "color", "default": "#fff" }], "default": {} }] });
    let template = json!([{ "if": "link", "then": [
        { "tag": "a", "attributes": { "href": { "value": "link.url" } },
            "style": { "--c": "link.look.color" }, "children": [{ "value": "link.label" }] }],
        "else": ["no link"] }]);
    let definition = page_type(json!({ "settings": [{ "name": "title", "type": "text" }, link],
        "template": template }));
    one(&db, json!({ "op": "set_type", "name": "page", "definition": definition })).unwrap();
    let add = |settings: Json| {
        json!({ "op": "add_document", "path": "a",
        "block": { "type": "page", "settings": settings } })
    };
    for (value, part) in [
        (json!([{ "label": "a" }]), "link"),
        (json!("a"), "link"),
        (json!({}), "label"),
        (json!({ "label": "too long" }), "label"),
        (json!({ "label": "a", "lable": 1 }), "did you mean 'label'?"),
        (json!({ "label": "a", "look": { "color": "red;" } }), "color"),
    ] {
        refuse(&db, add(json!({ "link": value })), part);
    }
    one(&db, add(json!({ "link": { "label": "Go", "hint": "SECRET" } }))).unwrap();
    let text = html(&db, 1);
    assert!(text.contains(r#"<a href="/start" style="--c:#fff;">Go</a>"#), "{text}");
    publish(&db, &[1], &[]).unwrap();
    let live = ask(&db, json!({ "ask": "pages" })).unwrap();
    let shown = json!({ "label": "Go", "url": "/start", "look": { "color": "#fff" } });
    assert_eq!(live["pages"][0]["blocks"][0]["settings"]["link"], shown);
    assert!(!live.to_string().contains("SECRET"), "{live}");

    // A new value replaces the complete object, as with a list.
    let set = |value: Json| json!({ "op": "set_block", "block": 1, "seen": 1, "settings": { "link": value } });
    one(&db, set(json!({ "label": "Stop" }))).unwrap();
    let draft = ask(&db, json!({ "ask": "draft", "document": 1 })).unwrap();
    assert_eq!(draft["blocks"][0]["settings"], json!({ "link": { "label": "Stop" } }));
    // A restore keeps the private value of now, and takes the others from the version.
    let mut again = set(json!({ "label": "Stop", "hint": "NEW" }));
    again["seen"] = 9.into();
    one(&db, again).unwrap();
    one(&db, json!({ "op": "restore_document", "document": 1, "version": 1, "seen": 99 })).unwrap();
    let draft = ask(&db, json!({ "ask": "draft", "document": 1 })).unwrap();
    let back = &draft["blocks"][0]["settings"]["link"];
    assert_eq!((&back["label"], &back["hint"]), (&json!("Go"), &json!("NEW")), "{draft}");
    let mut none = set(Json::Null);
    none["seen"] = 99.into();
    one(&db, none).unwrap();
    assert!(html(&db, 1).contains("no link"));

    let schema = ask(&db, json!({ "ask": "types", "names": ["page"], "schema": true })).unwrap();
    let link = &schema["types"][0]["schema"]["properties"]["link"];
    assert_eq!((&link["type"], &link["required"]), (&json!("object"), &json!(["label"])));
    assert_eq!(link["properties"]["label"]["maxLength"], 5);
}

#[test]
fn a_definition_with_a_wrong_group_is_refused() {
    let wrong = |settings: Json, part: &str| {
        let error = BlockType::new("a", &json!({ "settings": settings })).unwrap_err().to_string();
        assert!(error.contains(part), "{error}");
    };
    let x = json!({ "name": "x", "type": "text" });
    wrong(json!([{ "name": "g", "type": "group" }]), "needs 'items'");
    wrong(json!([{ "name": "item", "type": "group", "items": [x] }]), "'item'");
    wrong(json!([{ "name": "g", "type": "group", "items": [x, x] }]), "twice");
    wrong(json!([{ "name": "g", "type": "group", "items": [x], "max": 2 }]), "no 'max'");
    wrong(json!([{ "name": "g", "type": "group", "items": [x], "default": [] }]), "default");
    let deep = |levels: usize| {
        (0..levels).fold(x.clone(), |inner, i| {
            json!({ "name": "g", "type": if i % 2 == 0 { "group" } else { "list" }, "items": [inner] })
        })
    };
    BlockType::new("a", &json!({ "settings": [deep(4)] })).unwrap();
    wrong(json!([deep(5)]), "at most 4 lists and groups");
}

/// Such a file would have no use in the list and need no right, so a type could make it public.
#[test]
fn a_default_names_no_file_and_no_document() {
    let link = json!([{ "type": "p", "text": [{ "text": "a", "document": 1 }] }]);
    for (kind, value) in
        [("media", json!(1)), ("file", json!(1)), ("document", json!(1)), ("rich", link.clone())]
    {
        let item = json!({ "name": "x", "type": kind });
        let group = json!({ "name": "g", "type": "group", "items": [item] });
        let refuse = |mut setting: Json, default: Json| {
            let settings = |setting: &Json| json!({ "settings": [setting] });
            BlockType::new("a", &settings(&setting)).unwrap();
            setting["default"] = default;
            let error = BlockType::new("a", &settings(&setting)).unwrap_err().to_string();
            assert!(error.contains("default"), "{error}");
        };
        refuse(item.clone(), value.clone());
        refuse(group.clone(), json!({ "x": value }));
        refuse(json!({ "name": "l", "type": "list", "items": [item] }), json!([{ "x": value }]));
        refuse(
            json!({ "name": "l", "type": "list", "items": [group] }),
            json!([{ "g": { "x": value } }]),
        );
    }
    let shared = json!({ "op": "set_settings", "name": "a", "settings": [
        { "name": "g", "type": "group", "items": [{ "name": "x", "type": "file" }], "default": { "x": 1 } }] });
    let (_dir, db) = new("shared-default");
    refuse(&db, shared, "a default cannot have a file or a document");
    // A link to another site is no reference.
    let text = json!([{ "type": "p", "text": [{ "text": "a", "url": "/a" }] }]);
    let good = json!({ "settings": [{ "name": "t", "type": "rich", "default": text }] });
    BlockType::new("a", &good).unwrap();
}

fn space(most: u64) -> Json {
    json!([{ "name": "top", "type": "number", "default": 1, "max": most },
        { "name": "bottom", "type": "number", "default": 2 }])
}

#[test]
fn a_change_of_shared_settings_changes_all_types_that_use_them() {
    let (_dir, db) = new("shared-types");
    let set = |settings: Json, expected: &Json| {
        json!({ "op": "set_settings", "name": "space",
        "settings": settings, "expected": expected })
    };
    let first = one(&db, set(space(10), &Json::Null)).unwrap();
    assert_eq!((&first["changed"], first.get("types")), (&json!(true), None));
    let page = page_type(json!({ "use": ["space"],
        "template": [{ "tag": "p", "style": { "--top": "top" } }] }));
    let new_type = |name: &str, definition: &Json| json!({ "op": "set_type", "name": name, "definition": definition });
    refuse(&db, new_type("page", &page_type(json!({ "use": ["spaec"] }))), "spaec");
    refuse(&db, new_type("page", &page_type(json!({ "use": ["space", "space"] }))), "twice");
    let clash = page_type(json!({ "use": ["space"],
        "settings": [{ "name": "title", "type": "text" }, { "name": "top", "type": "text" }] }));
    refuse(&db, new_type("page", &clash), "'top' is there twice");
    let done = one(&db, new_type("page", &page)).unwrap();
    one(&db, new_type("other", &json!({ "use": ["space"] }))).unwrap();
    one(&db, new_type("alone", &json!({}))).unwrap();

    // A client can send a definition back as it read it.
    let mut read = read_type(&db, "page")["definition"].clone();
    assert_eq!(read["settings"][1]["from"], "space");
    assert_eq!(read["settings"].as_array().unwrap().len(), 3);
    let again = one(&db, new_type("page", &read)).unwrap();
    assert_eq!((&again["changed"], &again["sha256"]), (&json!(false), &done["sha256"]));
    read["use"] = json!([]);
    refuse(&db, new_type("page", &read), "not in 'use'");
    let list = json!({ "settings": [{ "name": "a", "type": "list", "items": [
        { "name": "b", "type": "text", "from": "space" }] }], "use": ["space"] });
    refuse(&db, new_type("list", &list), "in a list or a group");

    one(
        &db,
        json!({ "op": "add_document", "path": "a",
        "block": { "type": "page", "settings": { "title": "A", "top": 9 } } }),
    )
    .unwrap();
    publish(&db, &[1], &[]).unwrap();
    let version = ask(&db, json!({ "ask": "version", "version": 1 })).unwrap();

    // The block with 9 does not fit, so nothing changes: not the settings, and no type.
    let sha256 = &first["sha256"];
    let before = [read_type(&db, "page"), read_type(&db, "other")];
    refuse(&db, set(space(5), sha256), "block 1");
    assert_eq!([read_type(&db, "page"), read_type(&db, "other")], before);
    refuse(&db, set(space(20), &Json::Null), "other ones than you read");
    let second = one(&db, set(space(20), sha256)).unwrap();
    let names: Vec<_> =
        second["types"].as_array().unwrap().iter().map(|line| &line["type"]).collect();
    assert_eq!(names, ["page", "other"]);
    assert_eq!(second["types"][0]["sha256"], read_type(&db, "page")["sha256"]);
    assert_eq!(read_type(&db, "page")["definition"]["settings"][1]["max"], 20);
    let same = one(&db, set(space(20), &Json::Null)).unwrap();
    assert_eq!(same["changed"], false);
    // A version has its own copy, and a page takes the new types with its next publish.
    assert_eq!(ask(&db, json!({ "ask": "version", "version": 1 })).unwrap(), version);
    let live = json!([{ "op": "publish", "documents": [1], "expected": 1 }]);
    let changes = run_as(&db, None, &live, true).unwrap()[0]["changes"].clone();
    assert_eq!(changes[0]["changed_types"], json!(["page"]), "{changes}");

    // A template or a head that needs a setting of the set stops its change.
    refuse(&db, set(json!([{ "name": "left", "type": "number" }]), &second["sha256"]), "top");
    let list = ask(&db, json!({ "ask": "settings" })).unwrap();
    assert_eq!(
        list["settings"],
        json!([{ "name": "space", "sha256": second["sha256"],
        "used_by": ["page", "other"] }])
    );
    let whole = ask(&db, json!({ "ask": "settings", "names": ["space"] })).unwrap();
    assert_eq!(whole["settings"][0]["settings"][0]["max"], 20);

    let delete =
        |sha256: &Json| json!({ "op": "delete_settings", "name": "space", "expected": sha256 });
    refuse(&db, delete(&second["sha256"]), "2 types use the settings 'space': page, other");
    for (name, definition) in [("page", page_type(json!({}))), ("other", json!({}))] {
        let mut change = new_type(name, &definition);
        change["expected"] = read_type(&db, name)["sha256"].clone();
        one(&db, change).unwrap();
    }
    refuse(&db, delete(sha256), "other ones than you read");
    one(&db, delete(&second["sha256"])).unwrap();
    refuse(&db, delete(&second["sha256"]), "no shared settings");
    check(&db.read().unwrap()).unwrap();
}

#[test]
fn wrong_shared_settings_are_refused() {
    let (_dir, db) = new("shared-wrong");
    let set = |settings: Json| json!({ "op": "set_settings", "name": "a", "settings": settings });
    refuse(&db, set(json!([])), "at least one");
    refuse(&db, set(json!([{ "name": "x", "type": "text", "from": "b" }])), "cannot come from");
    refuse(&db, set(json!([{ "name": "x", "type": "choice" }])), "choices");
    let mut name = set(space(1));
    name["name"] = "A b".into();
    refuse(&db, name, "not a valid name");
    let mut gone = set(space(1));
    gone["expected"] = "ab".into();
    refuse(&db, gone, "any more");
    // The complete type has the limit of its size, not only the part that the client sends.
    let help = "x".repeat(MAX_DEFINITION / 2);
    for name in ["a", "b"] {
        let mut large = set(json!([{ "name": name, "type": "text", "help": help }]));
        large["name"] = name.into();
        one(&db, large).unwrap();
    }
    let both = json!({ "op": "set_type", "name": "t", "definition": { "use": ["a", "b"] } });
    refuse(&db, both, "more than 64 KB");
}

#[test]
fn only_a_role_with_the_right_changes_shared_settings() {
    let (_dir, db) = new("shared-roles");
    run(&db, json!([{ "op": "set_settings", "name": "space", "settings": space(3) },
        { "op": "set_type", "name": "page", "definition": page_type(json!({ "use": ["space"] })) }]))
    .unwrap();
    let rule = "read content_documents, content_blocks, content_media; write content_types";
    let role = |name: &str, rule: String| Role { name: name.into(), rule };
    let mut writer = db.write().unwrap();
    writer
        .set_roles(vec![
            role("designer", format!("{rule}, content_settings")),
            role("reader", format!("{rule}; read content_settings")),
            role("types", rule.into()),
        ])
        .unwrap();
    writer.commit().unwrap();
    let sha256 = ask(&db, json!({ "ask": "settings" })).unwrap()["settings"][0]["sha256"].clone();
    let set = json!([{ "op": "set_settings", "name": "space", "settings": space(4), "expected": sha256 }]);
    let uses = json!([{ "op": "set_type", "name": "new", "definition": { "use": ["space"] } }]);
    let plain = json!([{ "op": "set_type", "name": "plain", "definition": {} }]);
    let as_role = |name: &str, change: &Json| {
        let access = Access { role: name.into(), user: "u".into() };
        run_as(&db, Some(&access), change, true)
    };
    as_role("designer", &set).unwrap();
    as_role("reader", &uses).unwrap();
    as_role("types", &plain).unwrap();
    assert_eq!(code(as_role("reader", &set)), ErrorCode::NotAllowed);
    // This one does not learn if the settings are there.
    let hidden = as_role("types", &uses).unwrap_err().to_string();
    let none = uses.to_string().replace("space", "spice");
    let none = as_role("types", &serde_json::from_str(&none).unwrap()).unwrap_err().to_string();
    assert_eq!(hidden.replace("space", "spice"), none);
}

#[test]
fn the_check_finds_damaged_shared_settings() {
    let (_dir, db) = new("shared-check");
    run(
        &db,
        json!([{ "op": "set_settings", "name": "space", "settings": space(3) },
        { "op": "set_type", "name": "a", "definition": { "use": ["space"] } }]),
    )
    .unwrap();
    check(&db.read().unwrap()).unwrap();
    let text = serde_json::from_value::<Json>(space(4)).unwrap().to_string();
    let sha256 = honk_core::sha256_text(text.as_bytes());
    for (changes, part) in [
        (vec![(2, Value::Json(text.clone().into()))], "SHA-256"),
        (vec![(1, Value::Str(sha256.into())), (2, Value::Json(text.into()))], "shared settings"),
    ] {
        let mut writer = db.write().unwrap();
        writer.write_content(SETTINGS, |w| w.update(SETTINGS, 1, &changes)).unwrap();
        writer.commit().unwrap();
        let error = check(&db.read().unwrap()).unwrap_err().to_string();
        assert!(error.contains(part), "{error}");
    }
}
