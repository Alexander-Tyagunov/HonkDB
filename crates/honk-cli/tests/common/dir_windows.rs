//! A directory for one test, which goes away together with the test.

use std::fs;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::process::Child;

pub struct Dir(PathBuf);

impl Dir {
    /// Makes the directory, and removes an older one with this name first.
    pub fn new(path: PathBuf) -> Self {
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    /// Windows has no shell that ends programs after a test that somebody stopped.
    #[allow(dead_code, clippy::unused_self, reason = "only some tests start programs")]
    pub fn guard(&self, _: &Child) {}
}

impl Deref for Dir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for Dir {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
