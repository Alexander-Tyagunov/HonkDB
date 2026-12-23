//! Changes and searches in a tree of the compact layout. See [`crate::block`] for its cells.

use std::sync::Arc;

use crate::block::{self, join};
use crate::btree::{self, MAX_DEPTH, child, too_deep};
use crate::layout::Layout;
use crate::page::{Kind, LeafValue, Page, PageId};
use crate::pages::{PageSource, Workspace};
use crate::range::Cells;
use crate::{Direction, Error, Result};

/// A block in its page.
pub(crate) struct Block {
    page: Arc<Page>,
    at: usize,
}

impl Block {
    pub(crate) fn new(page: Arc<Page>, at: usize) -> Result<Self> {
        if page.layout() == Layout::Compact && page.is(Kind::Leaf) && at < page.count() {
            return Ok(Self { page, at });
        }
        Err(Error::Corrupt("the pages of a tree have different layouts".into()))
    }

    pub(crate) fn key(&self) -> &[u8] {
        self.page.key(self.at)
    }

    fn bytes(&self) -> &[u8] {
        match self.page.value(self.at) {
            LeafValue::Inline(bytes) => bytes,
            // A page with such a cell is not valid.
            LeafValue::Overflow { .. } => &[1, 0, 0],
        }
    }

    pub(crate) fn value(&self) -> &[u8] {
        block::value(self.key(), self.bytes())
    }

    pub(crate) fn decode(&self, ids: &mut Vec<u64>) {
        block::decode(self.bytes(), ids);
    }

    pub(crate) fn ids(&self) -> Vec<u64> {
        let mut ids = Vec::new();
        self.decode(&mut ids);
        ids
    }

    pub(crate) fn is_first(&self) -> bool {
        block::is_first(self.bytes())
    }

    /// The number of keys of this block that are not before `key`, when the block starts before it.
    pub(crate) fn keys_after(&self, key: &[u8]) -> usize {
        // All keys start with the value, so a different start puts all of them on one side.
        if self.key() >= key || !key.starts_with(self.value()) {
            return 0;
        }
        let ids = self.ids();
        ids.len() - block::count_before(self.value(), &ids, key)
    }

    /// The lowest id that the block can have.
    pub(crate) fn limit(&self) -> u64 {
        if block::is_first(self.bytes()) {
            return 0;
        }
        block::split(self.key()).map_or(0, |(_, id)| id)
    }
}

/// The last block that can have keys before `key`, or `key` itself.
pub(crate) fn floor(source: &dyn PageSource, root: PageId, key: &[u8]) -> Result<Option<Block>> {
    let mut id = root;
    // The nearest child on the left of the path. Its last block is the result when the leaf has
    // no lower one.
    let mut left = None;
    for _ in 0..if root == 0 { 0 } else { MAX_DEPTH } {
        let page = source.page(id)?;
        if page.is(Kind::Leaf) {
            return match (page.search(key), left) {
                (Ok(i), _) => Block::new(page, i).map(Some),
                (Err(0), None) => Ok(None),
                (Err(0), Some(id)) => last(source, id).map(Some),
                (Err(i), _) => Block::new(page, i - 1).map(Some),
            };
        }
        page.expect(Kind::Branch, id)?;
        let i = page.child_index(key);
        if i > 0 {
            left = Some(page.child(i - 1));
        }
        id = child(&page, i, id)?;
    }
    if root == 0 { Ok(None) } else { Err(too_deep()) }
}

fn last(source: &dyn PageSource, mut id: PageId) -> Result<Block> {
    for _ in 0..MAX_DEPTH {
        let page = source.page(id)?;
        let i = page.count().saturating_sub(1);
        if page.is(Kind::Leaf) {
            return Block::new(page, i);
        }
        page.expect(Kind::Branch, id)?;
        id = child(&page, i, id)?;
    }
    Err(too_deep())
}

/// The next block, when it has the same value.
fn next_block(source: &dyn PageSource, root: PageId, block: &Block) -> Result<Option<Block>> {
    let next = if block.at + 1 < block.page.count() {
        Some(Block::new(Arc::clone(&block.page), block.at + 1)?)
    } else {
        let after = [block.key(), &[0]].concat();
        let mut cells = Cells::new(source, root, Some(&after), None, Direction::Forward)?;
        cells.next_cell()?.map(|(page, at)| Block::new(Arc::clone(page), at)).transpose()?
    };
    // The first block of a value can only follow another value.
    Ok(next.filter(|next| !block::is_first(next.bytes()) && next.value() == block.value()))
}

pub(crate) fn contains(source: &dyn PageSource, root: PageId, key: &[u8]) -> Result<bool> {
    let Some((value, id)) = block::split(key) else { return Ok(false) };
    let found = floor(source, root, key)?.filter(|block| block.value() == value);
    Ok(found.is_some_and(|block| block.ids().binary_search(&id).is_ok()))
}

/// Adds and removes ids of one value. `changes` is sorted, and has each id one time with `true` to
/// add it. Returns the new root and the change of the number of keys.
pub(crate) fn change(
    ws: &mut Workspace<'_>,
    mut root: PageId,
    value: &[u8],
    mut changes: &[(u64, bool)],
) -> Result<(PageId, i64)> {
    let mut added = 0;
    while let Some((id, _)) = changes.first() {
        let found = floor(ws, root, &join(value, *id))?.filter(|block| block.value() == value);
        let Some(old) = found else {
            // The first block of a value is before all its keys, so the value is new.
            let ids: Vec<u64> = changes.iter().filter(|(_, add)| *add).map(|(id, _)| *id).collect();
            root = put(ws, root, value, value, &ids, true)?;
            return Ok((root, added + ids.len() as i64));
        };
        let mut next = None;
        let mut here = changes.len();
        if here > 1 {
            next = next_block(ws, root, &old)?;
            if let Some(next) = &next {
                here = changes.partition_point(|(id, _)| *id < next.limit()).max(1);
            }
        }
        let old_ids = old.ids();
        let mut ids = merge(&old_ids, &changes[..here]);
        changes = &changes[here..];
        if ids == old_ids {
            continue;
        }
        added += ids.len() as i64 - old_ids.len() as i64;

        let first = block::is_first(old.bytes());
        // An empty later block can go. An empty first block takes the ids of the next one.
        let joins =
            ids.len() < old_ids.len() && block::is_small(&ids) && (first || !ids.is_empty());
        if joins {
            next = next_block(ws, root, &old)?;
        }
        let next = next.filter(|_| joins).map(|next| (next.key().to_vec(), next.ids()));
        let old_key = old.key().to_vec();
        // The writer copies a page that has another owner.
        drop(old);
        if let Some((next_key, next_ids)) = next {
            root = remove(ws, root, &next_key)?;
            // In a damaged file, the ids of two blocks can overlap.
            if ids.last() >= next_ids.first() && !ids.is_empty() {
                return Err(Error::Corrupt("the ids of a value are in the wrong order".into()));
            }
            ids.extend(next_ids);
        }
        root = if ids.is_empty() {
            remove(ws, root, &old_key)?
        } else {
            put(ws, root, value, &old_key, &ids, ids.starts_with(&old_ids))?
        };
    }
    Ok((root, added))
}

fn merge(old: &[u64], changes: &[(u64, bool)]) -> Vec<u64> {
    let mut ids = Vec::with_capacity(old.len() + changes.len());
    let mut rest = old;
    for (id, add) in changes {
        let (before, after) = rest.split_at(rest.partition_point(|old| old < id));
        ids.extend_from_slice(before);
        if *add {
            ids.push(*id);
        }
        rest = after.strip_prefix(&[*id]).unwrap_or(after);
    }
    ids.extend_from_slice(rest);
    ids
}

/// Writes the ids of the block `first_key`, and of new blocks after it.
fn put(
    ws: &mut Workspace<'_>,
    mut root: PageId,
    value: &[u8],
    first_key: &[u8],
    ids: &[u64],
    fill: bool,
) -> Result<PageId> {
    let blocks = block::encode(value, ids, first_key.len() == value.len(), fill);
    for (i, (id, bytes)) in blocks.iter().enumerate() {
        let later = join(value, *id);
        let key = if i == 0 { first_key } else { &later };
        (root, _) = btree::put(ws, root, Layout::Compact, key, bytes)?;
    }
    Ok(root)
}

fn remove(ws: &mut Workspace<'_>, root: PageId, key: &[u8]) -> Result<PageId> {
    let root = btree::delete(ws, root, key)?;
    root.ok_or_else(|| Error::Corrupt("a block of ids is not in its tree".into()))
}
