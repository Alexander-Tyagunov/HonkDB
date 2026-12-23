//! Free pages: which exist, and when the writer can use them again.
//!
//! Commit `t` frees pages that snapshot `t - 1` can still reach. Such a page is
//! safe when each active reader is at `t` or later. It must also stay intact
//! while the other meta page can point to it, so `t` must be older than the
//! current commit.

use std::collections::HashSet;

use crate::file::PageFile;
use crate::meta::{FIRST_DATA_PAGE, Meta};
use crate::page::{CAPACITY, Kind, PageId};
use crate::{Error, Result};

/// The batch id for pages that are safe to use now.
const REUSABLE: u64 = 0;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Batch {
    pub(crate) txid: u64,
    pub(crate) pages: Vec<PageId>,
}

#[derive(Debug, Default)]
pub(crate) struct Freelist {
    pub(crate) reusable: Vec<PageId>,
    pub(crate) pending: Vec<Batch>,
    /// The pages that store this list in the file.
    pub(crate) chain: Vec<PageId>,
}

impl Freelist {
    /// Moves each batch that no snapshot needs to the reusable pages.
    pub(crate) fn reclaim(&mut self, oldest_reader: u64, current: u64) {
        let reusable = &mut self.reusable;
        self.pending.retain_mut(|batch| {
            let keep = batch.txid > oldest_reader || batch.txid >= current;
            if !keep {
                reusable.append(&mut batch.pages);
            }
            keep
        });
    }

    /// Encodes batches as sorted, delta-coded varints. Runs of free pages use one byte each.
    pub(crate) fn encode(reusable: &[PageId], pending: &[Batch]) -> Vec<u8> {
        let mut out = Vec::new();
        encode_batch(&mut out, REUSABLE, reusable.to_vec());
        for batch in pending {
            encode_batch(&mut out, batch.txid, batch.pages.clone());
        }
        out
    }

    /// Reads the list of a commit. The writer overwrites free pages, so a damaged list must not
    /// point to a meta page, past the end of the file, or two times to one page.
    pub(crate) fn load(file: &PageFile, meta: &Meta) -> Result<Self> {
        let mut list = Self::default();
        let mut bytes = Vec::new();
        let mut seen = HashSet::new();
        let mut is_new = |id| (FIRST_DATA_PAGE..meta.page_count).contains(&id) && seen.insert(id);
        let not_valid = || Error::Corrupt("the freelist is not valid".into());
        let mut next = meta.freelist;
        while next != 0 {
            if !is_new(next) {
                return Err(not_valid());
            }
            let page = file.read(next)?;
            page.expect(Kind::Freelist, next)?;
            bytes.extend_from_slice(page.payload());
            list.chain.push(next);
            next = page.next();
        }
        list.decode(&bytes, meta.txid, is_new).ok_or_else(not_valid)?;
        Ok(list)
    }

    fn decode(
        &mut self,
        mut bytes: &[u8],
        last_txid: u64,
        mut is_new: impl FnMut(PageId) -> bool,
    ) -> Option<()> {
        while !bytes.is_empty() {
            let txid = read_varint(&mut bytes)?;
            let count = read_varint(&mut bytes)?;
            let mut pages = Vec::new();
            let mut id = 0u64;
            for _ in 0..count {
                id = id.checked_add(read_varint(&mut bytes)?).filter(|id| is_new(*id))?;
                pages.push(id);
            }
            if txid == REUSABLE {
                self.reusable.append(&mut pages);
            } else if txid > last_txid {
                return None;
            } else {
                self.pending.push(Batch { txid, pages });
            }
        }
        Some(())
    }
}

/// The number of chain pages for an encoded list.
pub(crate) fn chain_len(encoded: usize) -> usize {
    encoded.div_ceil(CAPACITY)
}

fn encode_batch(out: &mut Vec<u8>, txid: u64, mut pages: Vec<PageId>) {
    if pages.is_empty() {
        return;
    }
    pages.sort_unstable();
    write_varint(out, txid);
    write_varint(out, pages.len() as u64);
    let mut last = 0;
    for id in pages {
        write_varint(out, id - last);
        last = id;
    }
}

fn write_varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn read_varint(bytes: &mut &[u8]) -> Option<u64> {
    let mut v = 0u64;
    for shift in (0..64).step_by(7) {
        let (&b, rest) = bytes.split_first()?;
        *bytes = rest;
        v |= u64::from(b & 0x7F) << shift;
        if b < 0x80 {
            return Some(v);
        }
    }
    None
}
