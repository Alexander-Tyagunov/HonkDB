//! Complete drafts: one, many, and one as it was before.

use std::collections::HashMap;
use std::sync::Arc;

use honk_core::{ErrorCode, InputError, Result, State, Value};
use serde_json::{Value as Json, json};

use crate::cost::Room;
use crate::definition::BlockType;
use crate::draft::known;
use crate::read::number;
use crate::render::PublicBlock;
use crate::store::{
    BLOCKS, Block, DOCUMENTS, Draft, Source, TYPES, Types, View, in_order, json_of, missing,
};

/// An earlier draft can be this many revisions back.
const MAX_BACK: u64 = 10_000;

fn line(types: &mut Types, from: &mut View<'_>, draft: &Draft, blocks: Vec<Block>) -> Result<Json> {
    let mut out = Vec::with_capacity(blocks.len());
    for block in blocks {
        let kind = types.get(from, block.kind)?.block;
        out.push(shown(&kind, block));
    }
    let (id, path) = (draft.id, &draft.path);
    Ok(json!({ "document": id, "path": path, "revision": draft.revision, "blocks": out }))
}

/// A block with the values that its type knows, also the private ones.
fn shown(kind: &Arc<BlockType>, block: Block) -> PublicBlock {
    PublicBlock {
        id: block.id,
        kind: kind.name.clone(),
        parent: block.parent,
        slot: block.slot,
        settings: known(&kind.definition.settings, &block.settings),
    }
}

/// All blocks of a draft, now or directly after the change that gave it a revision.
pub(crate) fn draft(
    types: &mut Types,
    from: &mut View<'_>,
    id: u64,
    revision: Option<u64>,
) -> Result<Json> {
    // An earlier state is there for a deleted document too.
    let found = match revision {
        None => Draft::get(from, id)?,
        Some(_) => {
            Draft::find(from, id)?.ok_or_else(|| missing(format!("there is no document {id}")))?
        }
    };
    match revision {
        Some(revision) if revision != found.revision || found.path.is_none() => {
            earlier(from, &found, revision)
        }
        _ => {
            let blocks = found.blocks(from)?;
            line(types, from, &found, blocks)
        }
    }
}

/// Reads a revision from the history.
///
/// Each request that changes a block also changes the revision of its document, in the same change of
/// the database. So all blocks stay the same from this change until the one of the next revision, and
/// the state after it is the draft of this revision. The query reads the changes after it, and all
/// blocks one time.
fn earlier(from: &mut View<'_>, draft: &Draft, revision: u64) -> Result<Json> {
    let (snapshot, options) = (from.snapshot, from.options);
    let no_revision = |why: &str| {
        let error = format!("document {} has no revision {revision} to read", draft.id);
        InputError::new(error).code(ErrorCode::RecordNotFound).hint(why)
    };
    let back = draft.revision.checked_sub(revision).filter(|_| revision > 0);
    let back = back.ok_or_else(|| no_revision("the draft has a lower revision"))?;
    if back > MAX_BACK {
        return Err(no_revision("it is more than 10,000 changes ago").into());
    }
    // One change of the database makes one revision, so the change is not farther than this.
    let limit = usize::try_from(back).map_or(1, |back| back + 1);
    let changes = snapshot.record_history(DOCUMENTS, draft.id, limit)?;
    let found = changes.into_iter().find_map(|change| {
        let State::Record(fields) = change.after else { return None };
        let field = |name: &str| fields.iter().find(|(known, _)| known == name).map(|(_, v)| v);
        let is_it = number(field("revision")?) == Some(revision);
        is_it.then(|| (change.change.number, field("path").and_then(crate::store::text_of)))
    });
    let (change, path) = found.ok_or_else(|| no_revision("the history does not go back so far"))?;
    if path.is_none() {
        return Err(no_revision("this revision deleted the document").into());
    }

    // A query leaves out records that a role cannot see. These reads refuse such a role.
    from.ids(BLOCKS, "document", &Value::Int(draft.id.cast_signed()))?;
    from.ids(TYPES, "name", &Value::Str("".into()))?;

    let mut with_document = options.clone();
    with_document.params.set("document", Value::Int(draft.id.cast_signed()));
    let fields = "id, document, parent, slot, rank, type, revision, settings, text";
    let query =
        format!("{BLOCKS} as of change {change} | where document = $document | select {fields}");
    let mut blocks = Vec::new();
    for mut row in snapshot.query(&query, &with_document)?.rows {
        let id = number(&row.remove(0)).unwrap_or_default();
        blocks.push(Block::read(id, &row)?);
    }
    // Somebody can remove old states from the history for ever.
    let blocks = in_order(draft.id, blocks)
        .map_err(|_| no_revision("a part of it was removed from the history"))?;

    // The types can be other ones now, or gone.
    let query = format!("{TYPES} as of change {change} | select id, name, definition");
    let mut types: HashMap<u64, Arc<BlockType>> = HashMap::new();
    for row in snapshot.query(&query, options)?.rows {
        if let (Some(id), Some(definition)) = (number(&row[0]), json_of(&row[2])) {
            types.insert(id, Arc::new(BlockType::new(&row[1].to_string(), &definition)?));
        }
    }
    let mut out = Vec::with_capacity(blocks.len());
    for block in blocks {
        let kind = types.get(&block.kind);
        let kind = kind.ok_or_else(|| no_revision("a type was removed from the history"))?;
        out.push(shown(kind, block));
    }
    Ok(json!({ "document": draft.id, "path": path, "revision": revision, "blocks": out }))
}

/// Many drafts, as many as fit into an answer.
pub(crate) fn drafts(
    types: &mut Types,
    from: &mut View<'_>,
    listed: Vec<Draft>,
    only_first: bool,
    room: usize,
) -> Result<Json> {
    let mut room = Room::new(room);
    let mut out = json!({});
    let (mut list, mut last): (Vec<Json>, _) = (Vec::new(), None);
    for draft in listed {
        let blocks = if only_first { vec![draft.first(from)?] } else { draft.blocks(from)? };
        let line = line(types, from, &draft, blocks)?;
        if room.take(&line).is_break() {
            out["next"] = json!({ "after": last });
            break;
        }
        list.push(line);
        last = draft.path;
    }
    out["documents"] = list.into();
    Ok(out)
}
