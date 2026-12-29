//! A new private folder for the time of one command.

use std::fs::{self, DirBuilder};
use std::ops::Deref;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::token::{hex, random};

/// Only this user can open it. It goes away with this value.
pub struct Folder {
    path: PathBuf,
    /// It is locked while the command runs, so another one does not remove the folder.
    #[cfg(windows)]
    lock: Option<fs::File>,
}

/// The name of the locked file.
#[cfg(windows)]
const LOCK: &str = "in-use";

impl Folder {
    pub fn new(parent: &Path) -> Result<Self> {
        // A socket needs a short path.
        let path = parent.join(format!("honk-{}", hex(&random::<8>()?)));
        let folder = DirBuilder::new();
        #[cfg(unix)]
        let folder = {
            let mut folder = folder;
            std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
            folder
        };
        folder.create(&path).with_context(|| format!("cannot make {}", path.display()))?;
        #[cfg(windows)]
        let lock = {
            let lock = honk_views::files::private().create_new(true).open(path.join(LOCK))?;
            lock.try_lock()?;
            Some(lock)
        };
        Ok(Self {
            path,
            #[cfg(windows)]
            lock,
        })
    }

    /// In the temporary folder of the system, or on Windows in the profile of the person.
    pub fn of_command() -> Result<Self> {
        #[cfg(not(windows))]
        return Self::new(&std::env::temp_dir());
        #[cfg(windows)]
        {
            let parent = own()?;
            sweep(&parent);
            Self::new(&parent)
        }
    }
}

/// The folder for private files on Windows, `%LOCALAPPDATA%\HonkDB`. Windows gives the profile of a person
/// only to this person, to the system and to administrators. `TEMP` can lead to a folder for
/// everybody, and `APPDATA` to another computer.
#[cfg(windows)]
pub fn own() -> Result<PathBuf> {
    let folder = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let folder = folder.filter(|folder| is_on_disk(folder)).context(
        "LOCALAPPDATA is not a folder on a disk of this computer, so there is no private place",
    )?;
    let folder = folder.join("HonkDB");
    fs::create_dir_all(&folder).with_context(|| format!("cannot make {}", folder.display()))?;
    let data = fs::symlink_metadata(&folder)?;
    anyhow::ensure!(data.is_dir(), "{} is a link or a file", folder.display());
    Ok(folder)
}

/// A full path that starts with a letter of a disk, and not with the name of another computer.
#[cfg(windows)]
fn is_on_disk(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    let first = path.components().next();
    path.is_absolute()
        && matches!(first, Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_)))
}

/// Removes the folders of commands that ended by force. The system gave their locks back. A new folder can be
/// without its lock for a moment, so only old ones go away.
#[cfg(windows)]
fn sweep(parent: &Path) {
    const OLD: std::time::Duration = std::time::Duration::from_secs(60 * 60);
    let Ok(all) = fs::read_dir(parent) else { return };
    for entry in all.flatten() {
        let name = entry.file_name();
        let is_ours = name
            .to_str()
            .and_then(|name| name.strip_prefix("honk-"))
            .is_some_and(|rest| rest.len() == 16 && rest.bytes().all(|b| b.is_ascii_hexdigit()));
        let is_old = entry.metadata().is_ok_and(|data| {
            data.is_dir() && data.modified().is_ok_and(|at| at.elapsed().is_ok_and(|age| age > OLD))
        });
        let is_free = || {
            let lock = fs::File::open(entry.path().join(LOCK));
            // Without the file, the command stopped before it wrote something.
            lock.map_or(true, |lock| lock.try_lock().is_ok())
        };
        if is_ours && is_old && is_free() {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

impl Deref for Folder {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        #[cfg(windows)]
        if let Some(lock) = self.lock.take() {
            // Also when the close comes later, another command can see that this one is gone.
            let _ = lock.unlock();
        }
        let _ = fs::remove_dir_all(&self.path);
    }
}
