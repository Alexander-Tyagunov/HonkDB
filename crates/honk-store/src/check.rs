//! A full integrity check.

use std::collections::HashSet;
use std::sync::Arc;

use crate::btree::{MAX_DEPTH, wrong_count};
use crate::compact::Block;
use crate::freelist::Freelist;
use crate::layout::Layout;
use crate::meta::FIRST_DATA_PAGE;
use crate::page::{Kind, LeafValue, PageId};
use crate::pages::{PageSource, read_overflow, walk_overflow};
use crate::store::Store;
use crate::txn::TreeState;
use crate::{Error, Result};

/// The page counts that [`Store::check`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CheckReport {
    /// Pages of trees and large values.
    pub live: u64,
    /// Pages of the freelist, and pages that wait for reuse.
    pub free: u64,
}

impl Store {
    /// Reads all pages of the last commit from the disk, and checks that each page has exactly one
    /// owner. It waits for the current writer. Later writers can work while the check runs.
    pub fn check(&self) -> Result<CheckReport> {
        // The writer publishes a commit before it unlocks, so both are the same commit. The
        // snapshot keeps the pages of the commit, and also those of its freelist.
        let (meta, _snapshot) = {
            let state = self.lock_writer();
            (state.meta, self.read()?)
        };
        // Damage on the disk must not hide behind a good page in the cache.
        let file = &self.disk().file;
        let page_count = meta.page_count;
        let mut checker =
            Checker { source: file, page_count, seen: HashSet::new(), last: None, last_id: None };

        let mut trees = Vec::new();
        checker.tree(meta.root, &mut |value, _| {
            trees.push(TreeState::decode(value)?);
            Ok(())
        })?;
        for tree in trees {
            let mut len = 0;
            checker.tree(tree.root, &mut |_, keys| {
                len += keys;
                Ok(())
            })?;
            if len != tree.len {
                return Err(Error::Corrupt(format!("a tree has {len} keys, not {}", tree.len)));
            }
        }
        let live = checker.count();
        let free = Freelist::load(file, &meta)?;
        let pending = free.pending.iter().flat_map(|batch| &batch.pages);
        for &id in free.reusable.iter().chain(&free.chain).chain(pending) {
            checker.mark(id)?;
        }
        let total = checker.count();
        let expected = page_count - FIRST_DATA_PAGE;
        if total != expected {
            return Err(Error::Corrupt(format!("{} pages have no owner", expected - total)));
        }
        Ok(CheckReport { live, free: total - live })
    }
}

struct Checker<'s> {
    source: &'s dyn PageSource,
    page_count: u64,
    /// The pages with an owner. A sparse file can claim many more pages than it has, so the
    /// memory must depend on the pages that exist.
    seen: HashSet<PageId>,
    /// The last key of the current tree.
    last: Option<Vec<u8>>,
    /// The value and the last id of the last block, in a compact tree.
    last_id: Option<(Vec<u8>, u64)>,
}

type Visit<'v> = dyn FnMut(&[u8], u64) -> Result<()> + 'v;

impl Checker<'_> {
    fn mark(&mut self, id: PageId) -> Result<()> {
        if (FIRST_DATA_PAGE..self.page_count).contains(&id) && self.seen.insert(id) {
            return Ok(());
        }
        Err(Error::Corrupt(format!("page {id} has two owners or is out of range")))
    }

    fn count(&self) -> u64 {
        self.seen.len() as u64
    }

    fn after_last(&self, key: &[u8], id: PageId) -> Result<()> {
        if self.last.as_deref().is_some_and(|last| last >= key) {
            return Err(wrong_order(id));
        }
        Ok(())
    }

    /// Checks a block of ids against the one before it.
    fn block(&mut self, block: &Block, id: PageId) -> Result<()> {
        let ids = block.ids();
        let value = block.value();
        let continues = match (&self.last_id, block.is_first()) {
            (None, first) => first,
            (Some((last, _)), true) => !value.starts_with(last),
            (Some((last, last_id)), false) => value == last && block.limit() > *last_id,
        };
        if !continues {
            return Err(Error::Corrupt(format!("page {id} has a list of ids in the wrong place")));
        }
        self.last_id = ids.last().map(|last| (value.to_vec(), *last));
        Ok(())
    }

    fn tree(&mut self, root: PageId, visit: &mut Visit<'_>) -> Result<()> {
        self.last = None;
        self.last_id = None;
        if root == 0 { Ok(()) } else { self.node(root, 0, &[], visit) }
    }

    /// Checks a page and all pages below it. A search goes here only for keys from `low`, so a
    /// lower key would be in a scan and not in a search.
    fn node(&mut self, id: PageId, depth: usize, low: &[u8], visit: &mut Visit<'_>) -> Result<()> {
        self.mark(id)?;
        let page = self.source.page(id)?;
        if page.is(Kind::Branch) && depth < MAX_DEPTH {
            for i in 0..page.count() {
                let mut low = low;
                if i > 0 {
                    let key = page.key(i);
                    self.after_last(key, id)?;
                    // A search does not use the first key of a branch, so it can have any value.
                    if key < low || (i > 1 && key <= page.key(i - 1)) {
                        return Err(wrong_order(id));
                    }
                    low = key;
                }
                self.node(page.child(i), depth + 1, low, visit)?;
                let child = self.source.page(page.child(i))?;
                if child.sum() != page.sum_of(i) || child.layout() != page.layout() {
                    return Err(wrong_count(id));
                }
            }
            return Ok(());
        }
        page.expect(Kind::Leaf, id)?;
        for i in 0..page.count() {
            let key = page.key(i);
            self.after_last(key, id)?;
            if key < low {
                return Err(wrong_order(id));
            }
            self.last = Some(key.to_vec());
            match page.value(i) {
                LeafValue::Inline(_) if page.layout() == Layout::Compact => {
                    let block = Block::new(Arc::clone(&page), i)?;
                    self.block(&block, id)?;
                    visit(&[], page.sum_of(i).keys as u64)?;
                }
                LeafValue::Inline(value) => visit(value, 1)?,
                LeafValue::Overflow { head, len } => {
                    let mut chain = Vec::new();
                    walk_overflow(self.source, head, len, |id, _| chain.push(id))?;
                    chain.into_iter().try_for_each(|id| self.mark(id))?;
                    visit(&read_overflow(self.source, head, len)?, 1)?;
                }
            }
        }
        Ok(())
    }
}

fn wrong_order(id: PageId) -> Error {
    Error::Corrupt(format!("page {id} has keys in the wrong order"))
}
