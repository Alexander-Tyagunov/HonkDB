//! A version of the site, and what must be true for all its documents together.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use honk_core::{Result, Snapshot, Value, Writer};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::definition::{BlockType, wrong};
use crate::draft::name_of;
use crate::render::{Document, MAX_BLOCKS, MAX_PAGE, Picture, PublicBlock, too_large, too_many};
use crate::store::{
    FACTS, PUBLISHED, SITE, SITE_ID, Source, VERSIONS, damaged, json_of, missing, number_of,
    text_of,
};

/// The most documents of a site.
pub const MAX_DOCUMENTS: usize = 100_000;

/// One document of a version.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// The id of the document.
    pub id: u64,
    /// Its path in this version.
    pub path: String,
    /// The SHA-256 of its content.
    pub sha256: String,
}

/// The content of a published document.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Body {
    /// The SHA-256 of the definition of each type that it uses.
    pub types: BTreeMap<String, String>,
    /// The pictures and fonts, by the id in the values.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub media: BTreeMap<u64, Picture>,
    /// The blocks, each parent before its children.
    pub blocks: Vec<PublicBlock>,
}

/// What a check of a version needs to know about a document, without its content.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Facts {
    pub blocks: usize,
    /// The bytes of its HTML without the documents that it shows.
    pub bytes: usize,
    /// The documents that its page shows, each as often as it does.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shows: Vec<u64>,
    /// All documents in its values.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub names: BTreeSet<u64>,
    /// It is only a part of pages: it has a template and no head.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_part: bool,
    /// The SHA-256 of its types, by their names.
    pub types: BTreeMap<String, String>,
    /// The SHA-256 of its pictures and fonts.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub media: BTreeSet<String>,
}

impl Facts {
    pub(crate) fn of(document: &Document, types: &BTreeMap<String, String>) -> Result<Self> {
        let root = &document.root().definition;
        let has_template = root.template.is_some();
        Ok(Self {
            blocks: document.blocks().len(),
            bytes: if has_template { document.own_size()? } else { 0 },
            shows: if has_template { document.uses() } else { Vec::new() },
            names: document.names(),
            is_part: has_template && root.head.is_none(),
            types: types.clone(),
            media: document.media().values().map(|picture| picture.sha256.clone()).collect(),
        })
    }
}

/// A version of the site.
#[derive(Clone, Debug)]
pub struct Version {
    /// Its id.
    pub id: u64,
    /// The name that somebody gave it.
    pub label: Option<String>,
    /// When it was made.
    pub created: String,
    /// Who made it.
    pub by: String,
    /// The SHA-256 of the list of its documents.
    pub sha256: String,
    /// Its documents, in the order of their paths.
    pub documents: Vec<Entry>,
}

impl Version {
    pub(crate) fn get(from: &mut impl Source, id: u64) -> Result<Self> {
        let values = from.record(VERSIONS, id)?;
        let values = values.ok_or_else(|| missing(format!("there is no version {id}")))?;
        let [label, created, by, sha256, documents] = values.as_slice() else {
            return Err(damaged("a version").into());
        };
        let documents = json_of(documents).and_then(|json| serde_json::from_value(json).ok());
        let documents = documents.ok_or_else(|| damaged("the documents of a version"))?;
        Ok(Self {
            id,
            label: text_of(label),
            created: created.to_string(),
            by: name_of(Some(by)),
            sha256: name_of(Some(sha256)),
            documents,
        })
    }

    /// The version that visitors see, or `None` before the first publish.
    pub fn live(snapshot: &Snapshot) -> Result<Option<Self>> {
        let mut from = snapshot;
        live(&mut from)?.map(|id| Self::get(&mut from, id)).transpose()
    }

    /// The version with this id.
    pub fn read(snapshot: &Snapshot, id: u64) -> Result<Self> {
        let mut from = snapshot;
        Self::get(&mut from, id)
    }
}

pub(crate) fn live(from: &mut impl Source) -> Result<Option<u64>> {
    let values = from.record(SITE, SITE_ID)?;
    let values = values.ok_or_else(|| damaged("the record of the live version is missing"))?;
    Ok(values.first().and_then(number_of))
}

/// The id of the record with a SHA-256.
pub(crate) fn id_of(from: &mut impl Source, collection: &str, sha256: &str) -> Result<Option<u64>> {
    Ok(from.ids(collection, "sha256", &Value::Str(sha256.into()))?.first().copied())
}

/// The JSON of a record in [`PUBLISHED`] or [`FACTS`].
fn part<T: for<'a> Deserialize<'a>>(
    from: &mut impl Source,
    collection: &str,
    sha256: &str,
) -> Result<T> {
    let id = id_of(from, collection, sha256)?;
    let values = id.map(|id| from.record(collection, id)).transpose()?.flatten();
    let json = values.and_then(|values| json_of(values.get(1)?));
    let read = json.and_then(|json| serde_json::from_value(json).ok());
    Ok(read.ok_or_else(|| damaged("a published document is missing"))?)
}

pub(crate) fn facts(from: &mut impl Source, sha256: &str) -> Result<Facts> {
    part(from, FACTS, sha256)
}

/// Reads the content of a published document.
pub(crate) fn body(from: &mut impl Source, sha256: &str) -> Result<Body> {
    part(from, PUBLISHED, sha256)
}

/// The published types, each read one time.
#[derive(Debug, Default)]
pub struct PublicTypes(HashMap<String, Arc<BlockType>>);

impl PublicTypes {
    fn get(&mut self, from: &mut impl Source, name: &str, sha256: &str) -> Result<Arc<BlockType>> {
        if let Some(known) = self.0.get(sha256) {
            return Ok(Arc::clone(known));
        }
        let definition: Json = part(from, PUBLISHED, sha256)?;
        let block = Arc::new(BlockType::new(name, &definition)?);
        self.0.insert(sha256.to_owned(), Arc::clone(&block));
        Ok(block)
    }

    /// Reads a published document for a page.
    pub fn document(&mut self, snapshot: &Snapshot, sha256: &str) -> Result<(Body, Document)> {
        let mut from = snapshot;
        let body = body(&mut from, sha256)?;
        let mut types = BTreeMap::new();
        for (name, sha256) in &body.types {
            types.insert(name.clone(), self.get(&mut from, name, sha256)?);
        }
        let document = Document::new(types, body.blocks.clone(), body.media.clone())?;
        Ok((body, document))
    }

    /// Reads a document and all that its page shows. The publish made sure that they are not too large.
    pub fn with_shown(
        &mut self,
        snapshot: &Snapshot,
        entries: &[Entry],
        id: u64,
    ) -> Result<BTreeMap<u64, Arc<Document>>> {
        let (mut documents, mut next) = (BTreeMap::new(), vec![id]);
        while let Some(id) = next.pop() {
            if documents.contains_key(&id) {
                continue;
            }
            let entry = entries.iter().find(|entry| entry.id == id);
            let entry = entry.ok_or_else(|| damaged("a document of a version is missing"))?;
            let (_, document) = self.document(snapshot, &entry.sha256)?;
            next.extend(document.uses());
            documents.insert(id, Arc::new(document));
        }
        Ok(documents)
    }
}

/// Checks the documents of a version together.
///
/// The documents that a page shows make a graph, and its page can be much larger than all documents: 20
/// documents that each show the next one two times make a million copies. The size of a page is its own
/// size and the sizes of all that it shows. This counts each document one time, when all that it shows
/// are done, so the time is linear in the documents and in `shows`.
pub(crate) fn check_version(
    writer: &mut Writer<'_>,
    entries: &[Entry],
    made: &HashMap<String, Facts>,
) -> Result<()> {
    if entries.len() > MAX_DOCUMENTS {
        return Err(wrong(format!("a site has at most {MAX_DOCUMENTS} documents")).into());
    }
    if let Some(pair) = entries.windows(2).find(|pair| pair[0].path == pair[1].path) {
        let error = format!(
            "documents {} and {} both have the path '{}'",
            pair[0].id, pair[1].id, pair[0].path
        );
        let hint = "publish both of them: one has another path in its draft";
        return Err(wrong(error).hint(hint).into());
    }
    let mut all: HashMap<u64, (&str, Facts)> = HashMap::with_capacity(entries.len());
    for entry in entries {
        let facts = match made.get(&entry.sha256) {
            Some(made) => made.clone(),
            None => facts(writer, &entry.sha256)?,
        };
        all.insert(entry.id, (entry.path.as_str(), facts));
    }
    for (path, facts) in all.values() {
        for id in &facts.names {
            let error = match all.get(id) {
                None => format!("document {id} is not on the site"),
                Some((_, other)) if other.is_part && !facts.shows.contains(id) => {
                    format!("document {id} is only a part of pages, so nothing can link to it")
                }
                Some(_) => continue,
            };
            let hint = "publish it too, or remove it from the page";
            return Err(wrong(error).context(path).hint(hint).into());
        }
    }
    sizes(&all)
}

/// Checks the size of each page, and that no documents show each other in a circle.
pub(crate) fn sizes(all: &HashMap<u64, (&str, Facts)>) -> Result<()> {
    // `None` for a document whose parts are not done, so a second visit is a circle.
    let mut done: HashMap<u64, Option<(usize, usize)>> = HashMap::with_capacity(all.len());
    for start in all.keys() {
        let mut stack = vec![(*start, 0)];
        while let Some((id, next)) = stack.pop() {
            let Some((path, facts)) = all.get(&id) else { continue };
            if next == 0 && done.contains_key(&id) {
                continue;
            }
            done.entry(id).or_insert(None);
            if let Some(shown) = facts.shows.get(next) {
                stack.push((id, next + 1));
                match done.get(shown) {
                    Some(None) => {
                        let error = "the documents show each other in a circle";
                        return Err(wrong(error).context(path).into());
                    }
                    Some(Some(_)) => {}
                    None => stack.push((*shown, 0)),
                }
                continue;
            }
            let (mut blocks, mut bytes) = (facts.blocks, facts.bytes);
            for shown in &facts.shows {
                let (more, larger) = done.get(shown).copied().flatten().unwrap_or_default();
                // Each number is at most the limit here, so this never becomes too large.
                (blocks, bytes) = (blocks + more, bytes + larger);
                if blocks > MAX_BLOCKS {
                    return Err(too_many().context(path).into());
                }
                if bytes > MAX_PAGE {
                    return Err(too_large().context(path).into());
                }
            }
            done.insert(id, Some((blocks, bytes)));
        }
    }
    Ok(())
}
