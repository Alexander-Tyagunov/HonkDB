//! A sharded page cache with CLOCK eviction.
//!
//! A hit takes a shared lock on one shard for a map lookup. No lock is held
//! during disk I/O, so a slow read never blocks other readers.

use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError, RwLock};

use crate::page::{Page, PageId};

const SHARDS: usize = 16;

/// Multiplicative hash for page ids. The factor is random, so a prepared file cannot choose
/// ids that collide.
pub(crate) struct IdHasher {
    factor: u64,
    hash: u64,
}

#[derive(Clone)]
pub(crate) struct IdState(u64);

impl Default for IdState {
    fn default() -> Self {
        // An even factor would lose bits.
        Self(RandomState::new().hash_one(0) | 1)
    }
}

impl BuildHasher for IdState {
    type Hasher = IdHasher;

    fn build_hasher(&self) -> IdHasher {
        IdHasher { factor: self.0, hash: 0 }
    }
}

impl Hasher for IdHasher {
    fn finish(&self) -> u64 {
        self.hash
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(u64::from(b));
        }
    }

    fn write_u64(&mut self, id: u64) {
        let x = (self.hash ^ id).wrapping_mul(self.factor);
        self.hash = x ^ (x >> 32);
    }
}

pub(crate) type IdMap<V> = HashMap<PageId, V, IdState>;

struct Frame {
    id: PageId,
    page: Arc<Page>,
    /// A hint for eviction only, so relaxed order is sufficient.
    recent: AtomicBool,
}

#[derive(Default)]
struct Shard {
    index: IdMap<usize>,
    frames: Vec<Frame>,
    hand: usize,
}

pub(crate) struct Cache {
    shards: [RwLock<Shard>; SHARDS],
    frames_per_shard: usize,
}

impl Cache {
    pub(crate) fn new(pages: usize) -> Self {
        Self {
            shards: std::array::from_fn(|_| RwLock::default()),
            frames_per_shard: pages.div_ceil(SHARDS).max(1),
        }
    }

    pub(crate) fn get(&self, id: PageId) -> Option<Arc<Page>> {
        let shard = self.shard(id).read().unwrap_or_else(PoisonError::into_inner);
        let frame = &shard.frames[*shard.index.get(&id)?];
        // Skip the store when possible: it would move the cache line between cores.
        if !frame.recent.load(Ordering::Relaxed) {
            frame.recent.store(true, Ordering::Relaxed);
        }
        Some(Arc::clone(&frame.page))
    }

    /// Adds a page, or replaces the old content of a reused page id.
    pub(crate) fn insert(&self, id: PageId, page: Arc<Page>) {
        let mut shard = self.shard(id).write().unwrap_or_else(PoisonError::into_inner);
        let shard = &mut *shard;
        if let Some(&at) = shard.index.get(&id) {
            shard.frames[at].page = page;
            return;
        }
        let frame = Frame { id, page, recent: AtomicBool::new(false) };
        if shard.frames.len() < self.frames_per_shard {
            shard.index.insert(id, shard.frames.len());
            shard.frames.push(frame);
            return;
        }
        while std::mem::take(shard.frames[shard.hand].recent.get_mut()) {
            shard.hand = (shard.hand + 1) % shard.frames.len();
        }
        let old = std::mem::replace(&mut shard.frames[shard.hand], frame);
        shard.index.remove(&old.id);
        shard.index.insert(id, shard.hand);
        shard.hand = (shard.hand + 1) % shard.frames.len();
    }

    fn shard(&self, id: PageId) -> &RwLock<Shard> {
        &self.shards[id as usize % SHARDS]
    }
}
