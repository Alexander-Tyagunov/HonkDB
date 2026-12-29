//! Small private files beside a database: each change replaces the complete file in one step.

use std::ffi::OsString;
use std::fs::{self, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, anyhow, bail};
use honk_core::sync_parent;
use serde::Serialize;
use serde::de::DeserializeOwned;

/// How long a command waits for another one that changes the same file.
const LOCK_TIME: Duration = Duration::from_secs(10);
/// How long a change waits for a program that reads the old file.
#[cfg(windows)]
const READ_TIME: Duration = Duration::from_secs(3);

/// The path of a file beside another one, for example `DB.users`.
pub fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(suffix);
    name.into()
}

/// Reads a small file with JSON. A file that is not there has the default content.
pub fn read<T: Default + DeserializeOwned>(path: &Path) -> Result<T> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .with_context(|| format!("{} has a wrong content", path.display())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(error).with_context(|| format!("cannot read {}", path.display())),
    }
}

/// Replaces a file with JSON in one step, so a server never reads a half of it. Only the owner can
/// read the new file.
pub fn replace<T: Default + Serialize + DeserializeOwned>(
    path: &Path,
    change: impl FnOnce(&mut T) -> Result<()>,
) -> Result<()> {
    replace_with(path, read, change)
}

/// As [`replace`], with another way to read the old file.
pub fn replace_with<T: Serialize>(
    path: &Path,
    read: impl FnOnce(&Path) -> Result<T>,
    change: impl FnOnce(&mut T) -> Result<()>,
) -> Result<()> {
    replace_for(None, path, read, change)
}

/// As [`replace_with`], for a file that a server needs too. When root changes it, the file belongs to
/// the owner of the database and not to root, or the server could not read it any more.
pub fn replace_beside<T: Serialize>(
    db: &Path,
    path: &Path,
    read: impl FnOnce(&Path) -> Result<T>,
    change: impl FnOnce(&mut T) -> Result<()>,
) -> Result<()> {
    replace_for(Some(db), path, read, change)
}

fn replace_for<T: Serialize>(
    db: Option<&Path>,
    path: &Path,
    read: impl FnOnce(&Path) -> Result<T>,
    change: impl FnOnce(&mut T) -> Result<()>,
) -> Result<()> {
    // Two commands at the same time would lose one change.
    let lock = lock(path)?;
    if let Some(db) = db {
        give_to_owner(&lock, db)?;
    }
    let new = with_suffix(path, ".new");
    // A program that stopped can leave this file. With the lock, nobody uses it now.
    match fs::remove_file(&new) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            return Err(error).with_context(|| format!("cannot remove {}", new.display()));
        }
        _ => {}
    }
    let mut out = private().create_new(true).open(&new);
    let out = out.as_mut().map_err(|error| anyhow!("cannot make {}: {error}", new.display()))?;
    let result = (|| {
        if let Some(db) = db {
            give_to_owner(out, db)?;
        }
        let mut file = read(path)?;
        change(&mut file)?;
        out.write_all(&serde_json::to_vec_pretty(&file)?)?;
        out.sync_all()?;
        put(&new, path)?;
        // After a power cut, something that was removed must not come back.
        Ok(sync_parent(path)?)
    })();
    if result.is_err() {
        // This function made the file.
        let _ = fs::remove_file(&new);
    }
    result
}

/// Puts the new file in the place of the old one, in one step.
pub fn put(new: &Path, path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        // Some disks refuse this while another program reads the old file, for example a server or
        // the search for viruses. A reader needs only a moment.
        let end = Instant::now() + READ_TIME;
        while let Err(error) = fs::rename(new, path) {
            if error.kind() != io::ErrorKind::PermissionDenied || Instant::now() > end {
                return Err(error);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    fs::rename(new, path)
}

/// Gives an open file of root to the owner of the database. Other people cannot give files away, and
/// theirs has the right owner already.
fn give_to_owner(file: &fs::File, db: &Path) -> Result<()> {
    #[cfg(unix)]
    if rustix::process::geteuid().is_root() {
        use std::os::unix::fs::MetadataExt;
        let owner = fs::metadata(db)?;
        std::os::unix::fs::fchown(file, Some(owner.uid()), Some(owner.gid()))?;
    }
    #[cfg(not(unix))]
    let _ = (file, db);
    Ok(())
}

/// Options for a file that only the owner can use.
pub fn private() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
}

/// Waits for the lock of a file. The system gives it back when the program ends, also after a crash.
/// The empty file `.lock` stays: without it, two programs could lock two different files.
pub fn lock(path: &Path) -> Result<fs::File> {
    let place = with_suffix(path, ".lock");
    let file = open_lock(&place)?;
    let end = Instant::now() + LOCK_TIME;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::WouldBlock) if Instant::now() < end => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(TryLockError::WouldBlock) => {
                bail!("another command changes {} for a long time", path.display())
            }
            Err(TryLockError::Error(error)) => {
                return Err(error).with_context(|| format!("cannot lock {}", place.display()));
            }
        }
    }
}

/// Opens the lock file, or makes it. It must be a usual file. The look is at the open file, so nobody
/// can exchange it after the look.
fn open_lock(place: &Path) -> Result<fs::File> {
    let mut options = private();
    options.create(true).truncate(false);
    #[cfg(unix)]
    {
        use rustix::fs::OFlags;
        // A link is an error, and a pipe must not make this wait.
        let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK;
        std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, flags.bits().cast_signed());
    }
    match options.open(place) {
        Ok(file) if file.metadata()?.is_file() => Ok(file),
        // The error of the system for a link or a pipe does not tell the reason. This look at the
        // name is only for the text.
        Err(error) if fs::symlink_metadata(place).map_or(true, |data| data.is_file()) => {
            Err(error).with_context(|| format!("cannot open {}", place.display()))
        }
        _ => bail!("{} is not a usual file", place.display()),
    }
}

/// Opens a file, or returns `None` when there is none. It must be a usual file and not a link. The
/// look is at the open file, so nobody can exchange it after the look.
pub fn open_usual(path: &Path) -> Result<Option<fs::File>> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use rustix::fs::OFlags;
        // A link is an error, and a pipe must not make this wait.
        let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK;
        std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, flags.bits().cast_signed());
    }
    let file = match options.open(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        file => file.with_context(|| format!("cannot open {}", path.display()))?,
    };
    let data = file.metadata()?;
    if !data.is_file() {
        bail!("{} is not a usual file", path.display());
    }
    Ok(Some(file))
}

/// The same for a private file such as the accounts, which only this user can use.
pub fn open_own(path: &Path) -> Result<Option<fs::File>> {
    let Some(file) = open_usual(path)? else { return Ok(None) };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let data = file.metadata()?;
        if data.uid() != rustix::process::geteuid().as_raw() {
            bail!("{} belongs to another user", path.display());
        }
        if data.mode() & 0o077 != 0 {
            bail!("other users can use {0}. Run: chmod 600 {0}", path.display());
        }
    }
    Ok(Some(file))
}

/// The time, the size and the number of the file. Each change makes a new file, so the number
/// changes also when the time and the size stay equal.
pub type Stamp = (SystemTime, u64, u64);

/// The stamp of a file, to see that another one took its place. Without the number of the file, two
/// changes in one tick of the clock look equal, and a right that somebody took away could stay. So
/// other systems have no stamp, and their callers read the file each time.
pub fn stamp(file: &fs::Metadata) -> io::Result<Stamp> {
    #[cfg(unix)]
    return Ok((file.modified()?, file.len(), std::os::unix::fs::MetadataExt::ino(file)));
    #[cfg(not(unix))]
    {
        let _ = file;
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// Removes a file, or returns `false` when there is none.
pub fn remove_if_there(path: &Path) -> Result<bool> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error).with_context(|| format!("cannot remove {}", path.display())),
    }
}
