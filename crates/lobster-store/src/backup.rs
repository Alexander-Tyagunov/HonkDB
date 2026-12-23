//! Copies one commit to a new file.

use std::collections::HashSet;
use std::path::Path;

use crate::file::{self, PageFile, sync_parent};
use crate::freelist::Freelist;
use crate::meta::{FIRST_DATA_PAGE, Meta};
use crate::page::PAGE_SIZE;
use crate::{Result, Store};

/// 1 MiB.
const CHUNK_PAGES: u64 = 256;
/// The copy is read one time, by a check.
const COPY_CACHE_PAGES: usize = 256;

impl Store {
    /// Copies the last commit to a new file and opens the copy. It is an error if the file exists.
    ///
    /// Writers can work during the copy. The meta pages come last, so a copy that stops early is
    /// not a database. A page with damage is copied as it is: call [`Store::check`] on the copy.
    pub fn backup(&self, path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let file = file::open(path, true)?;
        let copy = self.copy_to(PageFile(Box::new(file))).and_then(|file| {
            sync_parent(path)?;
            Self::open_in(file.0, COPY_CACHE_PAGES)
        });
        if copy.is_err() {
            // This function made the file. The first error is the one to report.
            let _ = std::fs::remove_file(path);
        }
        copy
    }

    fn copy_to(&self, to: PageFile) -> Result<PageFile> {
        // The snapshot keeps the pages of the commit and of its freelist.
        let (meta, _snapshot) = {
            let state = self.lock_writer();
            (state.meta, self.read()?)
        };
        let from = &self.disk().file;
        // A free page can change during the copy, and it can hold deleted data.
        let free = Freelist::load(from, &meta)?;
        let pending = free.pending.iter().flat_map(|batch| &batch.pages);
        let unused: HashSet<_> = free.reusable.iter().chain(pending).copied().collect();

        let mut bytes = Vec::new();
        let mut first = FIRST_DATA_PAGE;
        while first < meta.page_count {
            let end = meta.page_count.min(first + CHUNK_PAGES);
            bytes.resize((end - first) as usize * PAGE_SIZE, 0);
            from.0.read_at(&mut bytes, first * PAGE_SIZE as u64)?;
            for (id, page) in (first..end).zip(bytes.as_chunks_mut::<PAGE_SIZE>().0) {
                if unused.contains(&id) {
                    page.fill(0);
                }
            }
            to.write(first, &bytes)?;
            first = end;
        }
        to.sync()?;
        // Both meta pages have the same commit, so the copy has no damaged or older one.
        for meta in [meta, Meta { txid: meta.txid + 1, ..meta }] {
            to.write(meta.slot(), meta.encode().bytes())?;
        }
        to.sync()?;
        Ok(to)
    }
}
