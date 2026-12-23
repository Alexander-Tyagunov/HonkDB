//! Opening a database file and starting transactions.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::cache::Cache;
use crate::file::{PageFile, sync_parent};
use crate::freelist::Freelist;
use crate::meta::Meta;
use crate::page::PAGE_SIZE;
use crate::pages::Disk;
use crate::snapshot::Snapshots;
use crate::txn::{ReadTxn, WriteTxn};
use crate::{Error, Result};

/// 64 MiB of pages.
const DEFAULT_CACHE_PAGES: usize = 16 * 1024;

/// An open database file. A clone shares the same file, cache and writer.
#[derive(Clone)]
pub struct Store(Arc<Shared>);

pub(crate) struct Shared {
    pub(crate) disk: Disk,
    pub(crate) snapshots: Snapshots,
    writer: Mutex<WriterState>,
}

pub(crate) struct WriterState {
    pub(crate) free: Freelist,
    pub(crate) meta: Meta,
    /// Set while the meta page is written. It stays set when that write fails.
    pub(crate) commit_unknown: bool,
}

impl Store {
    /// Creates a new file. It is an error if the file exists.
    pub fn create(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let file = PageFile::open(path, true)?;
        let metas = [Meta::empty(0), Meta::empty(1)];
        file.write(0, &metas.map(|m| *m.encode().bytes()).concat())?;
        file.sync()?;
        sync_parent(path)?;
        Self::start(file, DEFAULT_CACHE_PAGES)
    }

    /// Opens a file and takes an exclusive lock on it.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_with_cache(path, DEFAULT_CACHE_PAGES)
    }

    /// Opens a file with a page cache of `pages` pages of 4 KiB.
    pub fn open_with_cache(path: impl AsRef<Path>, pages: usize) -> Result<Self> {
        Self::start(PageFile::open(path.as_ref(), false)?, pages)
    }

    fn start(file: PageFile, cache_pages: usize) -> Result<Self> {
        let meta = Meta::load(&file)?;
        let free = Freelist::load(&file, meta.freelist, meta.page_count)?;
        Ok(Self(Arc::new(Shared {
            disk: Disk { file, cache: Cache::new(cache_pages) },
            snapshots: Snapshots::new(meta.txid, meta.root),
            writer: Mutex::new(WriterState { free, meta, commit_unknown: false }),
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
        let current = state.meta.txid;
        state.free.reclaim(self.0.snapshots.oldest(), current);
        Ok(WriteTxn::start(&self.0, state))
    }

    pub(crate) fn lock_writer(&self) -> MutexGuard<'_, WriterState> {
        self.0.writer.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The size of the file that is in use, in bytes.
    pub fn size(&self) -> u64 {
        self.lock_writer().meta.page_count * PAGE_SIZE as u64
    }

    pub(crate) fn disk(&self) -> &Disk {
        &self.0.disk
    }
}
