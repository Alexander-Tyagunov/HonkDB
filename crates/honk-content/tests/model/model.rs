//! The documents as trees in memory. It is slow and simple.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value as Json, json};

pub type Settings = Map<String, Json>;

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub id: u64,
    pub kind: String,
    /// Also the values that the type does not know any more.
    pub settings: Settings,
    pub slots: BTreeMap<String, Vec<Node>>,
    /// The time of the last change.
    pub changed: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Doc {
    pub path: Option<String>,
    pub root: Option<Node>,
    pub changed: u64,
    /// The time of the last change before this request.
    pub before: u64,
}

/// A public block: id, type, parent, slot, settings.
pub type Flat = Vec<(u64, String, Option<u64>, Option<String>, Settings)>;

#[derive(Clone, Debug, PartialEq)]
pub struct Public {
    pub path: String,
    pub blocks: Flat,
    /// The definitions of its types, and the files of its pictures.
    pub types: BTreeMap<String, Json>,
    pub files: BTreeMap<u64, Vec<u8>>,
}

#[derive(Clone)]
pub struct Model {
    pub types: BTreeMap<String, Json>,
    pub docs: BTreeMap<u64, Doc>,
    pub media: BTreeMap<u64, Vec<u8>>,
    pub versions: BTreeMap<u64, BTreeMap<u64, Public>>,
    pub live: Option<u64>,
    pub now: u64,
    /// The blocks that this request gave a name.
    pub names: BTreeMap<String, u64>,
    /// All drafts since the start, by the document and the revision.
    pub before: BTreeMap<(u64, u64), Flat>,
}

pub fn settings_of(definition: &Json) -> &[Json] {
    definition["settings"].as_array().unwrap()
}

/// The slots of the types: the name, the permitted types, and the most blocks.
fn slot(kind: &str, slot: &str) -> Option<(&'static [&'static str], usize)> {
    match (kind, slot) {
        ("page", "main") => Some((&[], 6)),
        ("part", "main") => Some((&["text", "show"], 3)),
        ("columns", "left") => Some((&["text", "show"], 3)),
        ("columns", "right") => Some((&[], 100)),
        _ => None,
    }
}

pub fn is_document(kind: &str) -> bool {
    matches!(kind, "page" | "part")
}

pub fn first_types() -> BTreeMap<String, Json> {
    let title = json!({ "name": "title", "type": "text", "max": 10 });
    let slots = |kind: &str, names: &[&str]| -> Json {
        let one = |name: &&str| {
            let (accepts, max) = slot(kind, name).unwrap();
            json!({ "name": name, "accepts": accepts, "max": max })
        };
        names.iter().map(one).collect()
    };
    let types = json!({
        "page": { "document": true, "settings": [title], "slots": slots("page", &["main"]),
            "head": { "title": "title", "lang": "en" }, "template": [{ "slot": "main" }] },
        "part": { "document": true, "settings": [title], "slots": slots("part", &["main"]),
            "template": [{ "tag": "footer", "children": [{ "slot": "main" }] }] },
        "columns": { "settings": [title], "slots": slots("columns", &["left", "right"]),
            "template": [{ "tag": "div", "children": [{ "slot": "left" }, { "slot": "right" }] }] },
        "show": { "settings": [{ "name": "document", "type": "document", "accepts": ["part"] }],
            "template": [{ "document": "document" }] },
        "text": text_type(0),
    });
    types.as_object().unwrap().clone().into_iter().collect()
}

/// The type `text` changes in the test.
pub fn text_type(variant: usize) -> Json {
    let mut settings = vec![
        json!({ "name": "title", "type": "text", "max": 10, "required": true }),
        json!({ "name": "note", "type": "text", "private": true }),
        json!({ "name": "picture", "type": "media" }),
    ];
    match variant {
        0 => {}
        1 => settings.push(json!({ "name": "more", "type": "number", "default": 7 })),
        _ => settings.push(json!({ "name": "more", "type": "number", "required": true })),
    }
    json!({ "settings": settings, "template": [
        { "tag": "p", "children": [{ "value": "title" }] },
        { "tag": "img", "attributes": { "src": { "value": "picture" } } }] })
}

impl Node {
    pub fn all<'a>(&'a self, out: &mut Vec<&'a Node>) {
        out.push(self);
        self.slots.values().flatten().for_each(|child| child.all(out));
    }

    pub fn find(&mut self, id: u64) -> Option<&mut Node> {
        if self.id == id {
            return Some(self);
        }
        self.slots.values_mut().flatten().find_map(|child| child.find(id))
    }

    pub fn parent_of(&mut self, id: u64) -> Option<(&mut Node, String, usize)> {
        let place = self.slots.iter().find_map(|(slot, list)| {
            list.iter().position(|child| child.id == id).map(|i| (slot.clone(), i))
        });
        if let Some((slot, i)) = place {
            return Some((self, slot, i));
        }
        self.slots.values_mut().flatten().find_map(|child| child.parent_of(id))
    }

    pub fn flat(
        &self,
        parent: Option<(u64, &str)>,
        types: &BTreeMap<String, Json>,
        public: bool,
        out: &mut Flat,
    ) {
        let mut settings = Settings::new();
        for setting in settings_of(&types[&self.kind]) {
            let name = setting["name"].as_str().unwrap();
            if public && setting["private"] == true {
                continue;
            }
            let default = setting.get("default").filter(|_| public);
            if let Some(value) = self.settings.get(name).or(default) {
                settings.insert(name.to_owned(), value.clone());
            }
        }
        let (parent, slot) = (parent.map(|p| p.0), parent.map(|p| p.1.to_owned()));
        out.push((self.id, self.kind.clone(), parent, slot, settings));
        for (slot, list) in &self.slots {
            list.iter().for_each(|child| child.flat(Some((self.id, slot)), types, public, out));
        }
    }
}

type Try<T> = Result<T, &'static str>;

impl Model {
    pub fn doc_of(&mut self, block: u64) -> Try<u64> {
        let has = |doc: &mut Doc| doc.root.as_mut().is_some_and(|root| root.find(block).is_some());
        self.docs.iter_mut().find_map(|(id, doc)| has(doc).then_some(*id)).ok_or("no block")
    }

    fn doc(&mut self, id: u64) -> Try<&mut Doc> {
        self.docs.get_mut(&id).filter(|doc| doc.path.is_some()).ok_or("no document")
    }

    fn values(&mut self, kind: &str, values: &Settings, is_complete: bool) -> Try<()> {
        let definition = self.types.get(kind).ok_or("no type")?.clone();
        let known = settings_of(&definition);
        for (name, value) in values {
            let setting =
                known.iter().find(|setting| setting["name"] == **name).ok_or("setting")?;
            let is_good = match setting["type"].as_str().unwrap() {
                _ if value.is_null() => true,
                "text" => value.as_str().is_some_and(|text| {
                    text.chars().count() as u64 <= setting["max"].as_u64().unwrap_or(10_000)
                }),
                "number" => value.is_number(),
                "media" => value.as_u64().is_some_and(|id| self.media.contains_key(&id)),
                _ => value.as_u64().is_some_and(|id| {
                    self.doc(id).is_ok_and(|doc| doc.root.as_ref().unwrap().kind == "part")
                }),
            };
            if !is_good {
                return Err("value");
            }
        }
        let is_missing = |setting: &Json| {
            let name = setting["name"].as_str().unwrap();
            setting["required"] == true && values.get(name).is_none_or(Json::is_null)
        };
        if is_complete && known.iter().any(is_missing) { Err("required") } else { Ok(()) }
    }

    fn new_node(&mut self, json: &Json, ids: &mut impl Iterator<Item = u64>) -> Try<Node> {
        let kind = json["type"].as_str().unwrap().to_owned();
        let settings = json["settings"].as_object().cloned().unwrap_or_default();
        self.values(&kind, &settings, true)?;
        let id = ids.next().unwrap_or(0);
        if let Some(name) = json["as"].as_str()
            && self.names.insert(name.to_owned(), id).is_some()
        {
            return Err("name");
        }
        let mut slots = BTreeMap::new();
        for (name, list) in json["slots"].as_object().into_iter().flatten() {
            let mut out: Vec<Node> = Vec::new();
            for child in list.as_array().unwrap() {
                out.push(self.new_node(child, ids)?);
                fits(&kind, name, &out[out.len() - 1].kind, out.len())?;
            }
            slots.insert(name.clone(), out);
        }
        let settings = settings.into_iter().filter(|(_, value)| !value.is_null()).collect();
        Ok(Node { id, kind, settings, slots, changed: self.now })
    }

    /// Puts nodes at a place of a document. An own node is out of the tree already.
    fn put(&mut self, doc: u64, at: &Json, nodes: Vec<Node>) -> Try<()> {
        let root = self.doc(doc)?.root.as_mut().unwrap();
        let (parent, slot, at) = if let Some(into) = at["into"].as_u64() {
            let parent = root.find(into).ok_or("place")?;
            let slot = at["slot"].as_str().unwrap().to_owned();
            let end = parent.slots.get(&slot).map_or(0, Vec::len);
            (parent, slot, end)
        } else {
            let sibling = at["before"].as_u64().or(at["after"].as_u64()).unwrap();
            let (parent, slot, at_sibling) = root.parent_of(sibling).ok_or("place")?;
            (parent, slot, at_sibling + usize::from(at["after"].is_u64()))
        };
        let kind = parent.kind.clone();
        let list = parent.slots.entry(slot.clone()).or_default();
        for (i, node) in nodes.into_iter().enumerate() {
            fits(&kind, &slot, &node.kind, list.len() + 1)?;
            list.insert(at + i, node);
        }
        Ok(())
    }

    /// `read` is the time when the client read, and `start` the time of its first own change.
    pub fn run(&mut self, op: &Json, read: u64, start: u64, answer: Option<&Json>) -> Try<()> {
        // The same request with ids and not with names. Without `seen`, the client read nothing.
        let mut op = op.clone();
        let read = if op.get("block").is_some_and(|b| !b.is_object()) && op.get("seen").is_none() {
            0
        } else {
            read
        };
        for place in ["/block", "/at/into", "/at/before", "/at/after"] {
            if let Some(value) = op.pointer_mut(place)
                && let Some(name) = value.as_str()
            {
                *value = (*self.names.get(name).ok_or("name")?).into();
            }
        }
        self.run_with_ids(&op, read, start, answer)
    }

    fn run_with_ids(&mut self, op: &Json, read: u64, start: u64, answer: Option<&Json>) -> Try<()> {
        let seen =
            |changed: u64| if changed <= read || changed >= start { Ok(()) } else { Err("seen") };
        let ids: Vec<u64> = answer
            .and_then(|answer| answer["blocks"].as_array())
            .map_or(Vec::new(), |ids| ids.iter().filter_map(Json::as_u64).collect());
        let mut ids = ids.into_iter();
        let id = |name: &str| op[name].as_u64().unwrap();
        self.now += 1;
        let now = self.now;
        match op["op"].as_str().unwrap() {
            "set_type" => {
                let new = &op["definition"];
                let must_have =
                    settings_of(new).iter().any(|s| s["name"] == "more" && s["required"] == true);
                let has_all = self.docs.values().filter_map(|doc| doc.root.as_ref()).all(|root| {
                    let mut all = Vec::new();
                    root.all(&mut all);
                    all.iter().all(|n| n.kind != "text" || n.settings.contains_key("more"))
                });
                if must_have && !has_all && self.types["text"] != *new {
                    return Err("uses");
                }
                self.types.insert("text".into(), new.clone());
            }
            "add_document" => {
                let path = op["path"].as_str().unwrap();
                if self.docs.values().any(|doc| doc.path.as_deref() == Some(path)) {
                    return Err("path");
                }
                if !is_document(op["block"]["type"].as_str().unwrap()) {
                    return Err("root");
                }
                let id = answer.map_or(0, |answer| answer["document"].as_u64().unwrap());
                // A new document can show itself nowhere, because nobody knows its id.
                let root = self.new_node(&op["block"], &mut ids)?;
                self.docs.insert(
                    id,
                    Doc { path: Some(path.into()), root: Some(root), changed: now, before: 0 },
                );
            }
            "move_document" => {
                let (doc, path) = (id("document"), op["path"].as_str().unwrap());
                seen_document(self.doc(doc)?, read)?;
                if self.docs.iter().any(|(id, d)| *id != doc && d.path.as_deref() == Some(path)) {
                    return Err("path");
                }
                let doc = self.doc(doc)?;
                (doc.path, doc.changed) = (Some(path.into()), now);
            }
            "delete_document" => {
                let doc = self.doc(id("document"))?;
                seen_document(doc, read)?;
                (doc.path, doc.root, doc.changed) = (None, None, now);
            }
            "add_blocks" => {
                let at = &op["at"];
                let near = ["into", "before", "after"].iter().find_map(|name| at[*name].as_u64());
                let doc = self.doc_of(near.unwrap())?;
                let mut nodes = Vec::new();
                for block in op["blocks"].as_array().unwrap() {
                    nodes.push(self.new_node(block, &mut ids)?);
                }
                self.put(doc, at, nodes)?;
                self.doc(doc)?.changed = now;
            }
            "set_block" => {
                let doc = self.doc_of(id("block"))?;
                let node = self.doc(doc)?.root.as_mut().unwrap().find(id("block")).unwrap().clone();
                seen(node.changed)?;
                let new = op["settings"].as_object().unwrap();
                self.values(&node.kind, new, false)?;
                let known = settings_of(&self.types[&node.kind]).to_vec();
                let is_known = |name: &str| known.iter().any(|setting| setting["name"] == *name);
                let before: Settings =
                    node.settings.clone().into_iter().filter(|(n, _)| is_known(n)).collect();
                let mut all = before;
                all.extend(new.clone());
                let is_missing = |s: &Json| {
                    s["required"] == true
                        && all.get(s["name"].as_str().unwrap()).is_none_or(Json::is_null)
                };
                if known.iter().any(is_missing) {
                    return Err("required");
                }
                all.retain(|_, value| !value.is_null());
                if all != node.settings {
                    let doc = self.doc(doc)?;
                    doc.changed = now;
                    let node = doc.root.as_mut().unwrap().find(id("block")).unwrap();
                    (node.settings, node.changed) = (all, now);
                }
            }
            "move_block" => {
                let doc = self.doc_of(id("block"))?;
                let at = &op["at"];
                let near = ["into", "before", "after"].iter().find_map(|name| at[*name].as_u64());
                let root = self.doc(doc)?.root.as_mut().unwrap();
                let mut node = root.find(id("block")).unwrap().clone();
                seen(node.changed)?;
                let (parent, slot, i) = root.parent_of(id("block")).ok_or("root")?;
                parent.slots.get_mut(&slot).unwrap().remove(i);
                node.changed = now;
                // The place is gone when it is in the block, or beside it.
                if root.find(near.unwrap()).is_none() {
                    return Err("place");
                }
                self.put(doc, at, vec![node])?;
                self.doc(doc)?.changed = now;
            }
            "delete_block" => {
                let doc = self.doc_of(id("block"))?;
                let doc = self.doc(doc)?;
                let root = doc.root.as_mut().unwrap();
                let mut all = Vec::new();
                root.find(id("block")).unwrap().all(&mut all);
                let last: Vec<u64> = all.iter().map(|node| node.changed).collect();
                let (parent, slot, i) = root.parent_of(id("block")).ok_or("root")?;
                last.into_iter().try_for_each(seen)?;
                parent.slots.get_mut(&slot).unwrap().remove(i);
                doc.changed = now;
            }
            "restore_document" => self.restore(id("document"), id("version"), read)?,
            "go_back" => {
                if self.live != op["expected"].as_u64()
                    || !self.versions.contains_key(&id("version"))
                {
                    return Err("version");
                }
                self.live = Some(id("version"));
            }
            "erase_version" => {
                if self.live == Some(id("version"))
                    || self.versions.remove(&id("version")).is_none()
                {
                    return Err("version");
                }
            }
            "publish" => {
                let version = answer.and_then(|answer| answer["version"].as_u64()).unwrap_or(0);
                self.publish(op, version)?;
            }
            _ => unreachable!(),
        }
        Ok(())
    }

    fn restore(&mut self, id: u64, version: u64, read: u64) -> Try<()> {
        let public =
            self.versions.get(&version).ok_or("version")?.get(&id).ok_or("version")?.clone();
        let doc = self.docs[&id].clone();
        let mut private: BTreeMap<u64, Json> = BTreeMap::new();
        if let Some(root) = &doc.root {
            seen_document(&doc, read)?;
            let mut all = Vec::new();
            root.all(&mut all);
            all.iter()
                .for_each(|n| drop(private.insert(n.id, n.settings.get("note").cloned().into())));
        } else if self.docs.values().any(|other| other.path.as_ref() == Some(&public.path)) {
            return Err("path");
        }
        let mut nodes: Vec<(Option<(u64, String)>, Node)> = Vec::new();
        for (id, kind, parent, slot, mut settings) in public.blocks {
            let known = settings_of(&self.types[&kind]);
            settings.retain(|name, _| known.iter().any(|setting| setting["name"] == **name));
            if let Some(note) = private.get(&id).filter(|note| !note.is_null() && kind == "text") {
                settings.insert("note".into(), note.clone());
            }
            if known.iter().any(|s| {
                s["required"] == true && !settings.contains_key(s["name"].as_str().unwrap())
            }) {
                return Err("required");
            }
            let node = Node { id, kind, settings, slots: BTreeMap::new(), changed: self.now };
            nodes.push((parent.zip(slot), node));
        }
        let mut root = nodes.remove(0).1;
        for (place, node) in nodes {
            let (parent, slot) = place.unwrap();
            root.find(parent).unwrap().slots.entry(slot).or_default().push(node);
        }
        // Nobody could read a deleted document, so no client has an old state of it.
        let before = if doc.path.is_some() { doc.before } else { 0 };
        let path = doc.path.unwrap_or(public.path);
        self.docs.insert(id, Doc { path: Some(path), root: Some(root), changed: self.now, before });
        Ok(())
    }

    fn publish(&mut self, op: &Json, version: u64) -> Try<()> {
        if self.live != op["expected"].as_u64() {
            return Err("expected");
        }
        let mut all = self.live.map_or(BTreeMap::new(), |live| self.versions[&live].clone());
        for id in op["documents"].as_array().unwrap().iter().filter_map(Json::as_u64) {
            let Some(doc) = self.docs.get(&id).filter(|doc| doc.path.is_some()) else {
                all.remove(&id).ok_or("no document")?;
                continue;
            };
            let mut blocks = Vec::new();
            doc.root.as_ref().unwrap().flat(None, &self.types, true, &mut blocks);
            let (mut types, mut files) = (BTreeMap::new(), BTreeMap::new());
            for (_, kind, _, _, settings) in &blocks {
                types.insert(kind.clone(), self.types[kind].clone());
                if let Some(id) = settings.get("picture").and_then(Json::as_u64) {
                    files.insert(id, self.media.get(&id).ok_or("picture")?.clone());
                }
            }
            all.insert(id, Public { path: doc.path.clone().unwrap(), blocks, types, files });
        }
        let paths: BTreeSet<_> = all.values().map(|public| &public.path).collect();
        if paths.len() != all.len() {
            return Err("paths");
        }
        let shows = |public: &Public| -> Vec<u64> {
            public.blocks.iter().filter_map(|b| b.4.get("document")?.as_u64()).collect()
        };
        for id in all.keys() {
            // All ways through the graph, one after the other. The documents are few.
            let mut ways = vec![vec![*id]];
            while let Some(way) = ways.pop() {
                for next in shows(all.get(way.last().unwrap()).ok_or("not on the site")?) {
                    if way.contains(&next) {
                        return Err("circle");
                    }
                    ways.push([way.clone(), vec![next]].concat());
                }
            }
        }
        self.versions.insert(version, all);
        self.live = Some(version);
        Ok(())
    }
}

/// A change of the same request does not count, because the client knows it.
fn seen_document(doc: &Doc, read: u64) -> Try<()> {
    if doc.before <= read { Ok(()) } else { Err("seen") }
}

fn fits(outer: &str, name: &str, inner: &str, count: usize) -> Try<()> {
    let (accepts, max) = slot(outer, name).ok_or("slot")?;
    let is_good =
        !is_document(inner) && (accepts.is_empty() || accepts.contains(&inner)) && count <= max;
    if is_good { Ok(()) } else { Err("slot") }
}
