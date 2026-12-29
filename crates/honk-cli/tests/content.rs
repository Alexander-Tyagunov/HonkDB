//! Website content with the real `honk` command: the folder with the files of the site.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::collections::BTreeMap;
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::symlink;
use std::path::Path;

use common::directory;
use serde_json::{Value as Json, json};

/// Returns if the command worked, and its output with the error.
fn honk(dir: &Path, args: &[&str]) -> (bool, String) {
    let output = common::honk().current_dir(dir).args(args).output().unwrap();
    let text = [output.stdout, output.stderr].concat();
    (output.status.success(), String::from_utf8(text).unwrap())
}

#[track_caller]
fn run(dir: &Path, args: &[&str]) -> String {
    let (is_good, text) = honk(dir, args);
    assert!(is_good, "{args:?}: {text}");
    text
}

#[track_caller]
fn refuse(dir: &Path, args: &[&str], part: &str) {
    let (is_good, text) = honk(dir, args);
    assert!(!is_good && text.contains(part), "{args:?}: {text}");
}

/// Sends changes with `honk content write`, and returns the answer.
fn write(dir: &Path, changes: &Json, is_dry: bool) -> Json {
    fs::write(dir.join("changes.json"), changes.to_string()).unwrap();
    let mut args = vec!["content", "write", "a.honk", "changes.json"];
    if is_dry {
        args.push("--dry-run");
    }
    serde_json::from_str(&run(dir, &args)).unwrap()
}

/// Publishes documents, first as a dry run.
fn publish(dir: &Path, documents: &[u64], expected: Option<u64>) -> u64 {
    let mut change = json!({ "op": "publish", "documents": documents, "expected": expected });
    let dry = write(dir, &json!([change]), true);
    assert!(dry["content"][0].get("version").is_none(), "{dry}");
    change["sha256"] = dry["content"][0]["sha256"].clone();
    write(dir, &json!([change]), false)["content"][0]["version"].as_u64().unwrap()
}

/// All files below a folder with their content.
fn files(folder: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut all = BTreeMap::new();
    let mut open = vec![folder.to_owned()];
    while let Some(next) = open.pop() {
        for entry in fs::read_dir(next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                open.push(path);
            } else {
                let name = path.strip_prefix(folder).unwrap().to_str().unwrap().replace('\\', "/");
                all.insert(name, fs::read(&path).unwrap());
            }
        }
    }
    all
}

const PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0,
    1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1F, 0x15, 0xC4, 0x89, 0, 0, 0, 13, b'I', b'D', b'A', b'T',
    0x78, 0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0xF0, 0x1F, 0, 5, 0, 1, 0xFF, 0x89, 0x99, 0x3D, 0x1D, 0, 0,
    0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82,
];

/// A site with two pages and a picture. Returns the ids of the pages, and of the block with the text.
fn site(dir: &Path) -> (u64, u64, u64) {
    run(dir, &["new", "a.honk"]);
    run(dir, &["content", "create", "a.honk"]);
    fs::write(dir.join("a.png"), PNG).unwrap();
    write(
        dir,
        &json!([
            { "op": "set_type", "name": "page", "definition": {
                "document": true, "slots": [{ "name": "main" }],
                "settings": [{ "name": "title", "type": "text" }],
                "head": { "title": "title", "lang": "en" }, "template": [{ "slot": "main" }] } },
            { "op": "set_type", "name": "text", "definition": {
                "settings": [{ "name": "text", "type": "text" }, { "name": "picture", "type": "media" }],
                "template": [
                    { "tag": "p", "children": [{ "value": "text" }] },
                    { "tag": "img", "attributes": { "src": { "value": "picture" } } }] } },
            { "op": "insert", "collection": "content_media", "record": { "name": "logo", "alt": "Logo" } },
        ]),
        false,
    );
    run(dir, &["file", "put", "a.honk", "content_media", "1", "file", "a.png"]);
    let page = |path: &str, text: &str| {
        json!({ "op": "add_document", "path": path, "block": {
            "type": "page", "settings": { "title": path }, "slots": { "main": [
                { "type": "text", "settings": { "text": text, "picture": 1 } }] } } })
    };
    let done =
        write(dir, &json!([page("index", "Hello"), page("blog/first", "</script>&")]), false);
    let id = |i: usize| done["content"][i]["document"].as_u64().unwrap();
    (id(0), id(1), done["content"][0]["blocks"][1].as_u64().unwrap_or(id(0)))
}

#[test]
fn the_folder_is_the_published_site_and_a_second_run_writes_only_changes() {
    let dir = directory("content-folder");
    let (first, second, _) = site(&dir);
    let to_folder = ["content", "publish", "a.honk", "--to", "out"];
    refuse(&dir, &to_folder, "nothing is published yet");
    let version = publish(&dir, &[first, second], None);
    let text = run(&dir, &to_folder);
    assert!(text.contains("2 pages, 5 new or changed files, 0 removed"), "{text}");

    let all = files(&dir.join("out"));
    let media: Vec<&String> = all.keys().filter(|name| name.starts_with("media/")).collect();
    let [media] = media[..] else { panic!("{media:?}") };
    let names: Vec<&str> = all.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        [
            "blog/first.html",
            "blog/first.json",
            "content.list.json",
            "index.html",
            "index.json",
            media
        ]
    );
    let html = String::from_utf8(all["index.html"].clone()).unwrap();
    assert!(html.contains("<p>Hello</p>") && html.contains(&format!("/{media}")), "{html}");
    // A website can put the JSON into a script of its page.
    let data = String::from_utf8(all["blog/first.json"].clone()).unwrap();
    assert!(!data.contains(['<', '&']) && data.contains("\\u003c/script"), "{data}");
    let html = String::from_utf8(all["blog/first.html"].clone()).unwrap();
    assert!(html.contains("<p>&lt;/script&gt;&amp;"), "{html}");
    let list: Json = serde_json::from_slice(&all["content.list.json"]).unwrap();
    assert_eq!((&list["version"], &list["pages"][1]["path"]), (&json!(version), &json!("index")));

    // The same version gives the same bytes, and nothing is written.
    assert!(run(&dir, &to_folder).contains("0 new or changed files, 0 removed"));
    assert_eq!(files(&dir.join("out")), all);

    // A file that somebody changed gets its content again, and another file stays.
    fs::write(dir.join("out/index.html"), "changed").unwrap();
    fs::write(dir.join("out/robots.txt"), "mine").unwrap();
    write(&dir, &json!([{ "op": "delete_document", "document": second, "seen": 1 }]), false);
    publish(&dir, &[second], Some(version));
    let text = run(&dir, &to_folder);
    assert!(text.contains("1 pages, 1 new or changed files, 2 removed"), "{text}");
    let now = files(&dir.join("out"));
    assert_eq!(now["index.html"], all["index.html"]);
    assert_eq!(now["robots.txt"], b"mine");
    assert!(!dir.join("out/blog").exists() && !dir.join("out/.honk-new").exists());

    // An earlier version is still there.
    let old = version.to_string();
    run(&dir, &[&to_folder[..], &["--site-version", &old]].concat());
    fs::remove_file(dir.join("out/robots.txt")).unwrap();
    assert_eq!(files(&dir.join("out")), all);
    let text = run(&dir, &["check", "a.honk"]);
    assert!(text.contains("1 documents with 2 blocks, and 2 versions"), "{text}");
}

#[cfg(unix)]
#[test]
fn the_command_follows_no_link_and_replaces_no_file_of_another_program() {
    let dir = directory("content-links");
    let (first, second, _) = site(&dir);
    publish(&dir, &[first, second], None);
    let to_folder = ["content", "publish", "a.honk", "--to", "out"];
    let outside = dir.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("first.html"), "mine").unwrap();
    let out = dir.join("out");
    let is_untouched = || {
        assert_eq!(files(&outside), BTreeMap::from([("first.html".into(), b"mine".to_vec())]));
    };

    // A folder, a file and the folder for new files that are links.
    fs::create_dir(&out).unwrap();
    symlink(&outside, out.join("blog")).unwrap();
    refuse(&dir, &to_folder, "blog is a link");
    fs::remove_file(out.join("blog")).unwrap();
    symlink(outside.join("first.html"), out.join("index.html")).unwrap();
    refuse(&dir, &to_folder, "index.html is a link");
    fs::remove_file(out.join("index.html")).unwrap();
    symlink(&outside, out.join(".honk-new")).unwrap();
    refuse(&dir, &to_folder, ".honk-new is a link");
    fs::remove_file(out.join(".honk-new")).unwrap();
    is_untouched();
    assert!(files(&out).is_empty());

    fs::write(out.join("index.html"), "mine").unwrap();
    refuse(&dir, &to_folder, "is not from this command");
    assert_eq!(files(&out), BTreeMap::from([("index.html".into(), b"mine".to_vec())]));
    fs::remove_file(out.join("index.html")).unwrap();

    // The size is a limit for the complete site, and nothing is written.
    refuse(&dir, &[&to_folder[..], &["--max-size", "0"]].concat(), "larger than the limit");
    assert!(files(&out).is_empty());

    // A list from somebody else cannot name a file outside of the site.
    for name in
        ["../outside/first.html", "/etc/passwd", ".htaccess", "a/../../b.html", "media/x.png"]
    {
        let list = json!({ "files": [{ "name": name, "bytes": 1, "sha256": "" }] });
        fs::write(out.join("content.list.json"), list.to_string()).unwrap();
        refuse(&dir, &to_folder, "is not a name for a file of the site");
    }
    fs::remove_file(out.join("content.list.json")).unwrap();
    run(&dir, &to_folder);

    // After the run, a folder becomes a link. The old files behind it stay.
    fs::remove_dir_all(out.join("blog")).unwrap();
    symlink(&outside, out.join("blog")).unwrap();
    refuse(&dir, &to_folder, "blog is a link");
    is_untouched();
}

#[test]
fn a_run_after_a_power_cut_goes_on() {
    let dir = directory("content-power");
    let (first, second, _) = site(&dir);
    let version = publish(&dir, &[first, second], None);
    let to_folder = ["content", "publish", "a.honk", "--to", "out"];
    run(&dir, &to_folder);
    let all = files(&dir.join("out"));

    // The state after some files moved: the list is still an old one, and the second list has all names.
    let out = dir.join("out");
    let list: Json = serde_json::from_slice(&all["content.list.json"]).unwrap();
    fs::remove_file(out.join("content.list.json")).unwrap();
    fs::remove_file(out.join("blog/first.html")).unwrap();
    // After a power cut, a file can be there without its content.
    fs::write(out.join("index.html"), "").unwrap();
    fs::create_dir(out.join(".honk-new")).unwrap();
    fs::write(out.join(".honk-new/0"), "part").unwrap();
    fs::write(
        out.join(".honk-new/content.list.json"),
        json!({ "files": list["files"] }).to_string(),
    )
    .unwrap();
    run(&dir, &to_folder);
    assert_eq!(files(&out), all);

    // Another version, and the run before stopped after it wrote a page that is not in this one.
    write(&dir, &json!([{ "op": "delete_document", "document": second, "seen": 1 }]), false);
    publish(&dir, &[second], Some(version));
    fs::remove_file(out.join("content.list.json")).unwrap();
    fs::create_dir(out.join(".honk-new")).unwrap();
    fs::write(
        out.join(".honk-new/content.list.json"),
        json!({ "files": list["files"] }).to_string(),
    )
    .unwrap();
    run(&dir, &to_folder);
    assert!(!out.join("blog").exists() && out.join("index.html").exists());
}

/// The JSON examples and commands of the guide work, one after the other.
#[test]
fn the_guide_shows_what_the_command_does() {
    let guide = include_str!("../../../docs/website.md");
    let dir = directory("content-guide");
    run(&dir, &["new", "a.honk"]);
    run(&dir, &["content", "create", "a.honk"]);
    let examples: Vec<Json> = guide
        .split("\n```json\n")
        .skip(1)
        .map(|rest| serde_json::from_str(rest.split("\n```").next().unwrap()).unwrap())
        .collect();
    let [types, page, change, into_box, links, remove, shared] = &examples[..] else {
        panic!("{}", examples.len())
    };
    write(&dir, types, false);
    write(&dir, page, false);
    let outline = || {
        let ask = r#"{"ask": "outline", "path": "index"}"#;
        let answer: Json =
            serde_json::from_str(&run(&dir, &["content", "read", "a.honk", ask])).unwrap();
        answer["outline"].as_str().unwrap().trim_end().to_owned()
    };
    let (_, shown) = guide.split_once("```text\n").unwrap();
    assert_eq!(outline(), shown.split("\n```").next().unwrap());
    write(&dir, change, false);
    assert!(outline().ends_with("3 main: hero \"Open from 7\""), "{}", outline());
    let new_type = json!({ "op": "set_type", "name": "box", "definition": {
        "slots": [{ "name": "main" }], "settings": [{ "name": "plot", "type": "file" }],
        "template": [{ "tag": "div", "attributes": { "data-plot": { "value": "plot" } },
            "children": [{ "slot": "main" }] }] } });
    write(&dir, &json!([new_type]), false);
    let done = write(&dir, into_box, false);
    let new = &done["content"][0]["names"]["new"];
    let boxed =
        format!("  {new} main: box\n    2 main: hero \"Fresh bread every day\"\n    3 main:");
    assert!(outline().contains(&boxed), "{}", outline());

    // A page that somebody uploaded goes to the folder without its ending.
    let plot = "<script>alert(1)</script>";
    fs::write(dir.join("plot.html"), plot).unwrap();
    let file =
        json!({ "op": "insert", "collection": "content_media", "record": { "name": "plot" } });
    write(&dir, &json!([file]), false);
    run(&dir, &["file", "put", "a.honk", "content_media", "1", "file", "plot.html"]);
    let set = json!({ "op": "set_block", "block": new, "seen": 3, "settings": { "plot": 1 } });
    write(&dir, &json!([set]), false);
    publish(&dir, &[1], None);
    run(
        &dir,
        &["content", "publish", "a.honk", "--to", "public", "--origin", "https://example.com"],
    );
    let all = files(&dir.join("public"));
    let (name, content) = all.iter().find(|(name, _)| name.starts_with("media/")).unwrap();
    assert!(name.ends_with(".bin") && content == plot.as_bytes(), "{name}");
    let html = fs::read_to_string(dir.join("public/index.html")).unwrap();
    assert!(
        html.contains(&format!("<div data-plot=\"/{name}\">"))
            && html.contains("<h1>Fresh bread every day</h1>")
            && !html.contains("Read more"),
        "{html}"
    );

    // The shared settings and the group.
    let done = write(&dir, shared, false);
    assert_eq!(done["content"][0]["settings"], "space", "{done}");
    let html = run(&dir, &["content", "read", "a.honk", r#"{"ask": "preview", "document": 1}"#]);
    let html = serde_json::from_str::<Json>(&html).unwrap()["html"].clone();
    let card = r#"<div style="--top:8;--bottom:4;"><a href="/order">Order</a></div>"#;
    assert!(html.as_str().unwrap().contains(card), "{html}");

    // The rich text and each question of the guide.
    let (_, rich) = guide.split_once("as data: `").unwrap();
    let rich: Json = serde_json::from_str(rich.split('`').next().unwrap()).unwrap();
    let story = json!({ "op": "set_type", "name": "story", "definition": {
        "settings": [{ "name": "body", "type": "rich" }], "template": [{ "value": "body" }] } });
    let block = json!({ "type": "story", "settings": { "body": rich } });
    let add = json!({ "op": "add_blocks", "at": { "into": 1, "slot": "main" }, "blocks": [block] });
    write(&dir, &json!([story, add]), false);
    for more in [
        json!({ "ask": "documents", "prefix": "in" }),
        json!({ "ask": "block", "block": 2 }),
        json!({ "ask": "draft", "document": 1 }),
        json!({ "ask": "preview", "document": 1 }),
        json!({ "ask": "find", "words": "bread", "type": "hero", "document": 1 }),
        json!({ "ask": "changes", "document": 1 }),
        json!({ "ask": "types", "names": ["hero"], "schema": true }),
        json!({ "ask": "settings" }),
        json!({ "ask": "settings", "names": ["space"] }),
        json!({ "ask": "versions" }),
        json!({ "ask": "version" }),
        json!({ "ask": "pages", "path": "index" }),
    ] {
        run(&dir, &["content", "read", "a.honk", &more.to_string()]);
    }

    // Two pages that link to each other, and one that leaves the site with the link to it.
    let linked = json!({ "op": "set_type", "name": "linked", "definition": {
        "document": true, "settings": [{ "name": "next", "type": "document" }] } });
    write(&dir, &json!([linked]), false);
    let links = links.to_string().replace("\"page\"", "\"linked\"");
    let done = write(&dir, &serde_json::from_str(&links).unwrap(), false);
    let id = |i: usize| done["content"][i]["document"].as_u64().unwrap();
    let (one, two, start) = (id(0), id(1), &done["content"][0]["names"]["start"]);
    let live = publish(&dir, &[one, two], Some(1));
    let cut = json!({ "op": "set_block", "block": start, "seen": 1, "settings": { "next": null } });
    write(&dir, &json!([cut]), false);
    let mut remove = remove[0].clone();
    (remove["documents"], remove["remove"]) = (json!([one]), json!([two]));
    remove["expected"] = live.into();
    let dry = write(&dir, &json!([remove]), true);
    assert!(dry.to_string().contains("\"still_in\":[2]"), "{dry}");
    remove["sha256"] = dry["content"][0]["sha256"].clone();
    write(&dir, &json!([remove]), false);

    let (_, uses) = guide.split_once("```text\ncontent_uses").unwrap();
    let uses = uses.split("\n```").next().unwrap().replace('7', "1");
    let answer = run(&dir, &["query", "a.honk", &format!("content_uses{uses}")]);
    assert!(answer.contains("\"index\""), "{answer}");
}
