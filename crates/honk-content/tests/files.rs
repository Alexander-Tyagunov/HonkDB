//! Files that are no pictures, colors with a name, long texts, and names for new blocks.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use honk_content::{Ask, Batch, FILES, Operation, answer, check, create_in, json_for_page};
use honk_core::{Database, File, History, QueryOptions, Result, Value};
use serde_json::{Value as Json, json};

#[path = "../../test_dir.rs"]
mod test_dir;
use test_dir::TestDir;

const PLOT: &[u8] = b"<!doctype html><script>alert(document.domain)</script>";
const PHOTO: &[u8] = include_bytes!("pictures/camera.avif");

fn run(db: &Database, operations: &Json, is_dry: bool) -> Result<Json> {
    let mut writer = db.write()?;
    let mut batch = Batch::new("test", is_dry);
    let mut out = Vec::new();
    for operation in operations.as_array().unwrap() {
        let operation: Operation = serde_json::from_value(operation.clone()).unwrap();
        out.push(batch.run(&mut writer, &operation)?);
    }
    if !is_dry {
        writer.commit()?;
    }
    Ok(out.into())
}

fn ask(db: &Database, ask: &Json) -> Result<Json> {
    let ask: Ask = serde_json::from_value(ask.clone()).unwrap();
    answer(&db.read()?, &ask, 16 << 20, &QueryOptions::default())
}

fn upload(db: &Database, id: Option<u64>, content: &[u8]) -> u64 {
    let mut writer = db.write().unwrap();
    let file = File::new("plot.html", Some("text/html"), content.to_vec()).unwrap();
    let file = Value::File(Box::new(file));
    let id = match id {
        Some(id) => writer.update(FILES, id, &[(1, file)]).map(|()| id),
        None => writer.insert(FILES, None, &[Value::Null, file, Value::Null]),
    };
    writer.commit().unwrap();
    id.unwrap()
}

fn publish(db: &Database, id: &Json) -> Result<(Json, Json)> {
    let live = ask(db, &json!({ "ask": "versions" }))?["live"].clone();
    let mut change = json!([{ "op": "publish", "documents": [id], "expected": live }]);
    let dry = run(db, &change, true)?[0].clone();
    change[0]["sha256"] = dry["sha256"].clone();
    Ok((dry["changes"][0].clone(), run(db, &change, false)?[0]["version"].clone()))
}

fn new(name: &str) -> (TestDir, Database) {
    let dir = TestDir::new(name);
    let db = Database::create_with_history(dir.join("a.honk")).unwrap();
    create_in(&db).unwrap();
    let types = json!([
        { "op": "set_type", "name": "page", "definition": {
            "document": true, "slots": [{ "name": "main" }],
            "settings": [{ "name": "title", "type": "text" }],
            "head": { "title": "title", "lang": "en" }, "template": [{ "slot": "main" }] } },
        { "op": "set_type", "name": "shape", "definition": {
            "slots": [{ "name": "in" }],
            "settings": [
                { "name": "model", "type": "file" },
                { "name": "picture", "type": "media" },
                { "name": "color", "type": "color", "names": ["coral", "deep-teal", "ink_2"] },
                { "name": "text", "type": "text", "max": 200_000 }],
            "template": [{ "tag": "div", "style": { "--c": "color" },
                "attributes": { "data-src": { "value": "model" } },
                "children": [
                    { "tag": "a", "attributes": { "href": { "value": "model" } }, "children": ["Load"] },
                    { "value": "text" }, { "slot": "in" }] }] } },
    ]);
    run(&db, &types, false).unwrap();
    (dir, db)
}

fn page(db: &Database, settings: &Json) -> Json {
    let block = json!({ "type": "page", "slots": { "main": [{ "type": "shape", "as": "a", "settings": settings }] } });
    let done = run(db, &json!([{ "op": "add_document", "path": "index", "block": block }]), false);
    done.unwrap()[0].clone()
}

#[track_caller]
fn fails<T: std::fmt::Debug>(result: Result<T>, part: &str) {
    let error = result.unwrap_err().to_string();
    assert!(error.contains(part), "{error}");
}

#[test]
fn an_uploaded_page_goes_out_only_as_bytes_and_comes_back_with_its_version() {
    let (_dir, db) = new("content-files");
    let plot = upload(&db, None, PLOT);
    let done = page(&db, &json!({ "model": plot, "color": "deep-teal" }));
    let (line, first) = publish(&db, &done["document"]).unwrap();
    // The publisher sees that HonkDB did not look into this file.
    assert_eq!(line["files_as_uploaded"], json!([{ "media": plot, "bytes": PLOT.len() }]));

    let live = || ask(&db, &json!({ "ask": "pages" })).unwrap()["pages"][0].clone();
    let old = live();
    let sha256 = old["media"][plot.to_string()]["sha256"].as_str().unwrap().to_owned();
    let name = format!("media/{sha256}.bin");
    assert_eq!(old["files"].as_object().unwrap().keys().collect::<Vec<_>>(), [&name]);
    let html = old["html"].as_str().unwrap();
    let element =
        format!(r#"<div data-src="/{name}" style="--c:var(--deep-teal);"><a href="/{name}">"#);
    assert!(html.contains(&element), "{html}");
    // Nothing that goes out has the name or the type of the upload.
    assert!(!json_for_page(&old.to_string()).contains("plot.html"));
    let of_file = |page: &Json| {
        let place = &page["files"].as_object().unwrap().values().next().unwrap().clone();
        let snapshot = db.read().unwrap();
        let id = place["id"].as_u64().unwrap();
        let file = snapshot.file("content_public_media", id, "file").unwrap();
        (file.media_type().to_owned(), snapshot.content(&file).unwrap())
    };
    assert_eq!(of_file(&old), ("application/octet-stream".to_owned(), PLOT.to_vec()));

    // The same file again is nothing new. Another one is, and the way back has the old one.
    let change = |text: &str| {
        let change = json!([{ "op": "set_block", "block": done["blocks"][1], "seen": 99,
            "settings": { "text": text } }]);
        run(&db, &change, false).unwrap();
        publish(&db, &done["document"]).unwrap()
    };
    assert_eq!(change("x").0.get("files_as_uploaded"), None);
    upload(&db, Some(plot), b"solid cube");
    let (line, last) = change("y");
    assert_eq!(line["files_as_uploaded"][0]["bytes"], 10);
    assert_eq!(of_file(&live()).1, b"solid cube");
    let back = json!([{ "op": "go_back", "version": first, "expected": last }]);
    run(&db, &back, false).unwrap();
    assert_eq!(live()["files"], old["files"]);
    check(&db.read().unwrap()).unwrap();
}

#[test]
fn a_photo_cannot_go_out_with_the_data_of_its_camera() {
    let (_dir, db) = new("content-photo");
    let (photo, plot) = (upload(&db, None, PHOTO), upload(&db, None, PLOT));
    let done = page(&db, &json!({ "model": photo }));
    let try_it = |settings: Json| {
        let change = json!([{ "op": "set_block", "block": done["blocks"][1], "seen": 99,
            "settings": settings }]);
        run(&db, &change, false).unwrap();
        publish(&db, &done["document"])
    };
    fails(try_it(json!({ "model": photo })), "does not fit a file setting");
    fails(try_it(json!({ "model": null, "picture": plot })), "does not fit a media setting");
    fails(try_it(json!({ "model": photo, "picture": photo })), "does not fit a file setting");
    let (line, _) = try_it(json!({ "model": plot, "picture": photo })).unwrap();
    assert_eq!(line["files_as_uploaded"], json!([{ "media": plot, "bytes": PLOT.len() }]));
    let page = ask(&db, &json!({ "ask": "pages" })).unwrap()["pages"][0].clone();
    let picture = &page["media"][photo.to_string()];
    assert_eq!((&picture["ending"], &picture["width"]), (&json!("avif"), &json!(30)));
}

#[test]
fn colors_have_the_names_of_the_website_and_long_texts_fit() {
    let (_dir, db) = new("content-names");
    // The longest text: each character has 4 bytes.
    let long = "🪿".repeat(200_000);
    let done = page(&db, &json!({ "text": long, "color": "#FFFFFF24" }));
    let draft = ask(&db, &json!({ "ask": "draft", "document": done["document"] })).unwrap();
    assert_eq!(draft["blocks"][1]["settings"], json!({ "text": long, "color": "#ffffff24" }));
    publish(&db, &done["document"]).unwrap();
    let change = json!([{ "op": "set_block", "block": done["blocks"][1], "seen": 1,
        "settings": { "color": "ink_2" } }]);
    run(&db, &change, true).unwrap();
    for bad in ["blue", "coral;x", "var(--coral)", "Coral"] {
        let change = json!([{ "op": "set_block", "block": done["blocks"][1], "seen": 1,
            "settings": { "color": bad } }]);
        fails(run(&db, &change, false), "is not a valid color");
    }
    for bad in ["a;b", "a)", "A", "1a", "", "_a", "a.b"] {
        let definition = json!({ "settings": [{ "name": "c", "type": "color", "names": [bad] }] });
        let change = json!([{ "op": "set_type", "name": "x", "definition": definition }]);
        fails(run(&db, &change, false), "is not a valid name for a color");
    }
}

#[test]
fn one_request_moves_blocks_into_a_new_one() {
    let (_dir, db) = new("content-new-names");
    let done = page(&db, &json!({ "text": "first" }));
    assert_eq!(done["names"], json!({ "a": done["blocks"][1] }));
    let (root, first) = (&done["blocks"][0], &done["blocks"][1]);
    let request = json!([
        { "op": "add_blocks", "at": { "into": root, "slot": "main" },
            "blocks": [{ "type": "shape", "as": "box" }] },
        { "op": "move_block", "block": first, "seen": 1, "at": { "into": "box", "slot": "in" } },
        { "op": "set_block", "block": "box", "settings": { "text": "around" } }]);
    let all = run(&db, &request, false).unwrap();
    assert_eq!(all[0]["names"], json!({ "box": all[0]["blocks"][0] }));
    let outline = ask(&db, &json!({ "ask": "outline", "path": "index" })).unwrap();
    let lines: Vec<_> = outline["outline"].as_str().unwrap().lines().collect();
    assert_eq!(lines.len(), 3);
    assert!(lines[1].contains("around") && lines[2].starts_with("    "), "{lines:?}");

    // A name is only for one request, and somebody can have changed a block without a name.
    let of = |block: &Json| json!([{ "op": "set_block", "block": block, "settings": {} }]);
    fails(run(&db, &of(&json!("box")), false), "no new block has the name 'box'");
    fails(run(&db, &of(first), false), "needs seen");
    let twice = json!([{ "op": "add_blocks", "at": { "into": root, "slot": "main" },
        "blocks": [{ "type": "shape", "as": "x" }, { "type": "shape", "as": "x" }] }]);
    fails(run(&db, &twice, false), "two new blocks have the name 'x'");

    // The draft before this request, also when the document is gone.
    let earlier = json!({ "ask": "draft", "document": done["document"], "revision": 1 });
    let before = ask(&db, &earlier).unwrap();
    assert_eq!(before["blocks"].as_array().unwrap().len(), 2);
    let old = json!([{ "op": "delete_document", "document": done["document"], "seen": 2 }]);
    run(&db, &old, false).unwrap();
    assert_eq!(ask(&db, &earlier).unwrap(), before);
    for (revision, part) in [(0, "lower"), (3, "deleted"), (4, "lower")] {
        let ask_it = json!({ "ask": "draft", "document": done["document"], "revision": revision });
        let error = format!("{:?}", ask(&db, &ask_it).unwrap_err());
        assert!(error.contains(part), "{error}");
    }
    // What the owner removed from the history is gone here too.
    for history in [None, Some(History { days: None })] {
        let mut writer = db.write().unwrap();
        writer.set_history(history).unwrap();
        writer.commit().unwrap();
    }
    fails(ask(&db, &earlier), "has no revision 1 to read");
}
