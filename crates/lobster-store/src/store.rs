//! Opening a database file and starting transactions.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::cache::{Cache, IdMap};
use crate::feature::Features;
use crate::file::{self, PageFile, Storage, sync_parent};
use crate::freelist::Freelist;
use crate::meta::{Meta, OLD_VERSION};
use crate::page::{MAX_RESERVED, PAGE_SIZE, PageId};
use crate::pages::Disk;
use crate::snapshot::Snapshots;
use crate::txn::{ReadTxn, WriteTxn};
use crate::{Error, Feature, Result};

/// 64 MiB of pages.
const DEFAULT_CACHE_PAGES: usize = 16 * 1024;

/// What [`Store::usage`] tells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Usage {
    /// The size of the file that is in use.
    pub bytes: u64,
    /// The part that new data can use, now or when no snapshot needs it.
    pub free_bytes: u64,
    /// The number of the last commit.
    pub commits: u64,
    /// The commit of the oldest snapshot that a reader holds, or the last commit.
    pub oldest_snapshot: u64,
}

/// An open database file. A clone shares the same file, cache and writer.
#[derive(Clone)]
pub struct Store(Arc<Shared>);

pub(crate) struct Shared {
    pub(crate) disk: Disk,
    pub(crate) snapshots: Snapshots,
    writer: Mutex<WriterState>,
    /// `false` when one of the two meta pages was damaged.
    is_complete: bool,
    /// A commit keeps the format, so this needs no lock.
    is_old_format: bool,
    /// The features at the open. A file never loses one, so this needs no lock.
    first_features: Features,
}

pub(crate) struct WriterState {
    pub(crate) free: Freelist,
    pub(crate) meta: Meta,
    /// Set from the first sync to the end of a commit. It stays set when one of the steps fails.
    pub(crate) commit_unknown: bool,
    /// `false` until this store knows that the commit it opened survives a power cut.
    is_durable: bool,
    pub(crate) places: Places,
}

/// The places in the file that a complete sync made durable. A commit that writes to another place makes
/// the file longer, or fills a hole in it, and needs a complete sync.
///
/// A copy of the file that shares its blocks, such as a snapshot of the file system, gives a known page a
/// new place at its next write. This code cannot see that, so it relies on the system there: a data sync
/// must also keep what is needed to read the data.
#[derive(Default)]
pub(crate) struct Places {
    /// All known places are before this page.
    end: PageId,
    /// The pages before `end` that perhaps nobody wrote. A transaction can drop a new page before its
    /// commit, and the page is then free and has no place on the disk.
    unknown: Marks,
}

impl Places {
    /// For a file that was there. Each free page can be a hole.
    fn of_file(meta: &Meta, free: &Freelist) -> Self {
        let mut unknown = Marks::default();
        let pending = free.pending.iter().flat_map(|batch| &batch.pages);
        free.reusable.iter().chain(pending).for_each(|&id| unknown.set(id));
        Self { end: meta.page_count, unknown }
    }

    pub(crate) fn has_all(&self, mut pages: impl Iterator<Item = PageId>) -> bool {
        pages.all(|id| id < self.end && !self.unknown.has(id))
    }

    /// After a complete sync of a commit that wrote `pages`.
    pub(crate) fn add<T>(&mut self, pages: &IdMap<T>, page_count: u64) {
        pages.keys().for_each(|&id| self.unknown.clear(id));
        (self.end..page_count)
            .filter(|id| !pages.contains_key(id))
            .for_each(|id| self.unknown.set(id));
        self.end = self.end.max(page_count);
    }
}

/// A set of pages with one bit for each page of the file, because a file can have millions of free pages.
#[derive(Default)]
struct Marks(Vec<u64>);

impl Marks {
    fn set(&mut self, id: PageId) {
        let word = (id / 64) as usize;
        if word >= self.0.len() {
            self.0.resize(word + 1, 0);
        }
        self.0[word] |= 1 << (id % 64);
    }

    fn clear(&mut self, id: PageId) {
        if let Some(word) = self.0.get_mut((id / 64) as usize) {
            *word &= !(1 << (id % 64));
        }
    }

    fn has(&self, id: PageId) -> bool {
        self.0.get((id / 64) as usize).is_some_and(|word| word & (1 << (id % 64)) != 0)
    }
}

impl Store {
    /// Creates a new file. It is an error if the file exists.
    pub fn create(path: impl AsRef<Path>) -> Result<Self> {
        Self::create_with(path, Ok)
    }

    /// The same, but `wrap` can put another storage around the locked file, for example one that
    /// encrypts. When it fails, there is no file.
    pub fn create_with(
        path: impl AsRef<Path>,
        wrap: impl FnOnce(Box<dyn Storage>) -> Result<Box<dyn Storage>>,
    ) -> Result<Self> {
        let path = path.as_ref();
        let file = Box::new(file::open(path, true)?);
        let store = wrap(file)
            .and_then(|storage| Self::create_in(storage, DEFAULT_CACHE_PAGES))
            .and_then(|store| {
                sync_parent(path)?;
                Ok(store)
            });
        if store.is_err() {
            // This function made the file. The first error is the one to report.
            let _ = std::fs::remove_file(path);
        }
        store
    }

    /// Opens a file and takes an exclusive lock on it.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_with_cache(path, DEFAULT_CACHE_PAGES)
    }

    /// Opens a file with a page cache of `pages` pages of 4 KiB.
    pub fn open_with_cache(path: impl AsRef<Path>, pages: usize) -> Result<Self> {
        Self::open_with(path, pages, Ok)
    }

    /// The same, but `wrap` can put another storage around the locked file.
    pub fn open_with(
        path: impl AsRef<Path>,
        pages: usize,
        wrap: impl FnOnce(Box<dyn Storage>) -> Result<Box<dyn Storage>>,
    ) -> Result<Self> {
        Self::open_in(wrap(Box::new(file::open(path.as_ref(), false)?))?, pages)
    }

    /// Returns `true` when the storage encrypts the pages.
    pub fn is_encrypted(&self) -> bool {
        self.0.disk.file.0.reserved() > 0
    }

    /// Creates a database in empty storage. Only one [`Store`] can use it at a time.
    pub fn create_in(storage: Box<dyn Storage>, cache_pages: usize) -> Result<Self> {
        let file = PageFile(storage);
        let metas = [Meta::empty(0), Meta::empty(1)];
        file.write(0, &metas.map(|m| *m.encode().bytes()).concat())?;
        file.sync()?;
        Self::start(file, cache_pages, true)
    }

    /// Opens the database in some storage. Only one [`Store`] can use it at a time.
    pub fn open_in(storage: Box<dyn Storage>, cache_pages: usize) -> Result<Self> {
        Self::start(PageFile(storage), cache_pages, false)
    }

    fn start(file: PageFile, cache_pages: usize, is_durable: bool) -> Result<Self> {
        assert!(file.0.reserved() <= MAX_RESERVED, "the storage needs too much of each page");
        let (meta, is_complete) = Meta::load(&file)?;
        let free = Freelist::load(&file, &meta)?;
        Ok(Self(Arc::new(Shared {
            disk: Disk { file, cache: Cache::new(cache_pages) },
            snapshots: Snapshots::new(meta.txid, meta.root),
            is_complete,
            is_old_format: meta.version == OLD_VERSION,
            first_features: meta.features,
            writer: Mutex::new(WriterState {
                free,
                meta,
                commit_unknown: false,
                is_durable,
                places: Places::default(),
            }),
        })))
    }

    /// Starts a read transaction on the last commit. It never waits for the writer.
    pub fn read(&self) -> Result<ReadTxn> {
        ReadTxn::start(Arc::clone(&self.0))
    }

    /// Starts the write transaction. It waits for the previous writer to finish.
    pub fn write(&self) -> Result<WriteTxn<'_>> {
        let mut state = self.lock_writer();
        if state.commit_unknown {
            return Err(Error::CommitUnknown);
        }
        if !state.is_durable {
            self.keep_opened_commit(&mut state)?;
        }
        let current = state.meta.txid;
        state.free.reclaim(self.0.snapshots.oldest(), current);
        Ok(WriteTxn::start(&self.0, state))
    }

    /// Makes the commit that this store opened durable.
    ///
    /// The last process can stop between the write and the sync of the meta page. The system then
    /// shows a commit that is not on the disk. A sync is not sufficient, because after a failed
    /// sync the system can think that the page is on the disk. The same bytes go to the same
    /// place, so this cannot damage the page. They come from the file, because a newer program can
    /// put more into a meta page than this one knows.
    fn keep_opened_commit(&self, state: &mut WriterState) -> Result<()> {
        state.commit_unknown = true;
        self.0.disk.file.write_again(state.meta.slot())?;
        // A complete sync: nobody knows how the file came here. A copy can still be only in the memory.
        self.0.disk.file.sync()?;
        state.places = Places::of_file(&state.meta, &state.free);
        state.commit_unknown = false;
        state.is_durable = true;
        Ok(())
    }

    pub(crate) fn lock_writer(&self) -> MutexGuard<'_, WriterState> {
        self.0.writer.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Returns `true` when one of the two meta pages was damaged at the open.
    ///
    /// After a power cut during a commit this is normal: that commit did not return. In any other
    /// case the disk lost a page, and the last commit can be missing.
    pub fn is_recovered(&self) -> bool {
        !self.0.is_complete
    }

    /// Returns `true` when the file has format 1, which cannot have any [`Feature`]. It never waits
    /// for the writer.
    pub fn is_old_format(&self) -> bool {
        self.0.is_old_format
    }

    /// Returns `true` when the file had this feature at the open. It never waits for the writer.
    pub fn opened_with(&self, feature: Feature) -> bool {
        self.0.first_features.has(feature)
    }

    /// The features that the file uses.
    pub fn features(&self) -> Vec<Feature> {
        self.lock_writer().meta.features.iter().collect()
    }

    /// The size and the use of the file. It waits for the current commit.
    pub fn usage(&self) -> Usage {
        let state = self.lock_writer();
        let pending: usize = state.free.pending.iter().map(|batch| batch.pages.len()).sum();
        Usage {
            bytes: state.meta.page_count * PAGE_SIZE as u64,
            free_bytes: (state.free.reusable.len() + pending) as u64 * PAGE_SIZE as u64,
            commits: state.meta.txid,
            oldest_snapshot: self.0.snapshots.oldest().min(state.meta.txid),
        }
    }

    /// The size of the file that is in use, in bytes.
    pub fn size(&self) -> u64 {
        self.lock_writer().meta.page_count * PAGE_SIZE as u64
    }

    pub(crate) fn disk(&self) -> &Disk {
        &self.0.disk
    }
}
