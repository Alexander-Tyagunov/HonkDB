//! Opening a database file and starting transactions.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::cache::Cache;
use crate::file::{self, PageFile, Storage, sync_parent};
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
    /// `false` when one of the two meta pages was damaged.
    is_complete: bool,
}

pub(crate) struct WriterState {
    pub(crate) free: Freelist,
    pub(crate) meta: Meta,
    /// Set from the first sync to the end of a commit. It stays set when one of the steps fails.
    pub(crate) commit_unknown: bool,
    /// `false` until this store knows that the commit it opened survives a power cut.
    is_durable: bool,
}

impl Store {
    /// Creates a new file. It is an error if the file exists.
    pub fn create(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let store = Self::create_in(Box::new(file::open(path, true)?), DEFAULT_CACHE_PAGES)?;
        sync_parent(path)?;
        Ok(store)
    }

    /// Opens a file and takes an exclusive lock on it.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_with_cache(path, DEFAULT_CACHE_PAGES)
    }

    /// Opens a file with a page cache of `pages` pages of 4 KiB.
    pub fn open_with_cache(path: impl AsRef<Path>, pages: usize) -> Result<Self> {
        Self::open_in(Box::new(file::open(path.as_ref(), false)?), pages)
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
        let (meta, is_complete) = Meta::load(&file)?;
        let free = Freelist::load(&file, &meta)?;
        Ok(Self(Arc::new(Shared {
            disk: Disk { file, cache: Cache::new(cache_pages) },
            snapshots: Snapshots::new(meta.txid, meta.root),
            is_complete,
            writer: Mutex::new(WriterState { free, meta, commit_unknown: false, is_durable }),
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
    /// place, so this cannot damage the page.
    fn keep_opened_commit(&self, state: &mut WriterState) -> Result<()> {
        state.commit_unknown = true;
        self.0.disk.file.write(state.meta.slot(), state.meta.encode().bytes())?;
        self.0.disk.file.sync()?;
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

    /// The size of the file that is in use, in bytes.
    pub fn size(&self) -> u64 {
        self.lock_writer().meta.page_count * PAGE_SIZE as u64
    }

    pub(crate) fn disk(&self) -> &Disk {
        &self.0.disk
    }
}
