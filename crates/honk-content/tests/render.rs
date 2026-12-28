//! The renderer: hostile values, the limit of the work, and what a template cannot do.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common {
    pub mod hostile;
}

use std::collections::BTreeMap;
use std::sync::Arc;

use common::hostile::{Random, TYPES, harmless, limit, page};
use honk_content::{BlockType, Document, MAX_BLOCKS, PublicBlock, Site};
use serde_json::{Map, Value as Json, json};

/// The elements with the names of their attributes, and the text between them. It is strict: this HTML
/// has only quoted attributes and no other `<` or `>`.
fn read(html: &str) -> (Vec<String>, String) {
    let (mut tags, mut text, mut rest) = (Vec::new(), String::new(), html);
    while let Some(start) = rest.find('<') {
        assert!(!rest[..start].contains(['>', '"', '\'']), "{}", &rest[..start]);
        text.push_str(&rest[..start]);
        rest = &rest[start + 1..];
        let mut tag = String::new();
        loop {
            let end = rest.find(['>', '"']).unwrap();
            assert!(!rest[..end].contains(['<', '\'']), "{}", &rest[..end]);
            tag.push_str(&rest[..end]);
            let is_quote = rest.as_bytes()[end] == b'"';
            rest = &rest[end + 1..];
            if !is_quote {
                break;
            }
            let end = rest.find('"').unwrap();
            assert!(!rest[..end].contains(['<', '>', '\'']), "{}", &rest[..end]);
            rest = &rest[end + 1..];
        }
        tags.push(tag);
    }
    text.push_str(rest);
    (tags, text)
}

#[test]
fn a_hostile_value_makes_no_element_and_no_attribute() {
    let mut random = Random(88_172_645_463_325_252);
    let mut closest = 0.0_f64;
    for _ in 0..2000 {
        let (main, footer) = (random.document("page", 20), random.document("footer", 5));
        let made = page(main.clone(), footer.clone());
        let same = page(harmless(&main), harmless(&footer));
        assert_eq!(read(&made.html).0, read(&same.html).0, "{}", made.html);
        let most = (limit(&main, &TYPES) + limit(&footer, &TYPES)) as usize;
        assert!(made.visits <= most, "{} of {most}", made.visits);
        closest = closest.max(made.visits as f64 / most as f64);
        let links = made.html.split(" href=\"").skip(1);
        for link in links.map(|rest| &rest[..rest.find('"').unwrap()]) {
            assert!(link.starts_with("https://") || link.starts_with('/'), "{link}");
            assert!(!link.starts_with("//"), "{link}");
        }
    }
    // The limit is not far away, so the test would see a loop that runs too often.
    assert!(closest > 0.6, "{closest}");
}

fn refuse(name: &str, definition: &Json, part: &str) {
    let error = BlockType::new(name, definition).unwrap_err().to_string();
    assert!(error.contains(part), "{error}");
}

#[test]
fn a_template_cannot_make_a_script_or_too_much_work() {
    let with = |template: Json| {
        json!({ "settings": [{ "name": "title", "type": "text" }, { "name": "secret", "type": "text", "private": true },
            { "name": "raw", "type": "data" }, { "name": "url", "type": "url" }, { "name": "picture", "type": "media" },
            { "name": "a", "type": "list", "items": [{ "name": "b", "type": "list", "items": [{ "name": "x", "type": "text" }] }] },
            { "name": "c", "type": "list", "items": [{ "name": "x", "type": "text" }] },
            { "name": "g", "type": "group", "items": [{ "name": "x", "type": "text" },
                { "name": "hint", "type": "text", "private": true }] },
            { "name": "h", "type": "group", "private": true, "items": [{ "name": "x", "type": "text" }] }],
            "slots": [{ "name": "main" }], "template": template })
    };
    for tag in [
        "script",
        "style",
        "iframe",
        "svg",
        "math",
        "title",
        "textarea",
        "noscript",
        "template",
        "object",
        "form",
        "input",
        "base",
        "link",
        "meta",
        "xmp",
        "plaintext",
        "SCRIPT",
        "x-y",
        "a b",
    ] {
        refuse("t", &with(json!([{ "tag": tag }])), "unknown element");
    }
    let attribute = |tag: &str, name: &str, value: Json| {
        with(json!([{ "tag": tag, "attributes": { name: value } }]))
    };
    for (tag, name) in [
        ("p", "onclick"),
        ("p", "style"),
        ("p", "id"),
        ("a", "target"),
        ("p", "href"),
        ("a", "HREF"),
        ("img", "srcset"),
        ("p", "data-"),
        ("p", "data-a b"),
        ("p", "data-x=\"y"),
        ("p", "aria-A"),
        ("button", "type"),
        ("p", "class"),
    ] {
        refuse("t", &attribute(tag, name, "x".into()), "cannot have it here");
    }
    refuse("t", &attribute("a", "href", "javascript:x".into()), "not a valid address");
    refuse(
        "t",
        &attribute("a", "href", json!({ "value": "title" })),
        "this place needs: url, document",
    );
    refuse(
        "t",
        &attribute("img", "src", "https://other.example/x.png".into()),
        "comes from this site",
    );
    refuse("t", &attribute("img", "src", json!({ "value": "url" })), "this place needs: media");
    for (template, part) in [
        (json!([{ "value": "secret" }]), "private"),
        (json!([{ "if": "secret" }]), "private"),
        (json!([{ "value": "raw" }]), "data"),
        (json!([{ "value": "titel" }]), "did you mean 'title'?"),
        (json!([{ "value": "item.x" }]), "outside an each"),
        (json!([{ "value": "g.hint" }]), "private"),
        (json!([{ "value": "h.x" }]), "private"),
        (json!([{ "if": "h" }]), "private"),
        (json!([{ "value": "g" }]), "group"),
        (json!([{ "value": "g.y" }]), "did you mean 'x'?"),
        (json!([{ "value": "g." }]), "''"),
        (json!([{ "value": "title.x" }]), "no group"),
        (json!([{ "value": "a.b" }]), "no group"),
        (json!([{ "each": "g", "children": [] }]), "list"),
        (
            json!([{ "each_block": "main", "children": [{ "value": "item.a.b.c.d.e.f" }] }]),
            "too many parts",
        ),
        (json!([{ "slot": "main" }, { "slot": "main" }]), "more than once"),
        (
            json!([{ "slot": "main" }, { "if": "title", "then": [{ "slot": "main" }] }]),
            "more than once",
        ),
        (json!([{ "each": "a", "children": [{ "slot": "main" }] }]), "inside an each"),
        (json!([{ "each": "a", "children": [{ "each": "c" }] }]), "very large"),
        (json!([{ "each_block": "main", "children": [{ "each": "c" }] }]), "very large"),
        (json!([{ "each": "a", "children": [{ "each_block": "main" }] }]), "inside an each"),
        (
            json!([{ "tag": "p", "class": { "value": "title" } }]),
            "this place needs: choice, number",
        ),
        (json!([{ "tag": "p", "style": { "color": "title" } }]), "variables"),
        (json!([{ "tag": "p", "style": { "--x": "title" } }]), "this place needs: color"),
        (json!([{ "tag": "br", "children": ["x"] }]), "no content"),
        (json!([{ "tag": "p", "html": "<b>" }]), "unknown part"),
        (json!([{ "html": "<b>" }]), "is not a node"),
        (json!(vec!["x"; 2001]), "more than 2000 nodes"),
    ] {
        refuse("t", &with(template), part);
    }
    let deep = (0..40).fold(json!(["x"]), |inner, _| json!([{ "tag": "p", "children": inner }]));
    refuse("t", &with(deep), "levels");
    BlockType::new("t", &with(json!([{ "each": "a", "children": [{ "each": "item.b", "children": [{ "value": "item.x" }] }] },
        { "if": "title", "then": [{ "slot": "main" }], "else": [{ "slot": "main" }] }]))).unwrap();
}

/// A chain of documents that each show the next one two times: 2^20 copies.
#[test]
fn many_uses_of_a_document_stop_at_the_limit() {
    let kind = json!({ "document": true, "settings": [{ "name": "next", "type": "document" }],
        "template": ["x", { "document": "next" }, { "document": "next" }] });
    let types: BTreeMap<_, _> =
        [("twice".to_owned(), Arc::new(BlockType::new("twice", &kind).unwrap()))].into();
    let document = |next: Option<u64>| {
        let settings: Map<_, _> =
            next.map(|next| ("next".to_owned(), next.into())).into_iter().collect();
        let block = PublicBlock { id: 1, kind: "twice".into(), parent: None, slot: None, settings };
        Arc::new(Document::new(types.clone(), vec![block], BTreeMap::new()).unwrap())
    };
    let documents: BTreeMap<_, _> =
        (0..=20).map(|i| (i, document((i < 20).then_some(i + 1)))).collect();

    let site = Site { documents: &documents, paths: &BTreeMap::new(), origin: None };
    let error = site.part(0).unwrap_err().to_string();
    assert!(error.contains(&MAX_BLOCKS.to_string()), "{error}");
    assert_eq!(site.part(19).unwrap().shows, [20, 20]);
    assert_eq!(site.part(8).unwrap().html.len(), (1 << 13) - 1);
}

#[test]
fn a_page_has_the_values_in_their_places() {
    let block =
        |id, kind: &str, parent: Option<u64>, slot: Option<&str>, settings: Json| PublicBlock {
            id,
            kind: kind.into(),
            parent,
            slot: slot.map(str::to_owned),
            settings: settings.as_object().unwrap().clone(),
        };
    let main = vec![
        block(
            1,
            "page",
            None,
            None,
            json!({ "title": "A & B", "summary": "Short", "picture": 2, "footer": 1 }),
        ),
        block(
            2,
            "section",
            Some(1),
            Some("main"),
            json!({ "title": "Work", "look": "a", "accent": "#ABC", "gap": "1.50rem" }),
        ),
        block(
            3,
            "text",
            Some(2),
            Some("right"),
            json!({ "title": "Go", "url": "/x", "day": "2026-12-27",
            "body": [{ "type": "p", "text": ["Hi ", { "text": "you", "marks": ["em"], "document": 2 }] }] }),
        ),
        block(4, "picture", Some(2), Some("left"), json!({ "picture": 2 })),
    ];
    let html = page(main, vec![block(1, "footer", None, None, json!({ "title": "End" }))]).html;
    let picture = "ab".repeat(32);
    let body = format!(
        "<main><section class=\"s s-a\" title=\"Work\" data-x=\"a Work\" hidden=\"\" id=\"b2\" style=\"--accent:#abc;--gap:1.5rem;\">\
         <h2>Work</h2><nav><a href=\"/x\">Go</a></nav>\
         <img src=\"/media/{picture}.png\" width=\"4\" height=\"3\" alt=\"\" loading=\"lazy\">\
         <img src=\"/media/{picture}.png\" width=\"4\" height=\"3\" alt=\"x\"><br>\
         <p><a href=\"/x\" aria-label=\"Go\">Go</a></p><p>Hi <a href=\"/b/c\"><em>you</em></a></p>\
         <time datetime=\"2026-12-27\"></time><pre>\nGo</pre></section></main><footer>End</footer>"
    );
    assert!(
        html.contains(&body.replace(" id=\"b2\"", "").replace("<section", "<section id=\"b2\"")),
        "{html}"
    );
    for part in [
        "<title>A &amp; B</title>",
        "<link rel=\"canonical\" href=\"https://site.example/\">",
        "<meta name=\"description\" content=\"Short\">",
        "<script src=\"/site.js\" defer></script>",
        &format!(
            "<meta property=\"og:image\" content=\"https://site.example/media/{picture}.png\">"
        ),
    ] {
        assert!(html.contains(part), "{part}\n{html}");
    }
}
