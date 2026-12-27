//! Page access for transactions: shared reads and the private pages of the writer.

use std::ops::Deref;
use std::sync::{Arc, MutexGuard};

use crate::cache::{Cache, IdMap};
use crate::file::PageFile;
use crate::freelist::{Batch, Freelist};
use crate::layout::Layout;
use crate::meta::OLD_VERSION;
use crate::page::{CAPACITY, Kind, LeafValue, PAGE_SIZE, Page, PageId};
use crate::store::WriterState;
use crate::{Error, Result};

/// The largest single write, in pages.
const WRITE_RUN: usize = 256;
/// The most memory to reserve for a value before its pages are read.
const MAX_RESERVE: usize = 1 << 20;
/// The bytes that a private page needs in the memory, more than its own: its counter and its place in
/// the map, which has free places too.
const PAGE_COST: usize = 64;

pub(crate) struct Disk {
    pub(crate) file: PageFile,
    pub(crate) cache: Cache,
}

/// A source of pages: committed pages for a reader, or committed plus private pages for the writer.
pub(crate) trait PageSource {
    fn page(&self, id: PageId) -> Result<Arc<Page>>;

    /// No chain of pages can be longer than this.
    fn page_limit(&self) -> Result<u64>;

    /// The bytes at the end of each page that the storage needs.
    fn reserved(&self) -> usize;
}

/// Reads each page from the disk again.
impl PageSource for PageFile {
    fn page(&self, id: PageId) -> Result<Arc<Page>> {
        self.read(id).map(Arc::new)
    }

    fn page_limit(&self) -> Result<u64> {
        self.page_count()
    }

    fn reserved(&self) -> usize {
        self.0.reserved()
    }
}

impl PageSource for Disk {
    fn page(&self, id: PageId) -> Result<Arc<Page>> {
        if let Some(page) = self.cache.get(id) {
            return Ok(page);
        }
        let page = Arc::new(self.file.read(id)?);
        self.cache.insert(id, Arc::clone(&page));
        Ok(page)
    }

    fn page_limit(&self) -> Result<u64> {
        self.file.page_count()
    }

    fn reserved(&self) -> usize {
        self.file.reserved()
    }
}

/// The bytes of a stored value. A short value borrows the cached page and is not copied.
pub struct Bytes(Repr);

enum Repr {
    Shared { page: Arc<Page>, start: usize, len: usize },
    Owned(Vec<u8>),
}

impl Bytes {
    pub(crate) fn empty() -> Self {
        Self(Repr::Owned(Vec::new()))
    }
}

impl From<Vec<u8>> for Bytes {
    fn from(bytes: Vec<u8>) -> Self {
        Self(Repr::Owned(bytes))
    }
}

impl Deref for Bytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match &self.0 {
            Repr::Shared { page, start, len } => &page.bytes()[*start..*start + *len],
            Repr::Owned(v) => v,
        }
    }
}

impl std::fmt::Debug for Bytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (**self).fmt(f)
    }
}

pub(crate) fn read_value(source: &dyn PageSource, page: Arc<Page>, i: usize) -> Result<Bytes> {
    let (start, len, overflow) = page.value_span(i);
    if overflow && let LeafValue::Overflow { head, len } = page.value(i) {
        return Ok(Bytes(Repr::Owned(read_overflow(source, head, len)?)));
    }
    Ok(Bytes(Repr::Shared { page, start, len }))
}

pub(crate) fn read_overflow(source: &dyn PageSource, head: PageId, len: usize) -> Result<Vec<u8>> {
    // The length comes from the file, so do not reserve memory for it before the pages exist.
    let mut out = Vec::with_capacity(len.min(MAX_RESERVE));
    walk_overflow(source, head, len, |_, page| out.extend_from_slice(page.payload()))?;
    Ok(out)
}

/// Visits each page of an overflow chain and checks its total length.
pub(crate) fn walk_overflow(
    source: &dyn PageSource,
    head: PageId,
    len: usize,
    mut visit: impl FnMut(PageId, &Page),
) -> Result<()> {
    // A loop would repeat the same pages until the length, which can be 2 GiB.
    let limit = source.page_limit()?;
    let capacity = CAPACITY - source.reserved();
    let (mut next, mut seen, mut hops) = (head, 0, 0);
    while next != 0 && seen < len {
        let page = source.page(next)?;
        page.expect(Kind::Overflow, next)?;
        // Each page except the last one is full. This also stops a loop of empty pages.
        if page.count() != (len - seen).min(capacity) || hops == limit {
            break;
        }
        hops += 1;
        seen += page.count();
        visit(next, &page);
        next = page.next();
    }
    if next != 0 || seen != len {
        return Err(Error::Corrupt(format!("the value at page {head} has a wrong length")));
    }
    Ok(())
}

/// The private pages of the write transaction and its page allocation.
pub(crate) struct Workspace<'s> {
    disk: &'s Disk,
    dirty: IdMap<Arc<Page>>,
    /// The writer lock. The transaction holds it until it ends.
    pub(crate) state: MutexGuard<'s, WriterState>,
    pub(crate) page_count: u64,
    /// Pages from the reusable list. An abort gives them back.
    taken: Vec<PageId>,
    /// Committed pages that this transaction replaced.
    freed: Vec<PageId>,
    /// Private pages that this transaction dropped. They are available at once.
    recycled: Vec<PageId>,
}

impl PageSource for Workspace<'_> {
    fn page(&self, id: PageId) -> Result<Arc<Page>> {
        match self.dirty.get(&id) {
            Some(page) => Ok(Arc::clone(page)),
            None => self.disk.page(id),
        }
    }

    fn page_limit(&self) -> Result<u64> {
        Ok(self.page_count)
    }

    fn reserved(&self) -> usize {
        self.disk.file.reserved()
    }
}

impl<'s> Workspace<'s> {
    pub(crate) fn new(disk: &'s Disk, state: MutexGuard<'s, WriterState>) -> Self {
        let page_count = state.meta.page_count;
        Self {
            disk,
            dirty: IdMap::default(),
            state,
            page_count,
            taken: Vec::new(),
            freed: Vec::new(),
            recycled: Vec::new(),
        }
    }

    /// The layout for a new tree. A file of format 1 must stay readable for old programs.
    pub(crate) fn layout(&self) -> Layout {
        if self.state.meta.version == OLD_VERSION { Layout::Plain } else { Layout::Counted }
    }

    /// The bytes that this transaction holds in the memory. The page cache is not in the number.
    pub(crate) fn memory(&self) -> usize {
        let ids = self.taken.len() + self.freed.len() + self.recycled.len();
        self.dirty.len() * (PAGE_SIZE + PAGE_COST) + ids * size_of::<PageId>()
    }

    pub(crate) fn is_clean(&self) -> bool {
        self.dirty.is_empty() && self.freed.is_empty()
    }

    fn alloc_id(&mut self) -> PageId {
        if let Some(id) = self.recycled.pop() {
            return id;
        }
        if let Some(id) = self.state.free.reusable.pop() {
            self.taken.push(id);
            return id;
        }
        self.extend_file()
    }

    fn extend_file(&mut self) -> PageId {
        self.page_count += 1;
        self.page_count - 1
    }

    pub(crate) fn add(&mut self, page: Page) -> Result<PageId> {
        let id = self.alloc_id();
        self.insert_new(id, Arc::new(page))?;
        Ok(id)
    }

    fn insert_new(&mut self, id: PageId, page: Arc<Page>) -> Result<()> {
        match self.dirty.insert(id, page) {
            None => Ok(()),
            Some(_) => Err(Error::Corrupt(format!("page {id} is free and in use"))),
        }
    }

    pub(crate) fn release(&mut self, id: PageId) {
        if self.dirty.remove(&id).is_some() {
            self.recycled.push(id);
        } else {
            self.freed.push(id);
        }
    }

    /// Makes a private copy of a page, or returns `id` when it is private already.
    pub(crate) fn cow(&mut self, id: PageId) -> Result<PageId> {
        if self.dirty.contains_key(&id) {
            return Ok(id);
        }
        let page = self.disk.page(id)?;
        let new = self.alloc_id();
        self.insert_new(new, page)?;
        self.freed.push(id);
        Ok(new)
    }

    /// Gives access to a private page. The first change copies the shared content.
    pub(crate) fn page_mut(&mut self, id: PageId) -> Result<&mut Page> {
        // The callers make a page private first. In a damaged file, a page with two owners can
        // lose this state when one of the owners releases it.
        let missing = || Error::Corrupt(format!("page {id} has two owners"));
        self.dirty.get_mut(&id).map(Arc::make_mut).ok_or_else(missing)
    }

    pub(crate) fn write_overflow(&mut self, value: &[u8]) -> Result<PageId> {
        let mut chunks = value.chunks(CAPACITY - self.reserved()).rev();
        chunks.try_fold(0, |next, chunk| self.add(Page::chain(Kind::Overflow, chunk, next)))
    }

    pub(crate) fn release_overflow(&mut self, head: PageId, len: usize) -> Result<()> {
        let mut ids = Vec::new();
        walk_overflow(self, head, len, |id, _| ids.push(id))?;
        for id in ids {
            self.release(id);
        }
        Ok(())
    }

    /// Adds the freelist of commit `txid` to the private pages.
    pub(crate) fn add_freelist(&mut self, txid: u64) -> Freelist {
        let mut pending = self.state.free.pending.clone();
        let mut freed = std::mem::take(&mut self.freed);
        freed.extend_from_slice(&self.state.free.chain);
        if !freed.is_empty() {
            pending.push(Batch { txid, pages: freed });
        }
        self.shrink_file();
        let mut reusable = self.state.free.reusable.clone();
        reusable.append(&mut self.recycled);

        // The chain takes its own pages from the list. This can only make the encoding shorter.
        let capacity = CAPACITY - self.reserved();
        let pages = Freelist::encode(&reusable, &pending).len().div_ceil(capacity);
        let chain: Vec<PageId> =
            (0..pages).map(|_| reusable.pop().unwrap_or_else(|| self.extend_file())).collect();
        let bytes = Freelist::encode(&reusable, &pending);
        for (i, &id) in chain.iter().enumerate() {
            let start = (i * capacity).min(bytes.len());
            let end = (start + capacity).min(bytes.len());
            let next = chain.get(i + 1).copied().unwrap_or(0);
            let page = Page::chain(Kind::Freelist, &bytes[start..end], next);
            self.dirty.insert(id, Arc::new(page));
        }
        Freelist { reusable, pending, chain }
    }

    /// Takes back the new pages at the end of the file that this transaction dropped. No one writes
    /// them, so a file that counts them is too short, and the next open refuses the commit.
    fn shrink_file(&mut self) {
        self.recycled.sort_unstable();
        while self.page_count > self.state.meta.page_count
            && self.recycled.last() == Some(&(self.page_count - 1))
        {
            self.recycled.pop();
            self.page_count -= 1;
        }
    }

    /// Writes all private pages. Consecutive pages go to the disk in one write.
    pub(crate) fn flush(&mut self, txid: u64) -> Result<()> {
        let mut pages: Vec<_> = self.dirty.iter_mut().collect();
        pages.sort_unstable_by_key(|(id, _)| **id);
        let mut run = Vec::with_capacity(pages.len().min(WRITE_RUN) * PAGE_SIZE);
        let mut start = 0;
        for (&id, page) in pages {
            let next = start + (run.len() / PAGE_SIZE) as u64;
            if !run.is_empty() && (id != next || run.len() == WRITE_RUN * PAGE_SIZE) {
                self.disk.file.write(start, &run)?;
                run.clear();
            }
            if run.is_empty() {
                start = id;
            }
            let page = Arc::make_mut(page);
            page.clear_unused();
            page.seal(id, txid);
            run.extend_from_slice(page.bytes());
        }
        if !run.is_empty() {
            self.disk.file.write(start, &run)?;
        }
        Ok(())
    }

    /// Makes the pages of [`Self::flush`] durable.
    pub(crate) fn sync(&mut self, page_count: u64) -> Result<()> {
        if self.state.places.has_all(self.dirty.keys().copied()) {
            return self.disk.file.sync_data();
        }
        self.disk.file.sync()?;
        self.state.places.add(&self.dirty, page_count);
        Ok(())
    }

    /// Moves the private pages to the shared cache. Old content of reused ids is replaced.
    pub(crate) fn share(&mut self) {
        for (id, page) in self.dirty.drain() {
            self.disk.cache.insert(id, page);
        }
        self.taken.clear();
    }
}

impl Drop for Workspace<'_> {
    /// Gives reused pages back after an abort. After a commit, `taken` is empty.
    fn drop(&mut self) {
        self.state.free.reusable.append(&mut self.taken);
    }
}
