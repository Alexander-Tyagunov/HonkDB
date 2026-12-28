//! Copies one commit to a new file.

use std::collections::HashSet;
use std::io;
use std::path::Path;

use crate::file::{self, PageFile, sync_parent};
use crate::freelist::Freelist;
use crate::meta::{FIRST_DATA_PAGE, Meta};
use crate::page::{PAGE_SIZE, Page};
use crate::{Error, Result, Store};

/// 1 MiB.
const CHUNK_PAGES: u64 = 256;
/// The copy is read one time, by a check.
const COPY_CACHE_PAGES: usize = 256;

/// Reads pages as they are. After a power cut, a free page can have a part of a write, which a storage
/// with encryption refuses.
fn read_chunk(from: &PageFile, first: u64, bytes: &mut [u8]) -> Result<()> {
    let start = first * PAGE_SIZE as u64;
    match from.0.read_at(bytes, start) {
        Err(error) if error.kind() == io::ErrorKind::InvalidData => {}
        result => return Ok(result?),
    }
    for (at, page) in (start..).step_by(PAGE_SIZE).zip(bytes.chunks_mut(PAGE_SIZE)) {
        match from.0.read_at(page, at) {
            Err(error) if error.kind() == io::ErrorKind::InvalidData => page.fill(0),
            result => result?,
        }
    }
    Ok(())
}

impl Store {
    /// Copies the last commit to a new file and opens the copy. It is an error if the file exists.
    ///
    /// Writers can work during the copy. The meta pages come last, so a copy that stops early is
    /// not a database. A page with damage is copied as it is: call [`Store::check`] on the copy.
    /// A page that cannot be decrypted is all zeros in the copy, which the check finds when the commit
    /// uses it.
    pub fn backup(&self, path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let file = file::open(path, true)?;
        let to = self.disk().file.0.for_copy(Box::new(file)).map_err(Error::from);
        let copy = to.and_then(|to| self.copy_to(PageFile(to))).and_then(|file| {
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
            read_chunk(from, first, &mut bytes)?;
            for (id, page) in (first..end).zip(bytes.as_chunks_mut::<PAGE_SIZE>().0) {
                if unused.contains(&id) {
                    page.fill(0);
                } else if let Ok(mut used) = Page::from_disk(*page, id, from.0.reserved()) {
                    // The copy has the same content and commit number, but no unused bytes.
                    used.clear_unused();
                    used.seal(id, used.txid());
                    *page = *used.bytes();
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
