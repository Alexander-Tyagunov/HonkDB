//! Pages with hostile values. The renderer gets them without the checks of a write, so it must be safe
//! on its own.

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

use honk_content::{BlockType, Document, Page, Picture, PublicBlock, Site};
use serde_json::{Map, Value as Json, json};

pub struct Random(pub u64);

impl Random {
    pub fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }

    fn text(&mut self) -> String {
        const PARTS: [&str; 32] = [
            "<script>alert(1)</script>",
            "\"",
            "'",
            "<",
            ">",
            "&",
            "&lt;",
            "&#x3c;",
            "&#60",
            "-->",
            "<!--",
            "]]>",
            "</p>",
            "</section>",
            "</title>",
            " onload=x",
            "javascript:alert(1)",
            "\0",
            "\r\n",
            "\n",
            "\u{2028}",
            "é",
            "<svg/onload=1>",
            "&quot",
            "=",
            "`",
            "/",
            "x",
            "https://a.example/?a=1&b=\"",
            "\t",
            "<plaintext>",
            "${x}{{x}}",
        ];
        (0..=self.below(5)).map(|_| PARTS[self.below(PARTS.len() as u64) as usize]).collect()
    }
}

/// The types: together they use each kind of node and of attribute.
pub static TYPES: LazyLock<BTreeMap<String, Arc<BlockType>>> = LazyLock::new(types);

fn types() -> BTreeMap<String, Arc<BlockType>> {
    let text = |name: &str| json!({ "name": name, "type": "text" });
    let types = json!({
        "page": {
            "document": true,
            "settings": [text("title"), text("summary"), { "name": "picture", "type": "media" },
                { "name": "footer", "type": "document" }],
            "slots": [{ "name": "main" }],
            "head": { "title": "title", "description": "summary", "image": "picture", "lang": "en",
                "styles": ["/site.css"], "scripts": ["/site.js"] },
            "template": [{ "tag": "main", "children": [{ "slot": "main" }] }, { "document": "footer" }]
        },
        "footer": {
            "document": true, "settings": [text("title")], "slots": [{ "name": "main" }],
            "template": [{ "tag": "footer", "children": [{ "value": "title" }, { "slot": "main" }] }]
        },
        "section": {
            "settings": [text("title"), { "name": "look", "type": "choice", "choices": ["a", "b"] },
                { "name": "accent", "type": "color" }, { "name": "gap", "type": "length" },
                { "name": "count", "type": "number" }],
            "slots": [{ "name": "left" }, { "name": "right" }],
            "template": [{ "tag": "section", "anchor": true, "class": ["s s-", { "value": "look" }],
                "style": { "--accent": "accent", "--gap": "gap", "--count": "count" },
                "attributes": { "title": { "value": "title" }, "data-x": ["a ", { "value": "title" }], "hidden": "" },
                "children": [
                    { "if": "title", "then": [{ "tag": "h2", "children": [{ "value": "title" }] }], "else": ["- "] },
                    { "tag": "nav", "children": [{ "each_block": "right", "children": [
                        { "tag": "a", "attributes": { "href": { "value": "item.url" } }, "children": [{ "value": "item.title" }] }] }] },
                    { "if": "look", "is": "a", "then": [{ "slot": "left" }], "else": [{ "tag": "div", "children": [{ "slot": "left" }] }] },
                    { "slot": "right" }] }]
        },
        "text": {
            "settings": [text("title"), { "name": "url", "type": "url" }, { "name": "body", "type": "rich" },
                { "name": "day", "type": "date" },
                { "name": "more", "type": "group", "items": [text("title"), { "name": "in", "type": "group",
                    "items": [text("title"), { "name": "url", "type": "url" }] }] }],
            "template": [{ "tag": "p", "children": [{ "tag": "a",
                "attributes": { "href": { "value": "url" }, "aria-label": { "value": "title" } }, "children": [{ "value": "title" }] }] },
                { "value": "body" }, { "tag": "time", "attributes": { "datetime": { "value": "day" } } },
                { "tag": "pre", "children": [{ "value": "title" }] },
                { "if": "more.in", "then": [{ "tag": "a", "attributes": { "href": { "value": "more.in.url" },
                    "title": { "value": "more.title" } }, "children": [{ "value": "more.in.title" }] }] }]
        },
        "picture": {
            "settings": [text("title"), { "name": "picture", "type": "media" }],
            "template": [{ "tag": "img", "attributes": { "src": { "value": "picture" }, "alt": { "value": "title" }, "loading": "lazy" } },
                { "tag": "img", "attributes": { "src": { "value": "picture" } } }, { "tag": "br" }]
        },
        "list": {
            "settings": [text("title"), { "name": "items", "type": "list", "items": [text("title"),
                { "name": "to", "type": "document" },
                { "name": "links", "type": "list", "items": [text("title"), { "name": "url", "type": "url" }] }] }],
            "template": [{ "tag": "ul", "children": [{ "each": "items", "children": [{ "tag": "li", "children": [
                { "value": "item.title" }, { "value": "title" },
                { "tag": "a", "attributes": { "href": { "value": "item.to" } } },
                { "each": "item.links", "children": [{ "tag": "a", "attributes": { "href": { "value": "item.url" } },
                    "children": [{ "value": "item.title" }, " "] }] }] }] }] }]
        }
    });
    let read = |(name, json): (&String, &Json)| {
        (name.clone(), Arc::new(BlockType::new(name, json).unwrap()))
    };
    types.as_object().unwrap().iter().map(read).collect()
}

impl Random {
    fn values(&mut self, kind: &str) -> Map<String, Json> {
        let mut out = Map::new();
        for name in ["title", "summary", "url", "day", "look", "accent", "gap", "count"] {
            match self.below(8) {
                0 => {}
                // A value of the wrong type, from a damaged file.
                1 => {
                    out.insert(name.into(), json!({ "x": [self.text()] }));
                }
                _ => {
                    out.insert(name.into(), self.text().into());
                }
            }
        }
        for name in ["picture", "footer"] {
            out.insert(name.into(), (1 + self.below(3)).into());
        }
        if self.below(2) == 0 {
            let piece = |r: &mut Self| json!({ "text": r.text(), "marks": ["strong", r.text(), "em"], "url": r.text(), "document": r.below(4) });
            let kinds = ["p", "code", "h2", "quote", "<script>"];
            out.insert(
                "body".into(),
                json!([
                { "type": kinds[self.below(5) as usize], "text": [self.text(), piece(self)] },
                { "type": "ul", "items": [[self.text()], [piece(self)]] }]),
            );
        }
        let inner = json!({ "title": self.text(), "url": self.text() });
        let group = [
            json!(self.text()),
            json!({ "title": self.text(), "in": inner }),
            json!({ "in": [inner] }),
        ];
        out.insert("more".into(), group[self.below(3) as usize].clone());
        if kind == "list" {
            let items = (0..self.below(4)).map(|_| {
                let links =
                    (0..self.below(4)).map(|_| json!({ "title": self.text(), "url": self.text() }));
                let links: Vec<_> = links.collect();
                json!({ "title": self.text(), "to": self.below(4), "links": links })
            });
            let items: Vec<_> = items.collect();
            out.insert("items".into(), items.into());
        }
        out
    }

    /// A document with up to this many blocks.
    pub fn document(&mut self, kind: &str, most: u64) -> Vec<PublicBlock> {
        let block = |id, kind: &str, settings| PublicBlock {
            id,
            kind: kind.into(),
            parent: None,
            slot: None,
            settings,
        };
        let mut blocks = vec![block(1, kind, self.values(kind))];
        for id in 2..2 + self.below(most) {
            let parents: Vec<_> = blocks
                .iter()
                .filter(|b| ["page", "footer", "section"].contains(&b.kind.as_str()))
                .collect();
            let parent = parents[self.below(parents.len() as u64) as usize];
            let slot = if parent.kind == "section" {
                ["left", "right"][self.below(2) as usize]
            } else {
                "main"
            };
            let parent = Some(parent.id);
            let kind = ["section", "text", "picture", "list"][self.below(4) as usize];
            blocks.push(PublicBlock {
                parent,
                slot: Some(slot.into()),
                ..block(id, kind, self.values(kind))
            });
        }
        blocks
    }
}

/// The same document with harmless texts that make the same choices in a template.
pub fn harmless(blocks: &[PublicBlock]) -> Vec<PublicBlock> {
    fn go(value: &mut Json, name: &str) {
        match value {
            Json::Object(map) => map.iter_mut().for_each(|(name, value)| go(value, name)),
            Json::Array(list) => list.iter_mut().for_each(|value| go(value, name)),
            // Only a good address makes a link, and the type of a part is no text.
            Json::String(text)
                if !text.is_empty()
                    && !["url", "type", "marks", "accent", "gap", "look"].contains(&name) =>
            {
                *text = "x".into();
            }
            _ => {}
        }
    }
    let mut blocks = blocks.to_vec();
    for block in &mut blocks {
        block.settings.iter_mut().for_each(|(name, value)| go(value, name));
    }
    blocks
}

pub fn page(page: Vec<PublicBlock>, footer: Vec<PublicBlock>) -> Page {
    let picture = |alt: &str| Picture {
        sha256: "ab".repeat(32),
        ending: "png".into(),
        width: 4,
        height: 3,
        alt: alt.into(),
    };
    let media: BTreeMap<_, _> = [(1, picture("\"><script>")), (2, picture("x"))].into();
    let documents: BTreeMap<_, _> = [page, footer.clone(), footer.clone(), footer]
        .into_iter()
        .enumerate()
        .map(|(i, blocks)| {
            (i as u64, Arc::new(Document::new(TYPES.clone(), blocks, media.clone()).unwrap()))
        })
        .collect();
    let paths = [(0, "index".to_owned()), (1, "a".to_owned()), (2, "b/c".to_owned())].into();
    Site { documents: &documents, paths: &paths, origin: Some("https://site.example") }
        .page(0)
        .unwrap()
}

/// The limit for the visits of a page: for each block T * (1 + items + children).
pub fn limit(blocks: &[PublicBlock], types: &BTreeMap<String, Arc<BlockType>>) -> u64 {
    fn items(value: &Json) -> u64 {
        match value {
            Json::Object(map) => {
                ["items", "links"].iter().filter_map(|n| map.get(*n)).map(items).sum()
            }
            Json::Array(list) => list.iter().map(|item| 1 + items(item)).sum(),
            _ => 0,
        }
    }
    let of = |block: &PublicBlock| {
        let size = types[&block.kind].template.as_ref().unwrap().size() as u64;
        let children = blocks.iter().filter(|child| child.parent == Some(block.id)).count() as u64;
        size * (1 + items(&Json::Object(block.settings.clone())) + children)
    };
    blocks.iter().map(of).sum()
}
