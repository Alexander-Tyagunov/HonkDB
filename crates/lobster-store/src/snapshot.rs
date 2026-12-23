//! Publication of commits to readers, without locks.
//!
//! The writer publishes a commit with a store to `current`. A reader first
//! announces a transaction id in its slot and then checks that `current` still
//! has that id. The writer publishes first and scans the slots later. In the
//! single total order of `SeqCst`, one of the two always sees the other:
//!
//! - The reader's check comes before the next publication. Then its slot store
//!   comes before each later scan, and the writer keeps the pages.
//! - The reader's check comes after the publication. Then the reader sees a new
//!   id and tries again.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};

use crate::page::PageId;
use crate::{Error, Result};

const SLOTS: usize = 512;
const IDLE: u64 = u64::MAX;

/// One slot per cache line pair, so readers on different cores do not disturb each other.
#[repr(align(128))]
struct Slot(AtomicU64);

pub(crate) struct Snapshots {
    current: AtomicU64,
    /// Catalog roots of the last two commits, at index `txid % 2`.
    roots: [AtomicU64; 2],
    slots: Box<[Slot]>,
}

/// A reader registration. It protects the pages of `txid` until [`Snapshots::release`].
#[derive(Clone, Copy)]
pub(crate) struct Lease {
    slot: usize,
    pub(crate) txid: u64,
    pub(crate) root: PageId,
}

thread_local! {
    /// The slot that this thread used last. It is usually free again.
    static HINT: Cell<usize> = const { Cell::new(usize::MAX) };
}

impl Snapshots {
    pub(crate) fn new(txid: u64, root: PageId) -> Self {
        Self {
            current: AtomicU64::new(txid),
            roots: [AtomicU64::new(root), AtomicU64::new(root)],
            slots: (0..SLOTS).map(|_| Slot(AtomicU64::new(IDLE))).collect(),
        }
    }

    pub(crate) fn current(&self) -> u64 {
        self.current.load(SeqCst)
    }

    pub(crate) fn acquire(&self) -> Result<Lease> {
        let hint = HINT.get();
        let first = if hint == usize::MAX { thread_seed() } else { hint };
        for i in 0..SLOTS {
            let slot = (first + i) % SLOTS;
            let state = &self.slots[slot].0;
            let mut txid = self.current();
            if state.compare_exchange(IDLE, txid, SeqCst, SeqCst).is_err() {
                continue;
            }
            HINT.set(slot);
            loop {
                // The root at `txid % 2` changes only in commit `txid + 2`,
                // which comes after `current` leaves `txid`.
                let root = self.roots[(txid % 2) as usize].load(SeqCst);
                let now = self.current();
                if now == txid {
                    return Ok(Lease { slot, txid, root });
                }
                txid = now;
                state.store(txid, SeqCst);
            }
        }
        Err(Error::TooManyReaders)
    }

    pub(crate) fn release(&self, lease: Lease) {
        self.slots[lease.slot].0.store(IDLE, SeqCst);
    }

    /// Only the writer calls this, after the commit is durable.
    pub(crate) fn publish(&self, txid: u64, root: PageId) {
        self.roots[(txid % 2) as usize].store(root, SeqCst);
        self.current.store(txid, SeqCst);
    }

    /// The oldest snapshot that is in use. This is `current` when there are no readers.
    pub(crate) fn oldest(&self) -> u64 {
        let current = self.current();
        self.slots.iter().map(|s| s.0.load(SeqCst)).fold(current, u64::min)
    }
}

fn thread_seed() -> usize {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    std::thread::current().id().hash(&mut hasher);
    hasher.finish() as usize % SLOTS
}
