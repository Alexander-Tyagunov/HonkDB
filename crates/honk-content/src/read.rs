//! What a client can read. An agent has room for a few thousand words, so each answer has a limit of
//! bytes, and says what is not in it.
//!
//! An answer about a draft has the `revision` of its document. The client sends it back as `seen`.

use std::collections::HashMap;
use std::time::Instant;

use honk_core::{InputError, QueryOptions, Result, Snapshot, Value, cut};
use serde::Deserialize;
use serde_json::{Map, Value as Json, json};

use crate::changes;
use crate::definition::wrong;
use crate::drafts::{draft, drafts};
use crate::find::find;
use crate::preview::preview;
use crate::public_read::{find_version, line_of, pages, versions};
use crate::render::PublicBlock;
use crate::restore::changed_files;
use crate::schema::schema;
use crate::store::{
    Block, DOCUMENTS, Draft, Source, TYPES, Types, View, damaged, missing, text_of,
};
use crate::uses::no_content;
use crate::version::{Body, body, live};

/// The most lines of a list.
const MAX_LINES: usize = 200;
/// The most characters of the first words of a block.
const MAX_WORDS: usize = 60;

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
        /// An earlier revision, from the history.
        #[serde(default)]
        revision: Option<u64>,
    },
    /// Many drafts with all blocks, in the order of their paths. An answer has as many as fit into it.
    Drafts {
        /// Only paths that start with this.
        #[serde(default)]
        prefix: String,
        /// Only paths after this one, for the next part of a long list.
        #[serde(default)]
        after: Option<String>,
        /// Only the first block of each, for example to show a list with all titles.
        #[serde(default)]
        first: bool,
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
    /// The shared settings.
    Settings {
        /// All settings of these ones. Without a name, only a list with the types that use them.
        #[serde(default)]
        names: Vec<String>,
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
    /// Published documents as JSON, and as HTML when they have a head, in the order of their paths. An
    /// answer has as many as fit into it.
    Pages {
        /// Only the document with this path.
        #[serde(default)]
        path: Option<String>,
        /// Only paths after this one, for the next part of a long list.
        #[serde(default)]
        after: Option<String>,
        /// The id of the version, or nothing for the one that visitors see.
        #[serde(default)]
        version: Option<u64>,
        /// The address of the site, such as `https://example.com`. A link to a page then shows its
        /// picture on other sites.
        #[serde(default)]
        origin: Option<String>,
    },
}

/// Answers a question with at most `room` bytes of JSON.
pub fn answer(snapshot: &Snapshot, ask: &Ask, room: usize, options: &QueryOptions) -> Result<Json> {
    if !snapshot.catalog().has_content() {
        return Err(no_content().into());
    }
    // All queries and reads of the answer have one limit for the time.
    let started = options.started.or_else(|| Some(Instant::now()));
    let options = &QueryOptions { started, ..options.clone() };
    let from = &mut View::new(snapshot, options);
    let mut types = Types::default();
    let out = match ask {
        Ask::Documents { prefix, after } => {
            let listed = listed(snapshot, prefix, after.as_deref(), options)?;
            let lines = listed.iter().map(|draft| {
                json!({ "document": draft.id, "path": draft.path, "revision": draft.revision })
            });
            let mut out = json!({});
            fill(&mut out, "documents", lines.collect(), room, "after", "path");
            Ok(out)
        }
        Ask::Outline { document, path, block } => {
            outline(&mut types, from, (*document, path.as_deref(), *block))
        }
        Ask::Block { block } => one_block(&mut types, from, *block),
        Ask::Draft { document, revision } => draft(&mut types, from, *document, *revision),
        Ask::Drafts { prefix, after, first } => {
            let listed = listed(snapshot, prefix, after.as_deref(), options)?;
            drafts(&mut types, from, listed, *first, room)
        }
        Ask::Preview { document } => preview(&mut types, from, *document),
        Ask::Find { .. } => find(&mut types, from, ask),
        Ask::Changes { document, version } => {
            let (old, version): (Option<Body>, _) = match find_version(from, *version) {
                Ok(found) => {
                    let entry = found.documents.iter().find(|entry| entry.id == *document);
                    let old = entry.map(|entry| body(from, &entry.sha256)).transpose()?;
                    (old, Some(found.id))
                }
                Err(_) if version.is_none() => (None, None),
                Err(error) => return Err(error),
            };
            let found = Draft::get(from, *document)?;
            let blocks = found.blocks(from)?;
            let new = public_blocks(&mut types, from, blocks)?;
            let (old, media) = old.map_or_else(Default::default, |old| (old.blocks, old.media));
            let mut out = changes::between(&old, &new);
            out["settings"] = changes::settings(&old, &new, room / 2);
            let media = changed_files(&mut types, from, &new, &media)?;
            if !media.is_empty() {
                out["media"] = media.into();
            }
            out["document"] = found.id.into();
            out["revision"] = found.revision.into();
            out["version"] = version.into();
            Ok(out)
        }
        Ask::Types { names, schema } => read_types(&mut types, from, names, *schema),
        Ask::Settings { names } => crate::shared::read(&mut types, from, names),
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
        Ask::Pages { path, after, version, origin } => {
            let found = find_version(from, *version)?;
            let only = path.as_deref().map(|path| (path, true));
            pages(
                from,
                &found,
                only.or(after.as_deref().map(|p| (p, false))),
                origin.as_deref(),
                room,
            )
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

/// The documents with these paths.
fn listed(
    snapshot: &Snapshot,
    prefix: &str,
    after: Option<&str>,
    options: &QueryOptions,
) -> Result<Vec<Draft>> {
    let text = format!(
        "{DOCUMENTS} | where path != null and path starts_with $prefix and path > $after \
         | sort path | select id, path, revision, size"
    );
    let mut options = options.clone();
    options.params.set("prefix", Value::Str(prefix.to_owned().into()));
    options.params.set("after", Value::Str(after.unwrap_or_default().to_owned().into()));
    let found = snapshot.query(&text, &options)?;
    let draft = |row: &Vec<Value<'_>>| {
        let size = usize::try_from(number(&row[3])?).ok()?;
        let (id, revision) = (number(&row[0])?, number(&row[2])?);
        Some(Draft { id, path: text_of(&row[1]), revision, size })
    };
    let listed: Option<Vec<_>> = found.rows.iter().map(draft).collect();
    Ok(listed.ok_or_else(|| damaged("the list of the documents"))?)
}

pub(crate) fn number(value: &Value<'_>) -> Option<u64> {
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
        "block_count": blocks.len(), "outline": out,
    });
    if left_out > 0 {
        answer["left_out"] = left_out.into();
    }
    Ok(answer)
}

pub(crate) fn first_words(text: &str) -> Option<String> {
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

pub(crate) fn way(types: &mut Types, from: &mut impl Source, block: &Block) -> Result<Vec<String>> {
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
