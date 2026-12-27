//! What a client can read. An agent has room for a few thousand words, so each answer has a limit of
//! bytes, and says what is not in it.
//!
//! An answer about a draft has the `revision` of its document. The client sends it back as `seen`.

use std::collections::HashMap;

use honk_core::{InputError, QueryOptions, Result, Snapshot, Value, cut};
use serde::Deserialize;
use serde_json::{Map, Value as Json, json};

use crate::changes;
use crate::definition::wrong;
use crate::path::address;
use crate::preview::preview;
use crate::render::{PublicBlock, Site};
use crate::schema::schema;
use crate::store::{BLOCKS, Block, DOCUMENTS, Draft, Source, TYPES, Types, VERSIONS, missing};
use crate::version::{PublicTypes, Version, body, live};

/// The most lines of a list.
const MAX_LINES: usize = 200;
/// The most characters of the first words of a block.
const MAX_WORDS: usize = 60;
/// The most words of one search.
const MAX_SEARCH: usize = 10;

/// A question about the content.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "ask", rename_all = "snake_case", deny_unknown_fields)]
pub enum Ask {
    /// The drafts, in the order of their paths.
    Documents {
        /// Only paths that start with this.
        #[serde(default)]
        prefix: String,
        /// Only paths after this one, for the next part of a long list.
        #[serde(default)]
        after: Option<String>,
    },
    /// The blocks of a draft, one short line for each.
    Outline {
        /// The id of the document, or use `path`.
        #[serde(default)]
        document: Option<u64>,
        /// The path of the document.
        #[serde(default)]
        path: Option<String>,
        /// Only this block and all blocks in it.
        #[serde(default)]
        block: Option<u64>,
    },
    /// One block with its values, its type, and the blocks around it.
    Block {
        /// The id of the block.
        block: u64,
    },
    /// All blocks of a draft with their values.
    Draft {
        /// The id of the document.
        document: u64,
    },
    /// The HTML of a draft.
    Preview {
        /// The id of the document.
        document: u64,
    },
    /// Blocks of all drafts.
    Find {
        /// Each of these words is in the text of the block.
        #[serde(default)]
        words: String,
        /// The name of the type.
        #[serde(default, rename = "type")]
        kind: Option<String>,
        /// Only in this document.
        #[serde(default)]
        document: Option<u64>,
        /// Only blocks with a higher id, for the next part of a long list.
        #[serde(default)]
        after: Option<u64>,
    },
    /// What is different in a draft.
    Changes {
        /// The id of the document.
        document: u64,
        /// The id of the version, or nothing for the one that visitors see.
        #[serde(default)]
        version: Option<u64>,
    },
    /// The types.
    Types {
        /// The complete definitions of these ones. Without a name, only a list.
        #[serde(default)]
        names: Vec<String>,
        /// The settings as JSON Schema.
        #[serde(default)]
        schema: bool,
    },
    /// The versions, the newest first.
    Versions {
        /// Only versions with a lower id, for the next part of a long list.
        #[serde(default)]
        before: Option<u64>,
    },
    /// The documents of a version.
    Version {
        /// The id, or nothing for the one that visitors see.
        #[serde(default)]
        version: Option<u64>,
        /// Only paths after this one, for the next part of a long list.
        #[serde(default)]
        after: Option<String>,
    },
    /// A published document as JSON, and as HTML when its type has a template.
    Page {
        /// The path of the document.
        path: String,
        /// The id of the version, or nothing for the one that visitors see.
        #[serde(default)]
        version: Option<u64>,
    },
}

/// Answers a question with at most `room` bytes of JSON.
pub fn answer(snapshot: &Snapshot, ask: &Ask, room: usize, options: &QueryOptions) -> Result<Json> {
    if !snapshot.catalog().has_content() {
        return Err(InputError::new("the database has no website content").into());
    }
    let mut from = snapshot;
    let from = &mut from;
    let mut types = Types::default();
    let out = match ask {
        Ask::Documents { prefix, after } => {
            documents(snapshot, prefix, after.as_deref(), room, options)
        }
        Ask::Outline { document, path, block } => {
            outline(&mut types, from, (*document, path.as_deref(), *block))
        }
        Ask::Block { block } => one_block(&mut types, from, *block),
        Ask::Draft { document } => draft(&mut types, from, *document),
        Ask::Preview { document } => preview(&mut types, from, *document),
        Ask::Find { .. } => find(&mut types, snapshot, ask, options),
        Ask::Changes { document, version } => {
            let (old, version) = match find_version(from, *version) {
                Ok(found) => {
                    let entry = found.documents.iter().find(|entry| entry.id == *document);
                    let old = entry.map(|entry| body(from, &entry.sha256)).transpose()?;
                    (old.map_or(Vec::new(), |old| old.blocks), Some(found.id))
                }
                Err(_) if version.is_none() => (Vec::new(), None),
                Err(error) => return Err(error),
            };
            let found = Draft::get(from, *document)?;
            let blocks = found.blocks(from)?;
            let new = public_blocks(&mut types, from, blocks)?;
            let mut out = changes::between(&old, &new);
            out["settings"] = changes::settings(&old, &new, room / 2);
            out["document"] = found.id.into();
            out["revision"] = found.revision.into();
            out["version"] = version.into();
            Ok(out)
        }
        Ask::Types { names, schema } => read_types(&mut types, from, names, *schema),
        Ask::Versions { before } => versions(from, *before),
        Ask::Version { version, after } => {
            let found = find_version(from, *version)?;
            let mut out = line_of(&found, live(from)?);
            let after = after.as_deref().unwrap_or_default();
            let entries = found.documents.iter().filter(|entry| entry.path.as_str() > after);
            let all: Vec<_> = entries.map(|entry| json!(entry)).collect();
            fill(&mut out, "documents", all, room, "after", "path");
            Ok(out)
        }
        Ask::Page { path, version } => {
            let found = find_version(from, *version)?;
            page(snapshot, &found, path)
        }
    }?;
    let size = out.to_string().len();
    if size > room {
        let error = format!("the answer has {size} bytes, and the most here is {room}");
        let hint = "ask for the outline, and then for single blocks";
        return Err(InputError::new(error).hint(hint).into());
    }
    Ok(out)
}

/// Puts as many lines into an answer as fit, and says how to ask for the others.
fn fill(out: &mut Json, name: &str, lines: Vec<Json>, room: usize, cursor: &str, field: &str) {
    // Some bytes for the end.
    let mut left = room.saturating_sub(out.to_string().len() + 500);
    let count = lines.len();
    let mut list = Vec::new();
    for line in lines {
        let size = line.to_string().len() + 1;
        if size > left {
            break;
        }
        left -= size;
        list.push(line);
    }
    if let Some(last) = list.last().filter(|_| list.len() < count) {
        out["next"] = json!({ cursor: last[field] });
        out["left_out"] = (count - list.len()).into();
    }
    out[name] = list.into();
}

fn documents(
    snapshot: &Snapshot,
    prefix: &str,
    after: Option<&str>,
    room: usize,
    options: &QueryOptions,
) -> Result<Json> {
    let text = format!(
        "{DOCUMENTS} | where path != null and path starts_with $prefix and path > $after \
         | sort path | select id, path, revision"
    );
    let mut options = options.clone();
    options.params.set("prefix", Value::Str(prefix.to_owned().into()));
    options.params.set("after", Value::Str(after.unwrap_or_default().to_owned().into()));
    let found = snapshot.query(&text, &options)?;
    let lines = found.rows.iter().map(|row| {
        json!({ "document": number(&row[0]), "path": row[1].to_string(), "revision": number(&row[2]) })
    });
    let mut out = json!({});
    fill(&mut out, "documents", lines.collect(), room, "after", "path");
    Ok(out)
}

fn number(value: &Value<'_>) -> Option<u64> {
    crate::store::number_of(value)
}

/// The number of levels is as large as possible with at most [`MAX_LINES`] lines.
fn outline(
    types: &mut Types,
    from: &mut impl Source,
    (document, path, block): (Option<u64>, Option<&str>, Option<u64>),
) -> Result<Json> {
    let start = block.map(|id| Block::get(from, id)).transpose()?;
    let found = match (document, path, &start) {
        (Some(id), None, None) => Draft::get(from, id)?,
        (None, None, Some(start)) => Draft::get(from, start.document)?,
        (None, Some(path), None) => Draft::at(from, path)?.ok_or_else(|| {
            missing(format!("there is no document '{}'", cut(path))).hint("ask for the documents")
        })?,
        _ => return Err(wrong("outline needs one of document, path and block").into()),
    };
    let blocks = found.blocks(from)?;
    let mut levels: HashMap<u64, usize> = HashMap::with_capacity(blocks.len());
    let mut shown = Vec::new();
    for block in &blocks {
        let level = match &start {
            Some(start) if start.id == block.id => 0,
            None if block.parent.is_none() => 0,
            _ => match block.parent.and_then(|parent| levels.get(&parent)) {
                Some(level) => level + 1,
                None => continue,
            },
        };
        levels.insert(block.id, level);
        shown.push((level, block));
    }
    let mut lines = vec![0; shown.iter().map(|(level, _)| level + 1).max().unwrap_or(1)];
    shown.iter().for_each(|(level, _)| lines[*level] += 1);
    let mut sum = 0;
    let last = lines.iter().take_while(|count| {
        sum += **count;
        sum <= MAX_LINES
    });
    // The first level below the start is always there, also when it has too many blocks.
    let last = last.count().max(2) - 1;
    // For a block of the last level, the number of blocks in it.
    let mut inside: HashMap<u64, usize> = HashMap::new();
    let mut around = 0;
    for (level, block) in &shown {
        if *level <= last {
            around = block.id;
        } else {
            *inside.entry(around).or_default() += 1;
        }
    }
    let (mut out, mut count) = (String::new(), 0);
    let mut left_out = 0;
    for (level, block) in shown.iter().filter(|(level, _)| *level <= last) {
        if count == MAX_LINES {
            left_out += 1 + inside.get(&block.id).copied().unwrap_or(0);
            continue;
        }
        count += 1;
        let kind = types.get(from, block.kind)?.block;
        let mut words = String::new();
        crate::values::words(&kind.definition.settings, &block.settings, &mut words);
        out.push_str(&"  ".repeat(*level));
        out.push_str(&block.id.to_string());
        if let Some(slot) = &block.slot {
            out.push_str(&format!(" {slot}:"));
        }
        out.push_str(&format!(" {}", kind.name));
        if let Some(words) = first_words(&words) {
            out.push_str(&format!(" \"{words}\""));
        }
        if let Some(inside) = inside.get(&block.id) {
            out.push_str(&format!(" +{inside} inside"));
        }
        out.push('\n');
    }
    let mut answer = json!({
        "document": found.id, "path": found.path, "revision": found.revision,
        "blocks": blocks.len(), "outline": out,
    });
    if left_out > 0 {
        answer["left_out"] = left_out.into();
    }
    Ok(answer)
}

fn first_words(text: &str) -> Option<String> {
    let mut words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.is_empty() {
        return None;
    }
    if let Some((end, _)) = words.char_indices().nth(MAX_WORDS) {
        words.truncate(end);
        words.push('…');
    }
    Some(words.replace('"', "'"))
}

/// One step of the way to a block, for example `12 page`.
fn name(types: &mut Types, from: &mut impl Source, block: &Block) -> Result<String> {
    Ok(format!("{} {}", block.id, types.get(from, block.kind)?.block.name))
}

fn way(types: &mut Types, from: &mut impl Source, block: &Block) -> Result<Vec<String>> {
    let mut way = Vec::new();
    for outer in block.path(from)?.iter().rev() {
        way.push(name(types, from, outer)?);
    }
    Ok(way)
}

fn one_block(types: &mut Types, from: &mut impl Source, id: u64) -> Result<Json> {
    let block = Block::get(from, id)?;
    let found = Draft::get(from, block.document)?;
    let kind = types.get(from, block.kind)?;
    let mut slots: Map<String, Json> = Map::new();
    for slot in &kind.block.definition.slots {
        slots.insert(slot.name.clone(), json!([]));
    }
    for child in block.children(from)? {
        let line = name(types, from, &child)?;
        let slot = child.slot.unwrap_or_default();
        if let Some(list) = slots.entry(slot).or_insert_with(|| json!([])).as_array_mut() {
            // A block can have thousands of others in it.
            match list.len() {
                0..MAX_LINES => list.push(line.into()),
                MAX_LINES => list.push("and more, see its outline".into()),
                _ => {}
            }
        }
    }
    let mut out = json!({
        "block": id, "type": kind.block.name, "document": found.id, "path": found.path,
        "revision": found.revision, "inside": way(types, from, &block)?,
        "settings": block.settings, "slots": slots, "definition": kind.block.definition,
    });
    // The template says how it looks, and not what its values can be.
    if let Some(definition) = out["definition"].as_object_mut() {
        definition.remove("template");
    }
    if let Some(parent) = block.parent {
        let beside = Block::get(from, parent)?.children(from)?;
        let beside: Vec<_> = beside.iter().filter(|other| other.slot == block.slot).collect();
        let at = beside.iter().position(|other| other.id == id).unwrap_or(0);
        out["slot"] = block.slot.into();
        out["previous"] = at.checked_sub(1).map(|at| beside[at].id).into();
        out["following"] = beside.get(at + 1).map(|next| next.id).into();
    }
    Ok(out)
}

fn draft(types: &mut Types, from: &mut impl Source, id: u64) -> Result<Json> {
    let found = Draft::get(from, id)?;
    let mut blocks = Vec::new();
    for block in found.blocks(from)? {
        let kind = types.get(from, block.kind)?.block;
        blocks.push(PublicBlock {
            id: block.id,
            kind: kind.name.clone(),
            parent: block.parent,
            slot: block.slot,
            settings: crate::draft::known(&kind.definition.settings, &block.settings),
        });
    }
    Ok(json!({ "document": id, "path": found.path, "revision": found.revision, "blocks": blocks }))
}

/// The blocks of a draft as a publish would show them.
fn public_blocks(
    types: &mut Types,
    from: &mut impl Source,
    blocks: Vec<Block>,
) -> Result<Vec<PublicBlock>> {
    let mut out = Vec::with_capacity(blocks.len());
    for block in blocks {
        let kind = types.get(from, block.kind)?.block;
        out.push(PublicBlock {
            id: block.id,
            settings: crate::definition::public(&kind.definition.settings, &block.settings),
            kind: kind.name.clone(),
            parent: block.parent,
            slot: block.slot,
        });
    }
    Ok(out)
}

fn find(types: &mut Types, snapshot: &Snapshot, ask: &Ask, options: &QueryOptions) -> Result<Json> {
    /// The most blocks of an answer.
    const MAX_FOUND: usize = 20;
    let Ask::Find { words, kind, document, after } = ask else {
        return Err(wrong("this is no search").into());
    };
    let mut from = snapshot;
    let mut options = options.clone();
    let mut text = format!("{BLOCKS} | where id > $after");
    options.params.set("after", Value::Int(after.unwrap_or(0).cast_signed()));
    if let Some(document) = document {
        text.push_str(" and document = $document");
        options.params.set("document", Value::Int(document.cast_signed()));
    }
    if let Some(kind) = kind {
        text.push_str(" and type = $type");
        let kind = types.named(&mut from, kind)?;
        options.params.set("type", Value::Int(kind.id.cast_signed()));
    }
    let words: Vec<_> = words.split_whitespace().collect();
    if words.len() > MAX_SEARCH {
        return Err(wrong(format!("a search has at most {MAX_SEARCH} words")).into());
    }
    for (i, word) in words.iter().enumerate() {
        text.push_str(&format!(" and lower(text) contains $w{i}"));
        options.params.set(format!("w{i}"), Value::Str(word.to_lowercase().into()));
    }
    text.push_str(&format!(" | sort id | select id | take {}", MAX_FOUND + 1));
    let found = snapshot.query(&text, &options)?;
    let mut lines = Vec::new();
    let ids: Vec<u64> = found.rows.iter().filter_map(|row| number(&row[0])).collect();
    for id in ids.iter().take(MAX_FOUND) {
        let block = Block::get(&mut from, *id)?;
        let draft = Draft::get(&mut from, block.document)?;
        let kind = types.get(&mut from, block.kind)?.block;
        let mut text = String::new();
        crate::values::words(&kind.definition.settings, &block.settings, &mut text);
        lines.push(json!({
            "block": id, "type": kind.name, "document": draft.id, "path": draft.path,
            "revision": draft.revision, "inside": way(types, &mut from, &block)?,
            "text": around(&text, words.first().copied()),
        }));
    }
    let mut out = json!({ "blocks": lines });
    if ids.len() > MAX_FOUND {
        out["next"] = json!({ "after": ids[MAX_FOUND - 1] });
    }
    Ok(out)
}

/// The words around the first place of a word.
fn around(text: &str, word: Option<&str>) -> Option<String> {
    let word = word.unwrap_or_default().to_lowercase();
    let all: Vec<&str> = text.split_whitespace().collect();
    let at = all.iter().position(|other| other.to_lowercase().contains(&word)).unwrap_or(0);
    first_words(
        &all[at.saturating_sub(3)..].iter().take(MAX_WORDS).copied().collect::<Vec<_>>().join(" "),
    )
}

fn read_types(
    types: &mut Types,
    from: &mut impl Source,
    names: &[String],
    as_schema: bool,
) -> Result<Json> {
    let mut list = Vec::new();
    if !names.is_empty() {
        for name in names {
            let found = types.named(from, name)?;
            let definition = &found.block.definition;
            let part = if as_schema { schema(name, definition) } else { json!(definition) };
            let key = if as_schema { "schema" } else { "definition" };
            list.push(json!({ "type": name, "sha256": found.sha256, key: part }));
        }
        return Ok(json!({ "types": list }));
    }
    for id in from.all(TYPES)? {
        let found = types.get(from, id)?.block;
        let mut line = json!({ "type": found.name });
        if found.definition.document {
            line["document"] = true.into();
        }
        let slots: Vec<_> = found.definition.slots.iter().map(|slot| slot.name.as_str()).collect();
        if !slots.is_empty() {
            line["slots"] = slots.into();
        }
        if let Some(help) = &found.definition.help {
            line["help"] = help.as_str().into();
        }
        list.push(line);
    }
    Ok(json!({ "types": list }))
}

fn find_version(from: &mut impl Source, id: Option<u64>) -> Result<Version> {
    match id {
        Some(id) => Version::get(from, id),
        None => {
            let id = live(from)?;
            Version::get(from, id.ok_or_else(|| missing("nothing is published yet"))?)
        }
    }
}

fn line_of(version: &Version, live: Option<u64>) -> Json {
    let mut line = json!({ "version": version.id, "created": version.created, "by": version.by,
        "sha256": version.sha256, "count": version.documents.len() });
    if let Some(label) = &version.label {
        line["label"] = label.as_str().into();
    }
    if live == Some(version.id) {
        line["live"] = true.into();
    }
    line
}

fn versions(from: &mut impl Source, before: Option<u64>) -> Result<Json> {
    /// The most versions of an answer. Each has the list of all its documents.
    const MAX_VERSIONS: usize = 20;
    let live = live(from)?;
    let mut ids = from.all(VERSIONS)?;
    ids.retain(|id| before.is_none_or(|before| *id < before));
    let mut lines = Vec::new();
    for id in ids.iter().rev().take(MAX_VERSIONS) {
        lines.push(line_of(&Version::get(from, *id)?, live));
    }
    let mut out = json!({ "live": live, "versions": lines });
    if ids.len() > MAX_VERSIONS {
        out["next"] = json!({ "before": ids[ids.len() - MAX_VERSIONS] });
    }
    Ok(out)
}

fn page(snapshot: &Snapshot, version: &Version, path: &str) -> Result<Json> {
    let entry = version.documents.iter().find(|entry| entry.path == path);
    let entry = entry.ok_or_else(|| missing(format!("this version has no '{}'", cut(path))))?;
    let paths = version.documents.iter().map(|entry| (entry.id, entry.path.clone())).collect();
    let mut types = PublicTypes::default();
    let documents = types.with_shown(snapshot, &version.documents, entry.id)?;
    let main = &documents[&entry.id];
    let site = Site { documents: &documents, paths: &paths, origin: None };
    let mut out = json!({
        "version": version.id, "document": entry.id, "path": entry.path,
        "address": address(&entry.path), "sha256": entry.sha256, "blocks": main.blocks(),
        "media": main.media(),
    });
    if main.root().definition.head.is_some() {
        out["html"] = site.page(entry.id)?.html.into();
    }
    Ok(out)
}
