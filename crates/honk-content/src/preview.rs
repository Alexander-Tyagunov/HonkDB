//! The page of a draft, as a publish of all drafts would make it now. It changes nothing.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use honk_core::Result;
use serde_json::{Map, Value as Json, json};

use crate::cost::{MAX_VALUES, too_many_values};
use crate::definition::wrong;
use crate::public::{in_place, make};
use crate::render::{Document, Look, Site};
use crate::store::{Draft, Source, Types};
use crate::version::{Facts, costs};

/// The most documents that a preview reads.
const MAX_SHOWN: usize = 1000;

/// Makes the HTML of a document with the drafts that it shows. `media` has the id for the address of
/// each picture, because a preview uses pictures that are not on the site yet.
pub(crate) fn preview(types: &mut Types, from: &mut impl Source, id: u64) -> Result<Json> {
    let mut documents: BTreeMap<u64, Arc<Document>> = BTreeMap::new();
    let mut facts: HashMap<u64, (String, Facts)> = HashMap::new();
    let (mut paths, mut media) = (BTreeMap::new(), Map::new());
    let mut values = 0;
    let mut next = vec![id];
    while let Some(id) = next.pop() {
        if documents.contains_key(&id) {
            continue;
        }
        if documents.len() == MAX_SHOWN {
            return Err(wrong(format!("the page shows more than {MAX_SHOWN} documents")).into());
        }
        let draft = Draft::get(from, id)?;
        let path = draft.path.clone().unwrap_or_default();
        let made = make(types, from, &draft).map_err(|error| in_place(error, &path))?;
        // The sum of the page comes at the end, and the documents must fit into the memory before.
        values += made.facts.cost.values;
        if values > MAX_VALUES {
            return Err(too_many_values("page").into());
        }
        for name in &made.facts.names {
            // A link to a deleted document has no address. The publish refuses it.
            if let Some(path) = Draft::find(from, *name)?.and_then(|draft| draft.path) {
                paths.insert(*name, path);
            }
        }
        for (id, picture) in made.document.media() {
            media.insert(format!("/{}", picture.file()), (*id).into());
        }
        next.extend(&made.facts.shows);
        facts.insert(id, (path, made.facts));
        documents.insert(id, Arc::new(made.document));
    }
    costs(
        &facts.iter().map(|(id, (path, facts))| (*id, (path.as_str(), facts.clone()))).collect(),
    )?;
    let site = Site { documents: &documents, paths: &paths, origin: None };
    let look: &Look<'_> = &|| from.look();
    let is_page = documents[&id].root().definition.head.is_some();
    let html =
        if is_page { site.page_with(id, look)?.html } else { site.part_with(id, look)?.html };
    Ok(json!({ "document": id, "html": html, "media": media }))
}
