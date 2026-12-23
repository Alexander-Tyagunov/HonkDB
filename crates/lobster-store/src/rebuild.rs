//! Writes the content of one commit into a new file.

use std::path::Path;

use crate::{Direction, Feature, Result, Storage, Store};

/// The new pages stay in memory until a commit, so a large tree needs more than one.
const BATCH_BYTES: usize = 16 << 20;
/// The memory for a key in a list, in addition to its bytes.
const ID_BYTES: usize = 48;

impl Store {
    /// Writes all trees of the last commit into a new file, and opens it. It is an error if the
    /// file exists.
    ///
    /// The new file has the newest format, full pages in the order of the keys, and no free pages
    /// from earlier changes. The trees that `has_ids` selects get the compact layout: their keys must
    /// be as in [`crate::WriteTxn::change_ids`]. Writers can work during the copy. A copy that stops early is a valid
    /// file with a part of the content, so give it its final name after the end.
    /// An encrypted database gives an encrypted copy.
    pub fn rebuild(&self, path: impl AsRef<Path>, has_ids: impl Fn(&str) -> bool) -> Result<Self> {
        self.rebuild_with(path, has_ids, |file| Ok(self.disk().file.0.for_copy(file)?))
    }

    /// The same, with `wrap` for the new file as in [`Store::create_with`].
    pub fn rebuild_with(
        &self,
        path: impl AsRef<Path>,
        has_ids: impl Fn(&str) -> bool,
        wrap: impl FnOnce(Box<dyn Storage>) -> Result<Box<dyn Storage>>,
    ) -> Result<Self> {
        let path = path.as_ref();
        let copy = Self::create_with(path, wrap)?;
        let result = self.copy_trees(&copy, &has_ids);
        if let Err(error) = result {
            drop(copy);
            // This function made the file. The first error is the one to report.
            let _ = std::fs::remove_file(path);
            return Err(error);
        }
        Ok(copy)
    }

    fn copy_trees(&self, to: &Self, has_ids: &dyn Fn(&str) -> bool) -> Result<()> {
        let (features, from) = {
            let state = self.lock_writer();
            (state.meta.features, self.read()?)
        };
        let mut txn = to.write()?;
        for feature in features.iter() {
            txn.use_feature(feature)?;
        }
        let mut bytes = 0;
        for name in from.names()? {
            let tree = from.tree(&name)?;
            let has_ids = tree.is_compact()? || has_ids(&name);
            if has_ids {
                txn.use_feature(Feature::CompactIndexes)?;
            }
            let mut ids = Vec::new();
            let mut range = tree.range(&[], None, Direction::Forward)?;
            while let Some(entry) = range.next_entry()? {
                if has_ids {
                    bytes += entry.key().len() + ID_BYTES;
                    ids.push((entry.key().to_vec(), true));
                } else {
                    let value = entry.value()?;
                    txn.put(&name, entry.key(), &value)?;
                    bytes += entry.key().len() + value.len();
                }
                if bytes >= BATCH_BYTES {
                    txn.change_ids(&name, &mut ids)?;
                    ids.clear();
                    txn.commit()?;
                    txn = to.write()?;
                    bytes = 0;
                }
            }
            if !ids.is_empty() {
                txn.change_ids(&name, &mut ids)?;
            }
        }
        txn.commit()
    }
}
