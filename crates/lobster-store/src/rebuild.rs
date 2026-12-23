//! Writes the content of one commit into a new file.

use std::path::Path;

use crate::{Direction, Result, Store};

/// The new pages stay in memory until a commit, so a large tree needs more than one.
const BATCH_BYTES: usize = 16 << 20;

impl Store {
    /// Writes all trees of the last commit into a new file, and opens it. It is an error if the
    /// file exists.
    ///
    /// The new file has the newest format, full pages in the order of the keys, and no free pages
    /// from earlier changes. Writers can work during the copy. A copy that stops early is a valid
    /// file with a part of the content, so give it its final name after the end.
    pub fn rebuild(&self, path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let copy = Self::create(path)?;
        let result = self.copy_trees(&copy);
        if let Err(error) = result {
            drop(copy);
            // This function made the file. The first error is the one to report.
            let _ = std::fs::remove_file(path);
            return Err(error);
        }
        Ok(copy)
    }

    fn copy_trees(&self, to: &Self) -> Result<()> {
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
            let mut range = from.tree(&name)?.range(&[], None, Direction::Forward)?;
            while let Some(entry) = range.next_entry()? {
                let value = entry.value()?;
                txn.put(&name, entry.key(), &value)?;
                bytes += entry.key().len() + value.len();
                if bytes >= BATCH_BYTES {
                    txn.commit()?;
                    txn = to.write()?;
                    bytes = 0;
                }
            }
        }
        txn.commit()
    }
}
