//! Random requests against a slow and simple model: the documents as trees in memory.
//!
//! The model says for each request if it must work, and what must be there after it. It knows nothing
//! of ranks, revisions and hashes. For a lost change it uses a clock: a request must fail exactly when
//! a block that it changes was changed by somebody else after the client read it.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::collections::{BTreeMap, BTreeSet};

use honk_content::{
    Ask, Batch, FACTS, FILES, Operation, PUBLIC_FILES, PUBLISHED, USES, answer, check, create_in,
};
use honk_core::{Database, File, QueryOptions, Result, Value};
use serde_json::{Value as Json, json};

#[path = "../../test_dir.rs"]
mod test_dir;
use test_dir::TestDir;

#[path = "model/model.rs"]
mod model;
use model::{
    Flat, Media, Model, Node, complete, extra, first_types, is_document, settings_of, text_type,
};

struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }

    /// One of the list. Without any, a number that nothing has.
    fn one(&mut self, of: &[u64]) -> u64 {
        if of.is_empty() || self.below(40) == 0 { 999_999 } else { of[self.below(of.len())] }
    }
}

/// What one client read: the time in the model, and the revision of each document.
#[derive(Clone, Default)]
struct Client {
    time: u64,
    revisions: BTreeMap<u64, u64>,
}

struct Test {
    db: Database,
    model: Model,
    random: Random,
    clients: Vec<Client>,
}

fn ask(db: &Database, ask: Json) -> Result<Json> {
    ask_in(db, ask, 1 << 24)
}

fn ask_in(db: &Database, ask: Json, room: usize) -> Result<Json> {
    let ask: Ask = serde_json::from_value(ask).unwrap();
    answer(&db.read()?, &ask, room, &QueryOptions::default())
}

fn flat(blocks: &Json) -> Flat {
    let text = |value: &Json| value.as_str().map(str::to_owned);
    let one = |block: &Json| {
        let settings = block["settings"].as_object().cloned().unwrap_or_default();
        let kind = text(&block["type"]).unwrap();
        (
            block["id"].as_u64().unwrap(),
            kind,
            block["parent"].as_u64(),
            text(&block["slot"]),
            settings,
        )
    };
    blocks.as_array().unwrap().iter().map(one).collect()
}

fn png(media: &Media) -> Vec<u8> {
    let n = media.size;
    let secret = if media.secret == 0 { String::new() } else { format!("secret {}", media.secret) };
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let size = [(n as u32 + 1).to_be_bytes(), 5_u32.to_be_bytes()].concat();
    for (name, body) in [
        (b"IHDR", &[&size[..], &[8, 6, 0, 0, 0]].concat()[..]),
        (b"tEXt", secret.as_bytes()),
        (b"IDAT", b"pixels"),
        (b"IEND", b""),
    ] {
        if name == b"tEXt" && body.is_empty() {
            continue;
        }
        out.extend((body.len() as u32).to_be_bytes());
        out.extend(name);
        out.extend(body);
        out.extend([0; 4]);
    }
    out
}

impl Test {
    fn new(dir: &TestDir, seed: u64) -> Self {
        let db = Database::create_with_history(dir.join("a.honk")).unwrap();
        create_in(&db).unwrap();
        let types = first_types();
        let shared = BTreeMap::from([("extra".to_owned(), extra(0))]);
        let mut writer = db.write().unwrap();
        let mut batch = Batch::new("test", false);
        let new = json!({ "op": "set_settings", "name": "extra", "settings": extra(0) });
        batch.run(&mut writer, &serde_json::from_value(new).unwrap()).unwrap();
        for name in ["text", "part", "show", "columns", "page"] {
            let new = json!({ "op": "set_type", "name": name, "definition": types[name] });
            batch.run(&mut writer, &serde_json::from_value(new).unwrap()).unwrap();
        }
        writer.commit().unwrap();
        let model = Model {
            types: complete(&types, &shared).unwrap(),
            own: types,
            shared,
            docs: BTreeMap::new(),
            media: BTreeMap::new(),
            versions: BTreeMap::new(),
            live: None,
            now: 1,
            names: BTreeMap::new(),
            doc_names: BTreeMap::new(),
            before: BTreeMap::new(),
        };
        Self { db, model, random: Random(seed), clients: vec![Client::default(); 3] }
    }

    fn docs(&self) -> Vec<u64> {
        self.model.docs.keys().copied().collect()
    }

    fn blocks(&self) -> Vec<Node> {
        let mut all = Vec::new();
        self.model.docs.values().filter_map(|doc| doc.root.as_ref()).for_each(|r| r.all(&mut all));
        all.into_iter().cloned().collect()
    }

    fn settings(&mut self, kind: &str) -> Json {
        let mut out = json!({});
        if kind == "show" {
            let parts: Vec<u64> = self
                .model
                .docs
                .iter()
                .filter(|(_, doc)| doc.root.as_ref().is_some_and(|root| root.kind == "part"))
                .map(|(id, _)| *id)
                .collect();
            if self.random.below(8) > 0 {
                out["document"] = self.random.one(&parts).into();
                if self.random.below(4) == 0 {
                    out["document"] = self.name();
                }
            }
            return out;
        }
        if self.random.below(12) > 0 {
            let size = self.random.below(11) + usize::from(self.random.below(30) == 0);
            out["title"] = "ß".repeat(size).into();
        }
        if kind == "text" {
            if self.random.below(3) == 0 {
                out["note"] = format!("note {}", self.random.below(100)).into();
            }
            let media: Vec<u64> = self.model.media.keys().copied().collect();
            for name in ["picture", "sketch"] {
                if self.random.below(4) == 0 {
                    out[name] = self.random.one(&media).into();
                }
            }
        }
        let known = self.model.types.get(kind).map_or(Vec::new(), |t| settings_of(t).to_vec());
        let is_there = |name: &str| known.iter().any(|setting| setting["name"] == name);
        if self.random.below(4) == 0 && is_there("more") {
            out["more"] = (1 + self.random.below(9)).into();
        }
        if self.random.below(3) == 0 && (is_there("box") || self.random.below(30) == 0) {
            let media: Vec<u64> = self.model.media.keys().copied().collect();
            let mut group = json!({});
            if self.random.below(2) == 0 {
                group["picture"] = self.random.one(&media).into();
            }
            if self.random.below(2) == 0 {
                group["label"] = "ß".repeat(self.random.below(12)).into();
            }
            if self.random.below(3) == 0 {
                group["hint"] = format!("hint {}", self.random.below(100)).into();
            }
            if self.random.below(8) == 0 {
                group["size"] = self.random.below(9).into();
            }
            out["box"] = group;
        }
        out
    }

    fn block(&mut self, levels: usize) -> Json {
        let kind = ["text", "text", "columns", "columns", "show", "page"][self.random.below(6)];
        // A document inside another one is an error, which the test needs only sometimes.
        let kind = if kind == "page" && self.random.below(8) > 0 { "text" } else { kind };
        let mut out = json!({ "type": kind, "settings": self.settings(kind) });
        if self.random.below(4) == 0 {
            out["as"] = self.name();
        }
        if kind == "columns" && levels > 0 {
            for slot in ["left", "right"] {
                let count = self.random.below(3);
                out["slots"][slot] = (0..count).map(|_| self.block(levels - 1)).collect();
            }
        }
        out
    }

    fn name(&mut self) -> Json {
        ["a", "b", "c", "d", "e"][self.random.below(5)].into()
    }

    fn at(&mut self) -> Json {
        let blocks = self.blocks();
        if self.random.below(5) == 0 {
            return match self.random.below(4) {
                0 => json!({ "before": self.name() }),
                1 => json!({ "after": self.name() }),
                _ => {
                    json!({ "into": self.name(), "slot": (["left", "right"][self.random.below(2)]) })
                }
            };
        }
        let ids: Vec<u64> = blocks.iter().map(|block| block.id).collect();
        match self.random.below(4) {
            0 => json!({ "before": self.random.one(&ids) }),
            1 => json!({ "after": self.random.one(&ids) }),
            _ => {
                let outer: Vec<_> =
                    blocks.iter().filter(|b| b.kind == "columns" || is_document(&b.kind)).collect();
                if outer.is_empty() {
                    return json!({ "into": 999_999, "slot": "main" });
                }
                let outer = outer[self.random.below(outer.len())];
                let slots =
                    if outer.kind == "columns" { ["left", "right"] } else { ["main", "main"] };
                json!({ "into": outer.id, "slot": slots[self.random.below(2)] })
            }
        }
    }

    fn operation(&mut self, client: &Client) -> Json {
        let mut operation = self.operation_with_ids(client);
        if operation["block"].is_u64() && self.random.below(4) == 0 {
            operation["block"] = self.name();
        }
        let is_of_block = operation["block"].is_u64() || operation["block"].is_string();
        if is_of_block && self.random.below(6) == 0 {
            operation.as_object_mut().unwrap().remove("seen");
        }
        operation
    }

    fn operation_with_ids(&mut self, client: &Client) -> Json {
        let docs = self.docs();
        let ids: Vec<u64> = self.blocks().iter().map(|block| block.id).collect();
        let path = ["index", "a", "a/b", "c", "d", "e", "f"][self.random.below(7)];
        let versions: Vec<u64> = self.model.versions.keys().copied().collect();
        let revision =
            |doc: Option<u64>| doc.and_then(|doc| client.revisions.get(&doc)).copied().unwrap_or(0);
        let (doc, block) = (self.random.one(&docs), self.random.one(&ids));
        let seen = revision(Some(doc));
        let of_block = self.model.doc_of(block).ok();
        let seen_block = revision(of_block);
        match self.random.below(22) {
            0..2 => {
                let kind = ["page", "page", "part", "text"][self.random.below(4)];
                let mut root = json!({ "type": kind, "settings": self.settings(kind) });
                if kind != "text" {
                    root["slots"]["main"] =
                        (0..self.random.below(4)).map(|_| self.block(2)).collect();
                }
                let mut new = json!({ "op": "add_document", "path": path, "block": root });
                if self.random.below(2) == 0 {
                    new["as"] = self.name();
                }
                new
            }
            2 => json!({ "op": "move_document", "document": doc, "path": path, "seen": seen }),
            3 if self.random.below(2) == 0 => {
                json!({ "op": "delete_document", "document": doc, "seen": seen })
            }
            4..9 => {
                let blocks: Vec<_> = (0..=self.random.below(3)).map(|_| self.block(2)).collect();
                json!({ "op": "add_blocks", "at": self.at(), "blocks": blocks })
            }
            9..12 => {
                let kind = self.blocks().iter().find(|b| b.id == block).map(|b| b.kind.clone());
                let mut settings = self.settings(&kind.unwrap_or_default());
                if self.random.below(4) == 0 {
                    settings["title"] = Json::Null;
                }
                json!({ "op": "set_block", "block": block, "seen": seen_block, "settings": settings })
            }
            12..16 => {
                json!({ "op": "move_block", "block": block, "seen": seen_block, "at": self.at() })
            }
            16 => json!({ "op": "delete_block", "block": block, "seen": seen_block }),
            17 | 18 => json!({ "op": "restore_document", "document": doc,
                "version": self.random.one(&versions), "seen": seen }),
            19 => {
                let types = ask(&self.db, json!({ "ask": "types", "names": ["text"] })).unwrap();
                json!({ "op": "set_type", "name": "text",
                    "definition": text_type(self.random.below(3) > 0), "expected": types["types"][0]["sha256"] })
            }
            20 => {
                let all = ask(&self.db, json!({ "ask": "settings" })).unwrap();
                let sha256 = all["settings"][0]["sha256"].clone();
                if self.random.below(6) == 0 && sha256.is_string() {
                    return json!({ "op": "delete_settings", "name": "extra", "expected": sha256 });
                }
                json!({ "op": "set_settings", "name": "extra",
                    "settings": extra(self.random.below(10)), "expected": sha256 })
            }
            _ if self.random.below(2) == 0 => {
                json!({ "op": "go_back", "version": self.random.one(&versions),
                    "expected": self.model.live.unwrap_or(5) })
            }
            _ => json!({ "op": "erase_version", "version": self.random.one(&versions) }),
        }
    }

    /// Runs one request in the database and in the model. Both must say the same.
    fn request(&mut self, client: &Client, operations: Vec<Json>) -> bool {
        let mut model = self.model.clone();
        model.docs.values_mut().for_each(|doc| doc.before = doc.changed);
        model.names.clear();
        model.doc_names.clear();
        let start = model.now + 1;
        let mut writer = self.db.write().unwrap();
        let mut batch = Batch::new("test", false);
        for json in operations {
            let operation: Operation = serde_json::from_value(json.clone()).unwrap();
            let real = batch.run(&mut writer, &operation);
            let expected = model.run(&json, client.time, start, real.as_ref().ok());
            assert_eq!(real.is_ok(), expected.is_ok(), "{json:#}\n{real:?}\n{expected:?}");
            if let Err(error) = real {
                assert!(matches!(error, honk_core::Error::Input(_)), "{error}");
                return false;
            }
        }
        writer.commit().unwrap();
        self.model = model;
        self.keep();
        true
    }

    fn publish(&mut self, client: &Client) -> bool {
        let docs = self.docs();
        let mut list: BTreeSet<u64> =
            (0..self.random.below(5)).map(|_| self.random.one(&docs)).collect();
        if self.random.below(3) == 0 {
            list = docs.into_iter().collect();
        }
        let mut change = json!({ "op": "publish", "documents": list, "expected": self.model.live });
        if self.random.below(3) == 0 {
            let live = self.model.live.map(|live| &self.model.versions[&live]);
            let live: Vec<u64> = live.map_or(Vec::new(), |live| live.keys().copied().collect());
            change["remove"] = [self.random.one(&live)].as_slice().into();
        }
        let operation = serde_json::from_value(change.clone()).unwrap();
        let mut writer = self.db.write().unwrap();
        let dry = Batch::new("test", true).run(&mut writer, &operation);
        drop(writer);
        let Ok(dry) = dry else {
            change["sha256"] = "x".into();
            assert!(!self.request(client, vec![change]));
            return false;
        };
        change["sha256"] = dry["sha256"].clone();
        let before =
            self.model.live.map(|live| self.model.versions[&live].clone()).unwrap_or_default();
        assert!(self.request(client, vec![change]));
        let now = &self.model.versions[&self.model.live.unwrap()];
        for line in dry["changes"].as_array().unwrap() {
            let id = line["document"].as_u64().unwrap();
            let expected = match (before.get(&id), now.get(&id)) {
                (None, Some(_)) => "new",
                (Some(_), None) => "removed",
                (old, new) if old == new => "same",
                _ => "changed",
            };
            assert_eq!(line["change"], expected, "{line}");
        }
        true
    }

    /// Keeps the drafts of this moment, for the reads of earlier revisions.
    fn keep(&mut self) {
        let list = ask(&self.db, json!({ "ask": "documents" })).unwrap();
        for line in list["documents"].as_array().unwrap() {
            let key = (line["document"].as_u64().unwrap(), line["revision"].as_u64().unwrap());
            let mut blocks = Vec::new();
            let root = self.model.docs[&key.0].root.as_ref().unwrap();
            root.flat(None, &self.model.types, false, &mut blocks);
            // A new type hides old values, so only the first state of a revision counts.
            self.model.before.entry(key).or_insert(blocks);
        }
    }

    fn compare_earlier(&mut self) {
        let all: Vec<_> = self.model.before.keys().copied().collect();
        for _ in 0..all.len().min(5) {
            let (id, revision) = all[self.random.below(all.len())];
            let ask_it = json!({ "ask": "draft", "document": id, "revision": revision });
            let read = ask(&self.db, ask_it).unwrap();
            let is_now = self.model.docs[&id].path.is_some()
                && ask(&self.db, json!({ "ask": "draft", "document": id })).unwrap()["revision"]
                    == revision;
            assert_eq!(read["revision"], revision);
            if !is_now {
                let expected = &self.model.before[&(id, revision)];
                assert_eq!(flat(&read["blocks"]), *expected, "document {id}, revision {revision}");
            }
        }
    }

    /// Reads all drafts, in parts when the room is small.
    fn compare_drafts(&mut self) {
        let mut found = Vec::new();
        let room = [3_000, 1 << 20][self.random.below(2)];
        let mut question = json!({ "ask": "drafts" });
        loop {
            let Ok(part) = ask_in(&self.db, question.clone(), room) else { return };
            found.extend(part["documents"].as_array().unwrap().clone());
            match part.get("next") {
                Some(next) => question["after"] = next["after"].clone(),
                None => break,
            }
        }
        let list = ask(&self.db, json!({ "ask": "documents" })).unwrap();
        let ids = list["documents"].as_array().unwrap().iter().map(|line| &line["document"]);
        let one = |id: &Json| ask(&self.db, json!({ "ask": "draft", "document": id })).unwrap();
        assert_eq!(found, ids.map(one).collect::<Vec<_>>());
        let first = ask(&self.db, json!({ "ask": "drafts", "first": true })).unwrap();
        for (short, all) in first["documents"].as_array().unwrap().iter().zip(&found) {
            assert_eq!(short["blocks"], json!([all["blocks"][0]]));
        }
    }

    fn compare(&self) {
        let snapshot = self.db.read().unwrap();
        let ids = snapshot.all_content_ids(USES).unwrap();
        let uses: Vec<_> = ids
            .iter()
            .map(|id| match snapshot.content_record(USES, *id).unwrap().unwrap()[..] {
                [Value::Int(block), Value::Int(file)] => (block as u64, file as u64),
                _ => panic!("a use without a link"),
            })
            .collect();
        assert_eq!(uses.len(), self.model.uses().len());
        assert_eq!(uses.into_iter().collect::<BTreeSet<_>>(), self.model.uses());
        for (name, definition) in &self.model.types {
            let read = ask(&self.db, json!({ "ask": "types", "names": [name] })).unwrap();
            let read = settings_of(&read["types"][0]["definition"]);
            assert_eq!(read, settings_of(definition), "{name}");
        }
        let mut documents = Vec::new();
        for (id, doc) in &self.model.docs {
            let read = ask(&self.db, json!({ "ask": "draft", "document": id }));
            let Some(root) = &doc.root else {
                assert!(read.is_err());
                continue;
            };
            let read = read.unwrap();
            documents.push((doc.path.clone().unwrap(), *id));
            assert_eq!(read["path"].as_str(), doc.path.as_deref());
            let mut blocks = Vec::new();
            root.flat(None, &self.model.types, false, &mut blocks);
            assert_eq!(flat(&read["blocks"]), blocks, "document {id}");
        }
        documents.sort();
        let list = ask(&self.db, json!({ "ask": "documents" })).unwrap();
        let list = list["documents"].as_array().unwrap().iter();
        let list: Vec<_> = list
            .map(|d| (d["path"].as_str().unwrap().to_owned(), d["document"].as_u64().unwrap()))
            .collect();
        assert_eq!(list, documents);
    }

    /// Compares all versions, and that nothing stays of an erased one.
    fn compare_versions(&self) {
        let snapshot = self.db.read().unwrap();
        let report = check(&snapshot).unwrap();
        assert_eq!(
            (report.documents, report.blocks),
            (
                self.model.docs.values().filter(|doc| doc.root.is_some()).count(),
                self.blocks().len()
            )
        );
        assert_eq!(report.versions, self.model.versions.len());
        let (mut bodies, mut types, mut files) = (Vec::new(), Vec::new(), BTreeSet::new());
        for (id, version) in &self.model.versions {
            let list = ask(&self.db, json!({ "ask": "version", "version": id })).unwrap();
            assert_eq!(list["count"], version.len());
            for public in version.values() {
                let page = json!({ "ask": "pages", "version": id, "path": public.path });
                let page = ask(&self.db, page).unwrap()["pages"][0].clone();
                assert_eq!(flat(&page["blocks"]), public.blocks);
                for (id, file) in &public.files {
                    let real = &page["media"][id.to_string()];
                    assert_eq!(
                        (&real["width"], &real["alt"]),
                        (&json!(file.size + 1), &json!(file.alt))
                    );
                }
                let body = (&public.blocks, &public.types, &public.files);
                if !bodies.contains(&body) {
                    bodies.push(body);
                }
                for definition in
                    public.types.values().filter(|one| !types.contains(one)).collect::<Vec<_>>()
                {
                    types.push(definition);
                }
                files.extend(public.files.values().map(|file| file.size));
            }
        }
        let count = |name| snapshot.count(snapshot.catalog().collection(name).unwrap()).unwrap();
        assert_eq!(count(PUBLISHED) as usize, bodies.len() + types.len());
        assert_eq!(count(PUBLIC_FILES) as usize, files.len());
        assert_eq!(count(FACTS) as usize, bodies.len());
    }

    fn change_media(&mut self) {
        let mut writer = self.db.write().unwrap();
        let content = Media {
            size: self.random.below(4),
            secret: 1 + self.random.below(3),
            alt: ["", "", "A"][self.random.below(3)].to_owned(),
        };
        let file = || Value::File(Box::new(File::new("a.png", None, png(&content)).unwrap()));
        let ids: Vec<u64> = self.model.media.keys().copied().collect();
        let alt = || match content.alt.as_str() {
            "" => Value::Null,
            alt => Value::Str(alt.to_owned().into()),
        };
        match self.random.below(9) {
            0..3 if !ids.is_empty() => {
                let id = ids[self.random.below(ids.len())];
                writer.delete(FILES, id).unwrap();
                let is_used = self.model.uses().iter().any(|(_, file)| *file == id);
                let result = writer.commit();
                assert_eq!(result.is_err(), is_used, "{result:?}");
                if !is_used {
                    self.model.media.remove(&id);
                }
                return;
            }
            3 => {
                // The check finds a use that is missing.
                let uses = writer.all_content_ids(USES).unwrap();
                if uses.is_empty() {
                    return;
                }
                let id = uses[self.random.below(uses.len())];
                let record = writer.content_record(USES, id).unwrap().unwrap();
                writer.write_content(USES, |w| w.delete(USES, id)).unwrap();
                writer.commit().unwrap();
                assert!(check(&self.db.read().unwrap()).is_err());
                let mut writer = self.db.write().unwrap();
                writer.write_content(USES, |w| w.insert(USES, None, &record)).unwrap();
                writer.commit().unwrap();
                return;
            }
            4..7 if !ids.is_empty() => {
                let id = ids[self.random.below(ids.len())];
                writer.update(FILES, id, &[(1, file()), (2, alt())]).unwrap();
                self.model.media.insert(id, content);
            }
            _ if ids.len() < 5 => {
                let id = writer.insert(FILES, None, &[Value::Null, file(), alt()]).unwrap();
                self.model.media.insert(id, content);
            }
            _ => {}
        }
        writer.commit().unwrap();
    }

    fn run(&mut self, steps: usize) -> [usize; 4] {
        let mut counts = [0; 4];
        for step in 0..steps {
            let c = self.random.below(3);
            if self.random.below(2) == 0 {
                let list = ask(&self.db, json!({ "ask": "documents" })).unwrap();
                let list = list["documents"].as_array().unwrap().iter();
                let list = list
                    .map(|d| (d["document"].as_u64().unwrap(), d["revision"].as_u64().unwrap()));
                self.clients[c] = Client { time: self.model.now, revisions: list.collect() };
            }
            let client = self.clients[c].clone();
            let is_publish = self.random.below(12) == 0;
            let is_done = if is_publish {
                self.publish(&client)
            } else {
                let count = [1, 1, 1, 2, 3][self.random.below(5)];
                let mut operations: Vec<_> = (0..count).map(|_| self.operation(&client)).collect();
                // A second one would need the SHA-256 of the first.
                let mut has_type = false;
                operations.retain(|op| {
                    let is_type = ["set_type", "set_settings", "delete_settings"];
                    !is_type.iter().any(|name| op["op"] == *name)
                        || !std::mem::replace(&mut has_type, true)
                });
                self.request(&client, operations)
            };
            counts[usize::from(is_publish) * 2 + usize::from(is_done)] += 1;
            if self.random.below(7) == 0 {
                self.change_media();
            }
            if step % 5 == 0 {
                self.compare();
            }
            if step % 50 == 0 {
                self.compare_versions();
                self.compare_earlier();
                self.compare_drafts();
            }
        }
        self.compare();
        self.compare_versions();
        counts
    }
}

#[test]
fn random_requests_do_the_same_as_the_model() {
    let seeds: u64 = std::env::var("HONK_SEEDS").map_or(4, |seeds| seeds.parse().unwrap());
    let mut sum = [0; 4];
    for seed in 1..=seeds {
        let dir = TestDir::new("content-model");
        let counts = Test::new(&dir, seed.wrapping_mul(0x9E37_79B9_7F4A_7C15)).run(400);
        (0..4).for_each(|i| sum[i] += counts[i]);
    }
    // Refused and done, for changes and then for publishes. Each must happen often.
    println!("{sum:?}");
    assert!(sum.iter().all(|count| *count > 10), "{sum:?}");
}
