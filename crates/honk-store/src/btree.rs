//! Copy-on-write B+tree operations. A root of 0 is an empty tree.

use std::sync::Arc;

use crate::block;
use crate::compact::{Block, floor};
use crate::layout::{Layout, Sum};
use crate::page::{
    CAPACITY, Kind, LeafValue, Page, PageId, branch_cell, leaf_cell, needs_overflow,
};
use crate::pages::{Bytes, PageSource, Workspace, read_value};
use crate::{Error, Result};

/// A limit for the tree height. A deeper path means a loop in a damaged file.
pub(crate) const MAX_DEPTH: usize = 32;
/// A node with less data than this tries to merge with a sibling.
const MERGE_BELOW: usize = CAPACITY / 4;

struct Split {
    key: Vec<u8>,
    right: PageId,
}

/// Finds the leaf for `key`.
fn find_leaf(source: &dyn PageSource, root: PageId, key: &[u8]) -> Result<Arc<Page>> {
    let mut id = root;
    for _ in 0..MAX_DEPTH {
        let page = source.page(id)?;
        if page.is(Kind::Leaf) {
            return Ok(page);
        }
        page.expect(Kind::Branch, id)?;
        id = child(&page, page.child_index(key), id)?;
    }
    Err(too_deep())
}

pub(crate) fn too_deep() -> Error {
    Error::Corrupt("a tree is too deep".into())
}

pub(crate) fn child(page: &Page, i: usize, id: PageId) -> Result<PageId> {
    if i < page.count() {
        return Ok(page.child(i));
    }
    Err(Error::Corrupt(format!("branch page {id} is empty")))
}

pub(crate) fn get(source: &dyn PageSource, root: PageId, key: &[u8]) -> Result<Option<Bytes>> {
    if root == 0 {
        return Ok(None);
    }
    let leaf = find_leaf(source, root, key)?;
    match leaf.search(key) {
        Ok(i) => read_value(source, leaf, i).map(Some),
        Err(_) => Ok(None),
    }
}

pub(crate) fn length_of(
    source: &dyn PageSource,
    root: PageId,
    key: &[u8],
) -> Result<Option<usize>> {
    if root == 0 {
        return Ok(None);
    }
    let leaf = find_leaf(source, root, key)?;
    Ok(leaf.search(key).ok().map(|i| match leaf.value(i) {
        LeafValue::Inline(value) => value.len(),
        LeafValue::Overflow { len, .. } => len,
    }))
}

/// Stores a value. Returns the new root and the change of the counts. A new tree gets `layout`.
pub(crate) fn put(
    ws: &mut Workspace<'_>,
    root: PageId,
    layout: Layout,
    key: &[u8],
    value: &[u8],
) -> Result<(PageId, Sum)> {
    let needs_overflow = layout != Layout::Compact && needs_overflow(key, value);
    let overflow = needs_overflow.then(|| ws.write_overflow(value)).transpose()?;
    let cell = leaf_cell(key, value, overflow);
    let root =
        if root == 0 { ws.add(Page::node(Kind::Leaf, layout, ws.reserved()))? } else { root };
    let (left, split, change) = put_at(ws, root, layout, key, &cell, 0)?;
    let root = match split {
        None => left,
        Some(split) => {
            let (left_page, right_page) = (ws.page(left)?, ws.page(split.right)?);
            let mut page = Page::node(Kind::Branch, layout, ws.reserved());
            page.insert_cell(0, &branch_cell(layout, &[], left, left_page.sum()));
            page.insert_cell(1, &branch_cell(layout, &split.key, split.right, right_page.sum()));
            ws.add(page)?
        }
    };
    Ok((root, change))
}

fn put_at(
    ws: &mut Workspace<'_>,
    id: PageId,
    layout: Layout,
    key: &[u8],
    cell: &[u8],
    depth: usize,
) -> Result<(PageId, Option<Split>, Sum)> {
    if depth == MAX_DEPTH {
        return Err(too_deep());
    }
    // Release the page before the change. A second owner would force a copy.
    let page = ws.page(id)?;
    if page.layout() != layout {
        return Err(Error::Corrupt(format!("page {id} has the layout of another tree")));
    }
    if page.is(Kind::Leaf) {
        let found = page.search(key);
        // The plain layout stores no counts, but the caller must know if the key is new.
        let old = found.map_or(Sum::default(), |i| match layout {
            Layout::Compact => page.sum_of(i),
            _ => Sum::ONE_KEY,
        });
        drop(page);
        let id = ws.cow(id)?;
        if let Ok(i) = found {
            remove_leaf_cell(ws, id, i)?;
        }
        let (Ok(i) | Err(i)) = found;
        let new = match layout {
            Layout::Compact => block::sum(&cell[cell.len() - value_len(cell)..]),
            _ => Sum::ONE_KEY,
        };
        return Ok((id, insert_or_split(ws, id, i, cell)?, new - old));
    }
    page.expect(Kind::Branch, id)?;
    let i = page.child_index(key);
    let old_child = child(&page, i, id)?;
    drop(page);
    let id = ws.cow(id)?;
    let (new_child, split, change) = put_at(ws, old_child, layout, key, cell, depth + 1)?;
    let right = match &split {
        Some(split) => ws.page(split.right)?.sum(),
        None => Sum::default(),
    };
    set_child(ws, id, i, new_child, change - right)?;
    let split = match split {
        Some(s) => insert_or_split(ws, id, i + 1, &branch_cell(layout, &s.key, s.right, right))?,
        None => None,
    };
    Ok((id, split, change))
}

/// The length of the value in a leaf cell that has no overflow.
fn value_len(cell: &[u8]) -> usize {
    u32::from_le_bytes([cell[2], cell[3], cell[4], cell[5]]) as usize
}

/// Writes a new child and changes its counts.
fn set_child(
    ws: &mut Workspace<'_>,
    id: PageId,
    i: usize,
    child: PageId,
    change: Sum,
) -> Result<()> {
    let page = branch_mut(ws, id, i)?;
    let sum = match page.layout() {
        Layout::Plain => Sum::default(),
        _ => page.sum_of(i) + change,
    };
    if !sum.is_valid() {
        return Err(wrong_count(id));
    }
    page.set_child(i, child, sum);
    Ok(())
}

pub(crate) fn wrong_count(id: PageId) -> Error {
    Error::Corrupt(format!("page {id} has a wrong number of keys"))
}

/// Gives access to child `i` of a private branch. In a damaged file, the page of a parent can
/// also be the page of its child. Then a change of the child changed the parent.
fn branch_mut<'w>(ws: &'w mut Workspace<'_>, id: PageId, i: usize) -> Result<&'w mut Page> {
    let page = ws.page_mut(id)?;
    page.expect(Kind::Branch, id)?;
    child(page, i, id)?;
    Ok(page)
}

fn remove_leaf_cell(ws: &mut Workspace<'_>, id: PageId, i: usize) -> Result<()> {
    if let LeafValue::Overflow { head, len } = ws.page_mut(id)?.value(i) {
        ws.release_overflow(head, len)?;
    }
    ws.page_mut(id)?.remove_cell(i);
    Ok(())
}

fn insert_or_split(
    ws: &mut Workspace<'_>,
    id: PageId,
    i: usize,
    cell: &[u8],
) -> Result<Option<Split>> {
    if ws.page_mut(id)?.insert_cell(i, cell) {
        return Ok(None);
    }
    let old = ws.page_mut(id)?.clone();
    let kind = if old.is(Kind::Leaf) { Kind::Leaf } else { Kind::Branch };
    let mut cells: Vec<&[u8]> = (0..old.count()).map(|n| old.cell(n)).collect();
    cells.insert(i, cell);

    // An append fills the left page completely. This keeps sequential loads compact.
    let middle = if i == old.count() { i } else { balanced_split(&cells) };
    let layout = old.layout();
    let empty = Page::node(kind, layout, old.reserved());
    let (left, right) = (fill(&empty, &cells[..middle]), fill(&empty, &cells[middle..]));
    let first = right.key(0);
    let key = match kind {
        Kind::Leaf => {
            let last = left.key(left.count() - 1);
            let common = first.iter().zip(last).take_while(|(a, b)| a == b).count();
            first[..common + 1].to_vec()
        }
        _ => first.to_vec(),
    };
    *ws.page_mut(id)? = left;
    Ok(Some(Split { key, right: ws.add(right)? }))
}

/// Chooses the first position where the left half holds at least half of the bytes.
fn balanced_split(cells: &[&[u8]]) -> usize {
    let total: usize = cells.iter().map(|c| c.len() + 2).sum();
    let mut left = 0;
    let fits = cells.iter().take_while(|c| {
        let more = left < total / 2;
        left += c.len() + 2;
        more
    });
    fits.count().clamp(1, cells.len() - 1)
}

fn fill(empty: &Page, cells: &[&[u8]]) -> Page {
    let mut page = empty.clone();
    for (i, cell) in cells.iter().enumerate() {
        assert!(page.insert_cell(i, cell), "each half of a split fits in a page");
    }
    page
}

/// Removes a key. Returns the new root, or `None` when the key does not exist.
pub(crate) fn delete(ws: &mut Workspace<'_>, root: PageId, key: &[u8]) -> Result<Option<PageId>> {
    if root == 0 {
        return Ok(None);
    }
    let leaf = find_leaf(ws, root, key)?;
    let Ok(i) = leaf.search(key) else { return Ok(None) };
    let change = Sum::default() - leaf.sum_of(i);
    drop(leaf);
    let mut root = delete_at(ws, root, key, change, 0)?;
    for _ in 0..MAX_DEPTH {
        let page = ws.page(root)?;
        match page.count() {
            0 => {
                ws.release(root);
                return Ok(Some(0));
            }
            1 if page.is(Kind::Branch) => {
                ws.release(root);
                root = page.child(0);
            }
            _ => return Ok(Some(root)),
        }
    }
    Err(too_deep())
}

fn delete_at(
    ws: &mut Workspace<'_>,
    id: PageId,
    key: &[u8],
    change: Sum,
    depth: usize,
) -> Result<PageId> {
    if depth == MAX_DEPTH {
        return Err(too_deep());
    }
    let page = ws.page(id)?;
    let id = ws.cow(id)?;
    if page.is(Kind::Leaf) {
        // The caller found the key, so only a page with two parents can miss it here.
        let missing = |_| Error::Corrupt(format!("page {id} has two owners"));
        let i = page.search(key).map_err(missing)?;
        drop(page);
        remove_leaf_cell(ws, id, i)?;
        return Ok(id);
    }
    page.expect(Kind::Branch, id)?;
    let i = page.child_index(key);
    let new_child = delete_at(ws, child(&page, i, id)?, key, change, depth + 1)?;
    drop(page);
    set_child(ws, id, i, new_child, change)?;
    rebalance(ws, id, i)?;
    Ok(id)
}

/// Drops child `i` when it is empty, or merges it with a sibling when it is small.
fn rebalance(ws: &mut Workspace<'_>, parent: PageId, i: usize) -> Result<()> {
    let page = ws.page(parent)?;
    let small = ws.page(page.child(i))?;
    if small.count() == 0 {
        ws.release(page.child(i));
        branch_mut(ws, parent, i)?.remove_cell(i);
        return Ok(());
    }
    if small.used() >= MERGE_BELOW || page.count() < 2 {
        return Ok(());
    }
    let left_at = i.saturating_sub(1);
    let (left_id, right_id) = (page.child(left_at), page.child(left_at + 1));
    let (left, right) = (ws.page(left_id)?, ws.page(right_id)?);
    let kind = if small.is(Kind::Leaf) { Kind::Leaf } else { Kind::Branch };
    left.expect(kind, left_id)?;
    right.expect(kind, right_id)?;
    if left_id == right_id || left.layout() != right.layout() {
        return Err(Error::Corrupt(format!("page {left_id} has two owners")));
    }

    // The first key of a branch is not used as a limit, so take the real limit from the parent.
    let limit = page.key(left_at + 1);
    let first = right
        .is(Kind::Branch)
        .then(|| branch_cell(right.layout(), limit, right.child(0), right.sum_of(0)));
    let grown = first.as_ref().map_or(0, |c| c.len().saturating_sub(right.cell(0).len()));
    if left.used() + right.used() + grown > left.capacity() {
        return Ok(());
    }
    let left_id = ws.cow(left_id)?;
    let merged = ws.page_mut(left_id)?;
    for n in 0..right.count() {
        let cell = first.as_deref().filter(|_| n == 0).unwrap_or_else(|| right.cell(n));
        let at = merged.count();
        assert!(merged.insert_cell(at, cell), "the size of the merged page was checked");
    }
    ws.release(right_id);
    let parent = branch_mut(ws, parent, left_at + 1)?;
    let sum = parent.sum_of(left_at) + parent.sum_of(left_at + 1);
    parent.set_child(left_at, left_id, sum);
    parent.remove_cell(left_at + 1);
    Ok(())
}

/// The number of keys before `key`, from one path. It is `None` in a tree without counts.
///
/// Each page on the path must have the counts that its parent says. A complete check of the file
/// compares all pages.
pub(crate) fn rank(source: &dyn PageSource, root: PageId, key: &[u8]) -> Result<Option<u64>> {
    let (mut id, mut before, mut expected) = (root, Sum::default(), None);
    for _ in 0..if root == 0 { 0 } else { MAX_DEPTH } {
        let page = source.page(id)?;
        page.expect_node(id)?;
        if page.layout() == Layout::Plain {
            return Ok(None);
        }
        let is_leaf = page.is(Kind::Leaf);
        let i =
            if is_leaf { page.search(key).unwrap_or_else(|i| i) } else { page.child_index(key) };
        let (left, all) = page.split_sum(i);
        if expected.is_some_and(|sum| sum != all) {
            return Err(wrong_count(id));
        }
        before += left;
        if is_leaf {
            let after = match (page.layout(), i.checked_sub(1)) {
                (Layout::Compact, Some(last)) => Block::new(page, last)?.keys_after(key),
                (Layout::Compact, None) => {
                    floor(source, root, key)?.map_or(0, |block| block.keys_after(key))
                }
                _ => 0,
            };
            let keys = u64::try_from(before.keys - after as i64);
            return keys.map(Some).map_err(|_| wrong_count(id));
        }
        expected = Some(page.sum_of(i));
        id = child(&page, i, id)?;
    }
    if root == 0 { Ok(Some(0)) } else { Err(too_deep()) }
}

/// Whether there is a key with `start <= key < end`, when the leaf of `start` is enough to know it.
pub(crate) fn has_key_in(
    source: &dyn PageSource,
    root: PageId,
    start: &[u8],
    end: Option<&[u8]>,
) -> Result<Option<bool>> {
    if root == 0 {
        return Ok(Some(false));
    }
    let leaf = find_leaf(source, root, start)?;
    let found = leaf.search(start);
    let (Ok(i) | Err(i)) = found;
    if i == leaf.count() {
        return Ok(None);
    }
    if leaf.layout() == Layout::Compact {
        let key = leaf.key(i);
        // The block before can have ids after `start`. And when `end` is inside the block, only its
        // ids give the answer.
        let before = match (found, i.checked_sub(1)) {
            (Ok(_), _) => false,
            (Err(_), None) => true,
            (Err(_), Some(last)) => start.starts_with(Block::new(Arc::clone(&leaf), last)?.value()),
        };
        if before || end.is_some_and(|end| end.starts_with(key)) {
            return Ok(None);
        }
    }
    Ok(Some(end.is_none_or(|end| leaf.key(i) < end)))
}

/// The cell with key number `n`, which starts at 0, and the number of keys before it in the cell. The
/// tree must have counts.
pub(crate) fn select(
    source: &dyn PageSource,
    root: PageId,
    n: u64,
) -> Result<(Arc<Page>, usize, usize)> {
    let (mut id, mut rest) = (root, n as i64);
    for _ in 0..MAX_DEPTH {
        let page = source.page(id)?;
        page.expect_node(id)?;
        let mut i = 0;
        while i < page.count() && rest >= page.sum_of(i).keys {
            rest -= page.sum_of(i).keys;
            i += 1;
        }
        if i == page.count() {
            return Err(wrong_count(id));
        }
        if page.is(Kind::Leaf) {
            return Ok((page, i, rest as usize));
        }
        id = child(&page, i, id)?;
    }
    Err(too_deep())
}
