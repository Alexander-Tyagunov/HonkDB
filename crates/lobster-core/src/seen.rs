//! Which commit changed a collection last, so that a program can see that its result is old.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

/// For each collection that changed since the start of the program: the number of the commit.
///
/// A writer adds its number before its commit. So a snapshot can find a number that is higher than
/// its own, but it can never miss a change.
#[derive(Clone, Default)]
pub(crate) struct LastChanges(Arc<Mutex<BTreeMap<u32, u64>>>);

impl LastChanges {
    pub(crate) fn add(&self, collections: impl Iterator<Item = u32>, commit: u64) {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.extend(collections.map(|collection| (collection, commit)));
    }

    /// A number that is the same only when the collection is the same. `now` is the commit of the
    /// snapshot.
    pub(crate) fn of(&self, collection: u32, now: u64) -> u64 {
        let all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        // With a later change, nobody knows the last one before this snapshot. Its own number is
        // right too, because each commit has another one.
        all.get(&collection).map_or(0, |last| *last.min(&now))
    }
}
