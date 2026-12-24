//! A folder for one test. It goes away at the end of the test, also when the test fails.
//!
//! The tests of several crates include this file. It uses only `std`, as `lobster-store` does.

#![allow(dead_code, reason = "each test uses a part")]
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime};

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

pub struct TestDir(PathBuf);

impl TestDir {
    /// A new folder in the temporary folder of the system. The first one of a process also removes
    /// what a killed test left there more than one day ago.
    pub fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let next = NEXT.fetch_add(1, Ordering::Relaxed);
        let temp = std::env::temp_dir();
        if next == 0 {
            remove_old(&temp);
        }
        Self::at(temp.join(format!("lobster-{name}-{}-{next}", std::process::id())))
    }

    /// An empty folder at this place. It replaces an earlier one.
    pub fn at(path: PathBuf) -> Self {
        let _ = fs::remove_dir_all(&path);
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        // A program that stops can still write here, and Windows keeps a file until it is closed.
        for _ in 0..20 {
            match fs::remove_dir_all(&self.0) {
                Err(error) if error.kind() != ErrorKind::NotFound => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                _ => return,
            }
        }
        eprintln!("cannot remove {}", self.0.display());
    }
}

impl Deref for TestDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for TestDir {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<OsStr> for TestDir {
    fn as_ref(&self) -> &OsStr {
        self.0.as_os_str()
    }
}

/// Removes the folders of [`TestDir::new`] in which nothing changed for one day.
pub fn remove_old(temp: &Path) {
    for entry in fs::read_dir(temp).into_iter().flatten().flatten() {
        let is_ours = entry.file_name().to_str().is_some_and(is_name);
        if is_ours
            && entry.file_type().is_ok_and(|kind| kind.is_dir())
            && last_change(&entry.path()).and_then(|time| time.elapsed().ok()) > Some(DAY)
        {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// `lobster-NAME-PROCESS-NUMBER`. Other programs of this project have other names.
fn is_name(name: &str) -> bool {
    let is_number = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let mut parts = name.rsplitn(3, '-');
    parts.by_ref().take(2).filter(|part| is_number(part)).count() == 2
        && parts.next().is_some_and(|start| start.starts_with("lobster-"))
}

/// The time of the last change of the folder or of a file in it.
fn last_change(dir: &Path) -> Option<SystemTime> {
    let files = fs::read_dir(dir).ok()?.flatten().filter_map(|file| file.metadata().ok());
    files.chain(fs::metadata(dir).ok()).filter_map(|data| data.modified().ok()).max()
}
