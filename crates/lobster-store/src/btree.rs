//! Copy-on-write B+tree operations. A root of 0 is an empty tree.

use std::sync::Arc;

use crate::page::{
    CAPACITY, Kind, Layout, LeafValue, MAX_CELL, Page, PageId, branch_cell, leaf_cell,
    needs_overflow,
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

fn too_deep() -> Error {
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

/// Stores a value. Returns the new root, and `true` when the key was new.
pub(crate) fn put(
    ws: &mut Workspace<'_>,
    root: PageId,
    key: &[u8],
    value: &[u8],
) -> Result<(PageId, bool)> {
    let overflow = needs_overflow(key, value).then(|| ws.write_overflow(value)).transpose()?;
    let cell = leaf_cell(key, value, overflow);
    let root = if root == 0 { ws.add(Page::node(Kind::Leaf, ws.layout()))? } else { root };
    let (left, split, added) = put_at(ws, root, key, &cell, 0)?;
    let root = match split {
        None => left,
        Some(split) => {
            let (left_page, right_page) = (ws.page(left)?, ws.page(split.right)?);
            let layout = left_page.layout();
            let mut page = Page::node(Kind::Branch, layout);
            page.insert_cell(0, &branch_cell(layout, &[], left, left_page.keys()));
            page.insert_cell(1, &branch_cell(layout, &split.key, split.right, right_page.keys()));
            ws.add(page)?
        }
    };
    Ok((root, added))
}

fn put_at(
    ws: &mut Workspace<'_>,
    id: PageId,
    key: &[u8],
    cell: &[u8],
    depth: usize,
) -> Result<(PageId, Option<Split>, bool)> {
    if depth == MAX_DEPTH {
        return Err(too_deep());
    }
    // Release the page before the change. A second owner would force a copy.
    let page = ws.page(id)?;
    if page.is(Kind::Leaf) {
        let found = page.search(key);
        drop(page);
        let id = ws.cow(id)?;
        if let Ok(i) = found {
            remove_leaf_cell(ws, id, i)?;
        }
        let (Ok(i) | Err(i)) = found;
        return Ok((id, insert_or_split(ws, id, i, cell)?, found.is_err()));
    }
    page.expect(Kind::Branch, id)?;
    let i = page.child_index(key);
    let old_child = child(&page, i, id)?;
    drop(page);
    let id = ws.cow(id)?;
    let (new_child, split, added) = put_at(ws, old_child, key, cell, depth + 1)?;
    let right_keys = split.as_ref().map_or(Ok(0), |s| Ok::<_, Error>(ws.page(s.right)?.keys()))?;
    let page = branch_mut(ws, id, i)?;
    let layout = page.layout();
    let keys = match layout {
        Layout::Plain => 0,
        Layout::Counted => (page.keys_in(i) + u64::from(added))
            .checked_sub(right_keys)
            .ok_or_else(|| wrong_count(id))?,
    };
    page.set_child(i, new_child, keys);
    let split = match split {
        Some(s) => {
            insert_or_split(ws, id, i + 1, &branch_cell(layout, &s.key, s.right, right_keys))?
        }
        None => None,
    };
    Ok((id, split, added))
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
    let (left, right) =
        (fill(kind, layout, &cells[..middle]), fill(kind, layout, &cells[middle..]));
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

fn fill(kind: Kind, layout: Layout, cells: &[&[u8]]) -> Page {
    let mut page = Page::node(kind, layout);
    for (i, cell) in cells.iter().enumerate() {
        debug_assert!(cell.len() + 2 <= MAX_CELL);
        assert!(page.insert_cell(i, cell), "each half of a split fits in a page");
    }
    page
}

/// Removes a key. Returns the new root, or `None` when the key does not exist.
pub(crate) fn delete(ws: &mut Workspace<'_>, root: PageId, key: &[u8]) -> Result<Option<PageId>> {
    if root == 0 || find_leaf(ws, root, key)?.search(key).is_err() {
        return Ok(None);
    }
    let mut root = delete_at(ws, root, key, 0)?;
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

fn delete_at(ws: &mut Workspace<'_>, id: PageId, key: &[u8], depth: usize) -> Result<PageId> {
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
    let new_child = delete_at(ws, child(&page, i, id)?, key, depth + 1)?;
    let page = branch_mut(ws, id, i)?;
    let keys = match page.layout() {
        Layout::Plain => 0,
        Layout::Counted => page.keys_in(i).checked_sub(1).ok_or_else(|| wrong_count(id))?,
    };
    page.set_child(i, new_child, keys);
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
        .then(|| branch_cell(right.layout(), limit, right.child(0), right.keys_in(0)));
    let grown = first.as_ref().map_or(0, |c| c.len().saturating_sub(right.cell(0).len()));
    if left.used() + right.used() + grown > CAPACITY {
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
    let keys = parent.keys_in(left_at) + parent.keys_in(left_at + 1);
    parent.set_child(left_at, left_id, keys);
    parent.remove_cell(left_at + 1);
    Ok(())
}

/// The number of keys before `key`, from one path. It is `None` in a tree without counts.
///
/// Each page on the path must have the number of keys that its parent says. A complete check of the
/// file compares all pages.
pub(crate) fn rank(source: &dyn PageSource, root: PageId, key: &[u8]) -> Result<Option<u64>> {
    let (mut id, mut before, mut expected) = (root, 0, None);
    for _ in 0..if root == 0 { 0 } else { MAX_DEPTH } {
        let page = source.page(id)?;
        if page.layout() == Layout::Plain {
            return Ok(None);
        }
        if expected.is_some_and(|keys| keys != page.keys()) {
            return Err(wrong_count(id));
        }
        if page.is(Kind::Leaf) {
            return Ok(Some(before + page.search(key).unwrap_or_else(|i| i) as u64));
        }
        page.expect(Kind::Branch, id)?;
        let i = page.child_index(key);
        before += page.keys_before(i);
        expected = Some(page.keys_in(i));
        id = child(&page, i, id)?;
    }
    if root == 0 { Ok(Some(0)) } else { Err(too_deep()) }
}

/// The key with `n` keys before it. The tree must have counts and more than `n` keys.
pub(crate) fn select(source: &dyn PageSource, root: PageId, mut n: u64) -> Result<Vec<u8>> {
    let mut id = root;
    for _ in 0..MAX_DEPTH {
        let page = source.page(id)?;
        let i = (0..page.count()).find(|i| match n.checked_sub(page.keys_in(*i)) {
            Some(rest) => {
                n = rest;
                false
            }
            None => true,
        });
        let i = i.ok_or_else(|| wrong_count(id))?;
        if page.is(Kind::Leaf) {
            return Ok(page.key(i).to_vec());
        }
        page.expect(Kind::Branch, id)?;
        id = child(&page, i, id)?;
    }
    Err(too_deep())
}
