//! A new private folder in the temporary folder of the system, for the time of one command.

use std::fs::{self, DirBuilder};
use std::ops::Deref;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::token::{hex, random};

/// Only this user can open it. It goes away with this value.
pub struct Folder(PathBuf);

impl Folder {
    pub fn new(parent: &Path) -> Result<Self> {
        // A socket needs a short path.
        let path = parent.join(format!("lobster-{}", hex(&random::<8>()?)));
        DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .with_context(|| format!("cannot make {}", path.display()))?;
        Ok(Self(path))
    }
}

impl Deref for Folder {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
