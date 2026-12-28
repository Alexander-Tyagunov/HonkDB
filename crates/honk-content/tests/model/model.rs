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

/// A record of `content_media`: a picture with this width, a text inside that never goes out, and `alt`.
#[derive(Clone, Debug, PartialEq)]
pub struct Media {
    pub size: usize,
    pub secret: usize,
    pub alt: String,
}

impl Media {
    /// What visitors get of it.
    pub fn public(&self) -> Self {
        Self { secret: 0, ..self.clone() }
    }
}

/// A public block: id, type, parent, slot, settings.
pub type Flat = Vec<(u64, String, Option<u64>, Option<String>, Settings)>;

#[derive(Clone, Debug, PartialEq)]
pub struct Public {
    pub path: String,
    pub blocks: Flat,
    /// The definitions of its types, and the files of its pictures.
    pub types: BTreeMap<String, Json>,
    pub files: BTreeMap<u64, Media>,
}

#[derive(Clone)]
pub struct Model {
    /// The complete types: the own settings of each one, and then the shared ones.
    pub types: BTreeMap<String, Json>,
    /// The types as the website writes them.
    pub own: BTreeMap<String, Json>,
    pub shared: BTreeMap<String, Json>,
    pub docs: BTreeMap<u64, Doc>,
    pub media: BTreeMap<u64, Media>,
    pub versions: BTreeMap<u64, BTreeMap<u64, Public>>,
    pub live: Option<u64>,
    pub now: u64,
    /// The blocks that this request gave a name.
    pub names: BTreeMap<String, u64>,
    pub doc_names: BTreeMap<String, u64>,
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
        "columns": { "settings": [title], "use": ["extra"], "slots": slots("columns", &["left", "right"]),
            "template": [{ "tag": "div", "children": [{ "slot": "left" }, { "slot": "right" }] }] },
        "show": { "settings": [{ "name": "document", "type": "document", "accepts": ["part"] }],
            "template": [{ "document": "document" }] },
        "text": text_type(true),
    });
    types.as_object().unwrap().clone().into_iter().collect()
}

/// The type `text` changes in the test: with and without the shared settings.
pub fn text_type(is_with_extra: bool) -> Json {
    let settings = json!([
        { "name": "title", "type": "text", "max": 10, "required": true },
        { "name": "note", "type": "text", "private": true },
        { "name": "picture", "type": "media" },
        { "name": "sketch", "type": "media", "private": true },
    ]);
    let mut out = json!({ "settings": settings, "template": [
        { "tag": "p", "children": [{ "value": "title" }] },
        { "tag": "img", "attributes": { "src": { "value": "picture" } } }] });
    if is_with_extra {
        out["use"] = json!(["extra"]);
    }
    out
}

/// The shared settings `extra` change in the test too: a group, and `more` in several forms.
pub fn extra(variant: usize) -> Json {
    let mut items = vec![
        json!({ "name": "picture", "type": "media" }),
        json!({ "name": "label", "type": "text", "max": 10, "default": "L" }),
        json!({ "name": "hint", "type": "text", "private": true }),
    ];
    if variant % 5 != 4 {
        items.push(json!({ "name": "size", "type": "number" }));
    }
    let mut group = json!({ "name": "box", "type": "group", "items": items });
    if variant >= 5 {
        group["default"] = json!({});
    }
    let mut settings = vec![group];
    match variant % 5 {
        // The number of before is the id of a file now.
        3 => settings.push(json!({ "name": "more", "type": "media" })),
        1 => settings.push(json!({ "name": "more", "type": "number", "default": 7 })),
        2 => settings.push(json!({ "name": "more", "type": "number", "required": true })),
        _ => {}
    }
    settings.into()
}

fn name_of(setting: &Json) -> &str {
    setting["name"].as_str().unwrap()
}

/// The files in values, also in groups.
fn files_in(settings: &[Json], values: &Settings, out: &mut BTreeSet<u64>) {
    for setting in settings {
        match (setting["type"].as_str().unwrap(), values.get(name_of(setting))) {
            ("media", Some(value)) => out.extend(value.as_u64()),
            ("group", Some(Json::Object(group))) => {
                files_in(setting["items"].as_array().unwrap(), group, out);
            }
            _ => {}
        }
    }
}

/// What visitors get: no private values, and the defaults.
fn shown(settings: &[Json], values: &Settings) -> Settings {
    let mut out = Settings::new();
    for setting in settings.iter().filter(|setting| setting["private"] != true) {
        let Some(value) = values.get(name_of(setting)).or(setting.get("default")) else { continue };
        let value = match value {
            Json::Object(group) => shown(setting["items"].as_array().unwrap(), group).into(),
            value => value.clone(),
        };
        out.insert(name_of(setting).to_owned(), value);
    }
    out
}

/// Gives each file its id of now, and brings the private values of a group back.
fn back(settings: &[Json], values: &mut Settings, files: &BTreeMap<u64, u64>, old: &Settings) {
    for setting in settings {
        let name = name_of(setting);
        match (setting["type"].as_str().unwrap(), values.get_mut(name)) {
            ("media", Some(value)) => {
                *value = files.get(&value.as_u64().unwrap()).copied().into();
            }
            ("group", Some(Json::Object(group))) => {
                let none = Settings::new();
                let old = old.get(name).and_then(Json::as_object).unwrap_or(&none);
                back(setting["items"].as_array().unwrap(), group, files, old);
                group.extend(old.get("hint").map(|hint| ("hint".to_owned(), hint.clone())));
            }
            _ => {}
        }
    }
}

/// Puts the shared settings after the own ones.
pub fn complete(
    own: &BTreeMap<String, Json>,
    shared: &BTreeMap<String, Json>,
) -> Try<BTreeMap<String, Json>> {
    let mut all = own.clone();
    for definition in all.values_mut() {
        for name in definition["use"].as_array().cloned().into_iter().flatten() {
            let settings = shared.get(name.as_str().unwrap()).ok_or("shared")?;
            for mut setting in settings.as_array().unwrap().iter().cloned() {
                setting["from"] = name.clone();
                definition["settings"].as_array_mut().unwrap().push(setting);
            }
        }
    }
    Ok(all)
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
        let known = settings_of(&types[&self.kind]);
        let settings = if public {
            shown(known, &self.settings)
        } else {
            let mut settings = self.settings.clone();
            settings.retain(|name, _| known.iter().any(|setting| name_of(setting) == name));
            settings
        };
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

    /// The files that a block uses, with the types of now.
    pub fn files_of(&self, node: &Node) -> BTreeSet<u64> {
        let mut files = BTreeSet::new();
        files_in(settings_of(&self.types[&node.kind]), &node.settings, &mut files);
        files
    }

    /// Each use of a file by a block of a draft.
    pub fn uses(&self) -> BTreeSet<(u64, u64)> {
        let mut nodes = Vec::new();
        self.docs.values().filter_map(|doc| doc.root.as_ref()).for_each(|r| r.all(&mut nodes));
        nodes.iter().flat_map(|n| self.files_of(n).into_iter().map(|file| (n.id, file))).collect()
    }

    fn values(&mut self, kind: &str, values: &Settings, is_complete: bool) -> Try<()> {
        let definition = self.types.get(kind).ok_or("no type")?.clone();
        self.check(settings_of(&definition), values, is_complete)
    }

    fn check(&mut self, known: &[Json], values: &Settings, is_complete: bool) -> Try<()> {
        for (name, value) in values {
            let setting =
                known.iter().find(|setting| setting["name"] == **name).ok_or("setting")?;
            let is_good = match setting["type"].as_str().unwrap() {
                _ if value.is_null() => true,
                "text" => value.as_str().is_some_and(|text| {
                    text.chars().count() as u64 <= setting["max"].as_u64().unwrap_or(10_000)
                }),
                "number" => value.is_number(),
                "group" => {
                    let items = setting["items"].as_array().unwrap();
                    value.as_object().is_some_and(|group| self.check(items, group, true).is_ok())
                }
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
            setting["required"] == true && values.get(name_of(setting)).is_none_or(Json::is_null)
        };
        if is_complete && known.iter().any(is_missing) { Err("required") } else { Ok(()) }
    }

    /// Old values can have a setting in a group that is gone.
    fn check_known(&self, kind: &str, settings: &Settings) -> Try<()> {
        let mut all = self.clone();
        // Not all files are there in a try.
        let mut files = BTreeSet::new();
        files_in(settings_of(&self.types[kind]), settings, &mut files);
        let file = Media { size: 0, secret: 0, alt: String::new() };
        files.into_iter().for_each(|id| drop(all.media.insert(id, file.clone())));
        let mut settings = settings.clone();
        settings.remove("document");
        all.values(kind, &settings, true)
    }

    /// Takes other types. All blocks of the drafts must fit the ones that are different.
    fn change_types(&mut self) -> Try<()> {
        let types = complete(&self.own, &self.shared)?;
        let before = std::mem::replace(&mut self.types, types);
        let mut nodes = Vec::new();
        self.docs.values().filter_map(|doc| doc.root.as_ref()).for_each(|r| r.all(&mut nodes));
        let nodes: Vec<Node> = nodes.into_iter().cloned().collect();
        for mut node in nodes {
            if before[&node.kind] == self.types[&node.kind] {
                continue;
            }
            let known = settings_of(&self.types[&node.kind]).to_vec();
            node.settings.retain(|name, _| known.iter().any(|setting| name_of(setting) == name));
            self.check(&known, &node.settings, true)?;
        }
        Ok(())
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
        put_ids(&mut op, &self.doc_names);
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
                self.own.insert("text".into(), op["definition"].clone());
                self.change_types()?;
            }
            "set_settings" => {
                self.shared.insert("extra".into(), op["settings"].clone());
                self.change_types()?;
            }
            "delete_settings" => {
                self.shared.remove("extra").ok_or("shared")?;
                self.change_types()?;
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
                if let Some(name) = op["as"].as_str()
                    && self.doc_names.insert(name.to_owned(), id).is_some()
                {
                    return Err("name");
                }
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
            "restore_document" => {
                self.restore(id("document"), id("version"), read, answer)?;
            }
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

    /// Finds the record for each file of a version. The answer says which records are new or other ones, and
    /// this checks that all of them give what visitors saw.
    fn files_back(
        &mut self,
        public: &Public,
        own: &BTreeSet<u64>,
        answer: Option<&Json>,
    ) -> Try<BTreeMap<u64, u64>> {
        let mut now = BTreeMap::new();
        for (id, kind, _, _, settings) in &public.blocks {
            let node = Node {
                id: *id,
                kind: kind.clone(),
                settings: settings.clone(),
                slots: BTreeMap::new(),
                changed: 0,
            };
            for file in self.files_of(&node) {
                if now.contains_key(&file) {
                    continue;
                }
                let Some(old) = public.files.get(&file) else {
                    // It was a number in the type of that time.
                    self.media.get(&file).ok_or("file")?;
                    now.insert(file, file);
                    continue;
                };
                let Some(answer) = answer else { continue };
                let new = answer["media_ids"][file.to_string()].as_u64();
                let is_there = |id: &u64| self.media.get(id).is_some_and(|m| m.public() == *old);
                match new {
                    None => assert!(is_there(&file), "{file} is another file"),
                    Some(new) if self.media.contains_key(&new) => {
                        assert!(is_there(&new) && (new == file || own.contains(&new)));
                    }
                    Some(new) => {
                        // Exactly this record would have done, so there must be none.
                        assert!(self.media.get(&file) != Some(old));
                        assert!(own.iter().all(|id| self.media.get(id) != Some(old)));
                        assert!(new == file || self.media.contains_key(&file));
                        self.media.insert(new, old.clone());
                    }
                }
                now.insert(file, new.unwrap_or(file));
            }
        }
        Ok(now)
    }

    fn restore(&mut self, id: u64, version: u64, read: u64, answer: Option<&Json>) -> Try<()> {
        let public =
            self.versions.get(&version).ok_or("version")?.get(&id).ok_or("version")?.clone();
        let doc = self.docs[&id].clone();
        let mut private: BTreeMap<u64, Settings> = BTreeMap::new();
        let mut own = BTreeSet::new();
        if let Some(root) = &doc.root {
            seen_document(&doc, read)?;
            let mut all = Vec::new();
            root.all(&mut all);
            for node in all {
                own.extend(self.files_of(node));
                private.insert(node.id, node.settings.clone());
            }
        } else if self.docs.values().any(|other| other.path.as_ref() == Some(&public.path)) {
            return Err("path");
        }
        let files = self.files_back(&public, &own, answer)?;
        let mut nodes: Vec<(Option<(u64, String)>, Node)> = Vec::new();
        for (id, kind, parent, slot, mut settings) in public.blocks {
            let known = settings_of(&self.types[&kind]);
            settings.retain(|name, _| known.iter().any(|setting| setting["name"] == **name));
            let old = private.get(&id).cloned().unwrap_or_default();
            back(known, &mut settings, &files, &old);
            settings.extend(old.into_iter().filter(|(name, _)| {
                known.iter().any(|setting| name_of(setting) == name && setting["private"] == true)
            }));
            self.check_known(&kind, &settings)?;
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
        let list = |name: &str| -> Vec<u64> {
            op[name].as_array().into_iter().flatten().filter_map(Json::as_u64).collect()
        };
        for id in list("remove") {
            if list("documents").contains(&id) || all.remove(&id).is_none() {
                return Err("remove");
            }
        }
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
                let settings = settings.clone();
                let node = Node {
                    id: 0,
                    kind: kind.clone(),
                    settings,
                    slots: BTreeMap::new(),
                    changed: 0,
                };
                for id in self.files_of(&node) {
                    files.insert(id, self.media[&id].public());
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

/// The names of new documents in all settings become ids.
fn put_ids(value: &mut Json, names: &BTreeMap<String, u64>) {
    match value {
        Json::Object(map) => {
            for (key, value) in map {
                let id =
                    value.as_str().and_then(|name| names.get(name)).filter(|_| key == "document");
                match id {
                    Some(id) => *value = (*id).into(),
                    None => put_ids(value, names),
                }
            }
        }
        Json::Array(list) => list.iter_mut().for_each(|value| put_ids(value, names)),
        _ => {}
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
