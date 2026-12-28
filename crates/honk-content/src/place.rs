//! The place of a block in the tree, and its rank in the slot.

use std::collections::BTreeSet;
use std::sync::Arc;

use honk_core::{InputError, Result, Value, Writer, cut};

use crate::cost::MAX_BLOCKS;
use crate::definition::{BlockType, wrong};
use crate::draft::Batch;
use crate::operation::{At, NewBlock};
use crate::store::{BLOCKS, Block, MAX_LEVELS, damaged, field};
use crate::uses::save;

/// The distance between two ranks at first. A new place is the middle of two, so at least 32 blocks fit
/// at one place before the slot gets new ranks.
pub(crate) const GAP: i64 = 1 << 32;

/// A place in a slot.
#[derive(Clone)]
pub(crate) struct Place {
    pub parent: Block,
    pub slot: String,
    pub rank: i64,
}

impl Batch {
    /// Finds the place for blocks of these types, one after the other, and makes sure that they can go
    /// there. `moved` is the block when it is in the document already, and `levels` how many levels of
    /// blocks come at most. The ranks are in the order of the types.
    pub(crate) fn place(
        &mut self,
        writer: &mut Writer<'_>,
        at: &At,
        kinds: &[Arc<BlockType>],
        moved: Option<&Block>,
        levels: usize,
    ) -> Result<(Place, Vec<i64>)> {
        let (sibling, is_after) = match (&at.into, &at.before, &at.after) {
            (Some(_), None, None) if at.slot.is_some() => (None, true),
            (None, Some(before), None) if at.slot.is_none() => (Some(before), false),
            (None, None, Some(after)) if at.slot.is_none() => (Some(after), true),
            _ => {
                let hint = r#"{"into": 12, "slot": "main"}, {"before": 13} or {"after": 13}"#;
                return Err(wrong("the place is not clear").hint(hint).into());
            }
        };
        let sibling = sibling.map(|id| self.id_of(id)).transpose()?;
        let sibling = sibling.map(|id| Block::get(writer, id)).transpose()?;
        let into = at.into.as_ref().map(|id| self.id_of(id)).transpose()?;
        let (parent, slot) = match (&sibling, &at.slot) {
            (Some(Block { parent: Some(parent), slot: Some(slot), .. }), _) => (*parent, slot),
            (None, Some(slot)) => (into.unwrap_or_default(), slot),
            _ => {
                let error = "nothing can be beside the first block of a document";
                return Err(wrong(error).hint("use into and slot").into());
            }
        };
        if moved.is_some_and(|moved| sibling.as_ref().is_some_and(|other| other.id == moved.id)) {
            return Err(wrong("a block cannot move beside itself").into());
        }
        let parent = Block::get(writer, parent)?;
        let path = parent.path(writer)?;
        if let Some(moved) = moved {
            if parent.document != moved.document {
                let hint = "add it to the other document, and delete it here";
                return Err(wrong("a block cannot move to another document").hint(hint).into());
            }
            if parent.id == moved.id || path.iter().any(|block| block.id == moved.id) {
                return Err(wrong("a block cannot move into itself").into());
            }
        }
        // The parent, the blocks around it, and what comes now.
        if path.len() + 1 + levels > MAX_LEVELS {
            return Err(too_deep().into());
        }
        let mut others = parent.children(writer)?;
        others.retain(|other| {
            other.slot.as_ref() == Some(slot) && moved.is_none_or(|moved| moved.id != other.id)
        });
        let outer = self.types.get(writer, parent.kind)?;
        for (i, kind) in kinds.iter().enumerate() {
            check_slot(&outer.block, slot, kind, others.len() + i + 1)?;
        }
        let next = match &sibling {
            None => others.len(),
            Some(sibling) => {
                let at = others.iter().position(|other| other.id == sibling.id);
                at.map_or(others.len(), |at| at + usize::from(is_after))
            }
        };
        let ranks = match between(&others, next, kinds.len()) {
            Some(ranks) => ranks,
            None => {
                spread(writer, &mut others)?;
                let ranks = between(&others, next, kinds.len());
                ranks.ok_or_else(|| damaged("the ranks"))?
            }
        };
        Ok((Place { slot: slot.clone(), parent, rank: 0 }, ranks))
    }
}

/// `count` ranks between the blocks before and after a position, or `None` when there are not enough
/// numbers. They have the same distance to each other, so each of the new gaps is as large as possible.
fn between(blocks: &[Block], position: usize, count: usize) -> Option<Vec<i64>> {
    // Two far ranks have a distance that is no i64.
    let rank = |block: &Block| i128::from(block.rank);
    let count = i128::try_from(count).ok()?;
    let before = position.checked_sub(1).map(|i| rank(&blocks[i]));
    let (first, step) = match (before, blocks.get(position).map(rank)) {
        (None, None) => (0, GAP.into()),
        (Some(before), None) => (before + i128::from(GAP), GAP.into()),
        (None, Some(after)) => (after - i128::from(GAP) * count, GAP.into()),
        (Some(before), Some(after)) => {
            let step = (after - before) / (count + 1);
            (before + step, step)
        }
    };
    let ranks = (0..count).map(|i| i64::try_from(first + step * i).ok());
    if step > 0 { ranks.collect() } else { None }
}

/// Gives the blocks of a slot new ranks with the full distance. The order stays, so the revisions stay
/// too: nothing changed for a client.
fn spread(writer: &mut Writer<'_>, blocks: &mut [Block]) -> Result<()> {
    for (i, block) in blocks.iter_mut().enumerate() {
        // At most 10,000 blocks are far from the limit of an i64.
        block.rank = i64::try_from(i).unwrap_or(0) * GAP;
        let change = [(field::RANK, Value::Int(block.rank))];
        writer.write_content(BLOCKS, |w| w.update(BLOCKS, block.id, &change))?;
    }
    Ok(())
}

/// The block with all blocks in it, each parent first, and the number of levels.
pub(crate) fn subtree(writer: &mut Writer<'_>, block: &Block) -> Result<(Vec<Block>, usize)> {
    let mut blocks = vec![block.clone()];
    let (mut start, mut levels) = (0, 0);
    while start < blocks.len() {
        levels += 1;
        if levels > MAX_LEVELS || blocks.len() > MAX_BLOCKS {
            return Err(damaged("the blocks have too many levels").into());
        }
        let end = blocks.len();
        for i in start..end {
            let children = blocks[i].children(writer)?;
            blocks.extend(children);
        }
        start = end;
    }
    Ok((blocks, levels))
}

pub(crate) fn delete_all(writer: &mut Writer<'_>, blocks: &[Block]) -> Result<()> {
    blocks
        .iter()
        .try_for_each(|block| save(writer, block.id, &BTreeSet::new(), false).map(drop))?;
    writer.write_content(BLOCKS, |w| blocks.iter().try_for_each(|block| w.delete(BLOCKS, block.id)))
}

pub(crate) fn too_deep() -> InputError {
    wrong(format!("a document has at most {MAX_LEVELS} levels"))
}

/// The number of levels of a new block.
pub(crate) fn height(block: &NewBlock) -> usize {
    1 + block.slots.values().flatten().map(height).max().unwrap_or(0)
}

pub(crate) fn check_root(kind: &BlockType) -> std::result::Result<(), InputError> {
    if kind.definition.document {
        return Ok(());
    }
    let error = format!("the type '{}' is not for the first block of a document", kind.name);
    Err(wrong(error).hint("its definition needs \"document\": true"))
}

/// Checks that a slot accepts a block, when it has `count` blocks with this one.
pub(crate) fn check_slot(
    outer: &BlockType,
    slot: &str,
    inner: &BlockType,
    count: usize,
) -> std::result::Result<(), InputError> {
    let slot = outer.slot(slot)?;
    let name = format!("the slot '{}' of {}", slot.name, outer.name);
    if inner.definition.document {
        let error = format!("the type '{}' is only for the first block of a document", inner.name);
        return Err(wrong(error).hint("to show a document here, use a document setting"));
    }
    if !slot.accepts.is_empty() && !slot.accepts.contains(&inner.name) {
        let error = format!("{name} does not accept the type '{}'", cut(&inner.name));
        return Err(wrong(error).hint(format!("permitted: {}", slot.accepts.join(", "))));
    }
    if slot.max.is_some_and(|max| count > max as usize) {
        return Err(wrong(format!("{name} has at most {} blocks", slot.max.unwrap_or_default())));
    }
    Ok(())
}
