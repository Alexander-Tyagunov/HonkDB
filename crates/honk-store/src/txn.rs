//! Read and write transactions over named trees.
//!
//! The catalog is a tree that maps each tree name to its root page and length.

use std::collections::BTreeMap;
use std::sync::{Arc, MutexGuard};

use crate::block::{self, ID};
use crate::compact::{self, Block};
use crate::feature::Features;
use crate::layout::Layout;
use crate::meta::{Meta, OLD_VERSION};
use crate::page::{MAX_KEY_LEN, PageId, read_u64};
use crate::pages::{Bytes, PageSource, Workspace};
use crate::range::{Cells, Direction, Range};
use crate::snapshot::Lease;
use crate::store::{Shared, WriterState};
use crate::{Error, Feature, Result, btree, estimate};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct TreeState {
    pub(crate) root: PageId,
    pub(crate) len: u64,
}

impl TreeState {
    pub(crate) fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() != 16 {
            return Err(Error::Corrupt("a catalog entry has a wrong size".into()));
        }
        Ok(Self { root: read_u64(bytes, 0), len: read_u64(bytes, 8) })
    }

    fn encode(self) -> [u8; 16] {
        let mut out = [0; 16];
        out[..8].copy_from_slice(&self.root.to_le_bytes());
        out[8..].copy_from_slice(&self.len.to_le_bytes());
        out
    }

    fn load(source: &dyn PageSource, catalog: PageId, name: &str) -> Result<Self> {
        let entry = btree::get(source, catalog, name.as_bytes())?;
        entry.map_or(Ok(Self::default()), |bytes| Self::decode(&bytes))
    }
}

/// Only [`WriteTxn::change_ids`] changes such a tree. In a prepared file, a tree with values can have
/// the layout too.
fn compact_tree() -> Error {
    Error::Corrupt("a tree with values has the layout of an index".into())
}

fn wrong_len() -> Error {
    Error::Corrupt("a tree has a wrong number of keys".into())
}

/// A consistent view of one commit. It keeps its pages from reuse until it is dropped.
pub struct ReadTxn {
    shared: Arc<Shared>,
    lease: Lease,
}

impl ReadTxn {
    pub(crate) fn start(shared: Arc<Shared>) -> Result<Self> {
        let lease = shared.snapshots.acquire()?;
        Ok(Self { shared, lease })
    }

    /// The number of the commit that this transaction sees.
    pub fn txid(&self) -> u64 {
        self.lease.txid
    }

    /// Opens a named tree. A name that does not exist gives an empty tree.
    pub fn tree(&self, name: &str) -> Result<Tree<'_>> {
        let state = TreeState::load(&self.shared.disk, self.lease.root, name)?;
        Ok(Tree { source: &self.shared.disk, state })
    }

    /// The names of all trees.
    pub(crate) fn names(&self) -> Result<Vec<String>> {
        // The number of trees is not in the file, and a scan does not need it.
        let catalog = TreeState { root: self.lease.root, len: 0 };
        let mut range = Tree { source: &self.shared.disk, state: catalog }.range(
            &[],
            None,
            Direction::Forward,
        )?;
        let mut names = Vec::new();
        while let Some(entry) = range.next_entry()? {
            let name = String::from_utf8(entry.key().to_vec());
            names.push(name.map_err(|_| Error::Corrupt("the name of a tree is not text".into()))?);
        }
        Ok(names)
    }
}

impl Drop for ReadTxn {
    fn drop(&mut self) {
        self.shared.snapshots.release(self.lease);
    }
}

/// A read view of one named tree.
#[derive(Clone, Copy)]
pub struct Tree<'t> {
    source: &'t dyn PageSource,
    state: TreeState,
}

impl<'t> Tree<'t> {
    /// Finds a value.
    pub fn get(&self, key: &[u8]) -> Result<Option<Bytes>> {
        if self.layout()? == Some(Layout::Compact) {
            let found = compact::contains(self.source, self.state.root, key)?;
            return Ok(found.then(Bytes::empty));
        }
        btree::get(self.source, self.state.root, key)
    }

    /// The length of a value. This does not read a large value, whose length in a damaged file can
    /// be anything.
    pub fn value_len(&self, key: &[u8]) -> Result<Option<usize>> {
        if self.layout()? == Some(Layout::Compact) {
            return Ok(self.get(key)?.map(|value| value.len()));
        }
        btree::length_of(self.source, self.state.root, key)
    }

    /// The number of keys. This does not read the tree.
    pub fn len(&self) -> u64 {
        self.state.len
    }

    /// Returns `true` when the tree has no keys.
    pub fn is_empty(&self) -> bool {
        self.state.len == 0
    }

    /// Scans `start <= key < end`. Without `end`, the scan goes to the last key.
    pub fn range(
        &self,
        start: &[u8],
        end: Option<&[u8]>,
        direction: Direction,
    ) -> Result<Range<'t>> {
        Range::new(self.source, self.state.root, start, end, direction)
    }

    /// Whether [`Tree::count`] and [`Tree::key_at`] are fast. A tree of format 1 has no counts.
    pub fn has_counts(&self) -> Result<bool> {
        Ok(self.layout()? != Some(Layout::Plain))
    }

    pub(crate) fn is_compact(&self) -> Result<bool> {
        Ok(self.layout()? == Some(Layout::Compact))
    }

    /// The layout of the pages, or `None` for an empty tree.
    fn layout(&self) -> Result<Option<Layout>> {
        match self.state.root {
            0 => Ok(None),
            root => Ok(Some(self.source.page(root)?.layout())),
        }
    }

    /// The key that has `n` keys before it. It is `None` after the last key.
    pub fn key_at(&self, n: u64) -> Result<Option<Vec<u8>>> {
        if n >= self.state.len {
            return Ok(None);
        }
        if self.has_counts()? {
            let (page, at, id) = btree::select(self.source, self.state.root, n)?;
            if page.layout() != Layout::Compact {
                return Ok(Some(page.key(at).to_vec()));
            }
            let block = Block::new(page, at)?;
            let mut ids = Vec::new();
            block.decode(&mut ids);
            return Ok(ids.get(id).map(|id| block::join(block.value(), *id)));
        }
        let mut range = self.range(&[], None, Direction::Forward)?;
        for _ in 0..n {
            range.next_entry()?;
        }
        Ok(range.next_entry()?.map(|entry| entry.key().to_vec()))
    }

    /// The number of keys with `start <= key < end`. It reads the paths to the two limits.
    ///
    /// A tree of format 1 has no counts, so there it reads all pages of the range.
    pub fn count(&self, start: &[u8], end: Option<&[u8]>) -> Result<u64> {
        if let Some(keys) = self.counted(start, end)? {
            return Ok(keys);
        }
        let mut cells =
            Cells::new(self.source, self.state.root, Some(start), end, Direction::Forward)?;
        let mut keys = 0;
        while cells.next_cell()?.is_some() {
            keys += 1 + cells.skip_page();
        }
        Ok(keys)
    }

    fn counted(&self, start: &[u8], end: Option<&[u8]>) -> Result<Option<u64>> {
        let low = if start.is_empty() { Some(0) } else { self.rank(start)? };
        let Some(low) = low.filter(|_| !matches!(self.layout(), Ok(Some(Layout::Plain)))) else {
            return Ok(None);
        };
        let high = match end {
            Some(end) => self.rank(end)?,
            None => Some(self.state.len),
        };
        Ok(high.map(|high| high.saturating_sub(low)))
    }

    /// The number of keys before `key`, or `None` in a tree without counts.
    fn rank(&self, key: &[u8]) -> Result<Option<u64>> {
        btree::rank(self.source, self.state.root, key)
    }

    /// Whether there is a key with `start <= key < end`.
    pub fn has_key_in(&self, start: &[u8], end: Option<&[u8]>) -> Result<bool> {
        if let Some(found) = btree::has_key_in(self.source, self.state.root, start, end)? {
            return Ok(found);
        }
        Ok(self.range(start, end, Direction::Forward)?.next_entry()?.is_some())
    }

    /// Estimates the number of keys in a range. The number is exact, except in a tree of format 1.
    pub fn estimate(&self, start: &[u8], end: Option<&[u8]>) -> Result<u64> {
        if let Some(keys) = self.counted(start, end)? {
            return Ok(keys);
        }
        let keys = estimate::keys(self.source, self.state.root, start, end)?;
        // The number of keys in the tree is a limit, also when the sample is not typical.
        Ok((keys.round() as u64).min(self.state.len))
    }
}

/// The write transaction. Drop it without [`WriteTxn::commit`] to discard all changes.
pub struct WriteTxn<'s> {
    shared: &'s Shared,
    pages: Workspace<'s>,
    /// The catalog root of the last commit.
    catalog: PageId,
    changed: BTreeMap<String, TreeState>,
    features: Features,
    /// Set during each change. It stays set when the change stops halfway.
    broken: bool,
}

impl<'s> WriteTxn<'s> {
    pub(crate) fn start(shared: &'s Shared, state: MutexGuard<'s, WriterState>) -> Self {
        let catalog = state.meta.root;
        let features = state.meta.features;
        let pages = Workspace::new(&shared.disk, state);
        Self { shared, pages, catalog, changed: BTreeMap::new(), features, broken: false }
    }

    /// Opens a named tree for reading. It includes the changes of this transaction.
    pub fn tree(&self, name: &str) -> Result<Tree<'_>> {
        let state = match self.changed.get(name) {
            Some(state) => *state,
            None => TreeState::load(&self.pages, self.catalog, name)?,
        };
        Ok(Tree { source: &self.pages, state })
    }

    /// The number that the commit of this transaction gets.
    pub fn next_txid(&self) -> u64 {
        self.pages.state.meta.txid + 1
    }

    /// The bytes of the pages that this transaction changed until now. They stay in the memory until
    /// its end.
    pub fn memory(&self) -> usize {
        self.pages.memory()
    }

    /// Returns `true` when this transaction wrote to the tree.
    pub fn has_changed(&self, name: &str) -> bool {
        self.changed.contains_key(name)
    }

    /// Adds a feature to the list of the file. Call this before the first change that uses it.
    ///
    /// # Errors
    ///
    /// [`Error::OldFormat`] when the file has format 1. [`crate::Store::rebuild`] makes a new one.
    pub fn use_feature(&mut self, feature: Feature) -> Result<()> {
        if self.pages.state.meta.version == OLD_VERSION {
            return Err(Error::OldFormat(feature));
        }
        self.features.add(feature);
        Ok(())
    }

    /// Returns `true` when the file has this feature, or gets it with this transaction.
    pub fn has_feature(&self, feature: Feature) -> bool {
        self.features.has(feature)
    }

    /// Stores a value. Returns `true` when the key was new.
    pub fn put(&mut self, tree: &str, key: &[u8], value: &[u8]) -> Result<bool> {
        if key.len() > MAX_KEY_LEN {
            return Err(Error::KeyTooLong(key.len()));
        }
        if value.len() >= 1 << 31 {
            return Err(Error::ValueTooLong(value.len()));
        }
        let mut state = self.tree(tree)?.state;
        let layout = self.layout_of(state.root, self.pages.layout())?;
        if layout == Layout::Compact {
            return Err(compact_tree());
        }
        self.begin_change()?;
        let (root, change) = btree::put(&mut self.pages, state.root, layout, key, value)?;
        self.broken = false;
        let added = change.keys > 0;
        state.root = root;
        state.len = state.len.checked_add(u64::from(added)).ok_or_else(wrong_len)?;
        self.remember(tree, state);
        Ok(added)
    }

    /// Removes a key. Returns `false` when it does not exist.
    pub fn delete(&mut self, tree: &str, key: &[u8]) -> Result<bool> {
        let mut state = self.tree(tree)?.state;
        if self.layout_of(state.root, Layout::Counted)? == Layout::Compact {
            return Err(compact_tree());
        }
        self.begin_change()?;
        let root = btree::delete(&mut self.pages, state.root, key)?;
        self.broken = false;
        let Some(root) = root else {
            return Ok(false);
        };
        state.root = root;
        state.len = state.len.checked_sub(1).ok_or_else(wrong_len)?;
        self.remember(tree, state);
        Ok(true)
    }

    /// Adds and removes many keys without a value. Each key ends with an id of 8 bytes, and what is
    /// before the id must never be the start of another such value. `true` adds the key. When a key is
    /// there more than one time, its last change counts. The function sorts `changes`.
    ///
    /// A new tree gets the compact layout when the file has [`Feature::CompactIndexes`].
    pub fn change_ids(&mut self, tree: &str, changes: &mut [(Vec<u8>, bool)]) -> Result<()> {
        let wrong = changes.iter().find(|(key, _)| !(ID..=MAX_KEY_LEN).contains(&key.len()));
        if let Some((key, _)) = wrong {
            return Err(Error::KeyTooLong(key.len()));
        }
        // The sort keeps the order of equal keys.
        changes.sort_by(|a, b| a.0.cmp(&b.0));
        let mut state = self.tree(tree)?.state;
        let new = match self.pages.layout() {
            Layout::Counted if self.features.has(Feature::CompactIndexes) => Layout::Compact,
            other => other,
        };
        let same_key = changes.chunk_by(|a, b| a.0 == b.0).filter_map(<[_]>::last);
        if self.layout_of(state.root, new)? != Layout::Compact {
            for (key, add) in same_key {
                if *add {
                    self.put(tree, key, &[])?;
                } else {
                    self.delete(tree, key)?;
                }
            }
            return Ok(());
        }

        self.begin_change()?;
        let mut same_key = same_key.filter_map(|(key, add)| Some((block::split(key)?, *add)));
        let mut next = same_key.next();
        let mut ids = Vec::new();
        while let Some(((value, id), add)) = next {
            ids.clear();
            ids.push((id, add));
            loop {
                next = same_key.next();
                match next {
                    Some(((other, id), add)) if other == value => ids.push((id, add)),
                    _ => break,
                }
            }
            let (root, added) = compact::change(&mut self.pages, state.root, value, &ids)?;
            state.root = root;
            state.len = state.len.checked_add_signed(added).ok_or_else(wrong_len)?;
        }
        self.broken = false;
        self.remember(tree, state);
        Ok(())
    }

    /// The layout of a tree, or `new` when it is empty.
    fn layout_of(&self, root: PageId, new: Layout) -> Result<Layout> {
        if root == 0 { Ok(new) } else { Ok(self.pages.page(root)?.layout()) }
    }

    fn begin_change(&mut self) -> Result<()> {
        if std::mem::replace(&mut self.broken, true) {
            return Err(Error::TransactionFailed);
        }
        Ok(())
    }

    fn remember(&mut self, tree: &str, state: TreeState) {
        match self.changed.get_mut(tree) {
            Some(slot) => *slot = state,
            None => {
                self.changed.insert(tree.to_owned(), state);
            }
        }
    }

    /// Makes all changes durable and then visible to new readers.
    ///
    /// The order is: data pages, sync, meta page, sync, publish. A crash before
    /// the meta page is complete leaves the previous commit as the last one.
    ///
    /// # Errors
    ///
    /// A failed write of a data page discards the transaction, and the next one can succeed.
    /// After a failed sync or meta write, each later write returns [`Error::CommitUnknown`].
    pub fn commit(mut self) -> Result<()> {
        if self.broken {
            return Err(Error::TransactionFailed);
        }
        if self.pages.is_clean() {
            return Ok(());
        }
        let mut root = self.catalog;
        for (name, state) in std::mem::take(&mut self.changed) {
            let layout = self.layout_of(root, self.pages.layout())?;
            (root, _) =
                btree::put(&mut self.pages, root, layout, name.as_bytes(), &state.encode())?;
        }
        let txid = self.pages.state.meta.txid + 1;
        let free = self.pages.add_freelist(txid);
        let freelist = free.chain.first().copied().unwrap_or(0);
        let meta = Meta {
            txid,
            root,
            freelist,
            page_count: self.pages.page_count,
            features: self.features,
            ..self.pages.state.meta
        };

        let file = &self.shared.disk.file;
        self.pages.flush(txid)?;
        // After a failed sync, the system can forget which pages are not on the disk. A second
        // sync can then succeed without them, so this store must not write again.
        self.pages.state.commit_unknown = true;
        self.pages.sync(meta.page_count)?;
        file.write(meta.slot(), meta.encode().bytes())?;
        // The meta pages are there since the file was new.
        file.sync_data()?;
        self.pages.state.commit_unknown = false;

        // The cache must have the new pages before a reader can find them.
        self.pages.share();
        self.pages.state.free = free;
        self.pages.state.meta = meta;
        self.shared.snapshots.publish(txid, root);
        Ok(())
    }
}
