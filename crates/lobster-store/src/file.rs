//! Positional file access and the exclusive process lock.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::Path;

use crate::page::{PAGE_SIZE, Page, PageId};
use crate::{Error, Result};

pub(crate) struct PageFile(File);

impl PageFile {
    /// Opens the file and takes the exclusive lock. With `create`, the file must not exist.
    pub(crate) fn open(path: &Path, create: bool) -> Result<Self> {
        let mut options = OpenOptions::new();
        options.read(true).write(true).create_new(create);
        // Other users of the computer must not read a new database.
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let file = options.open(path)?;
        match file.try_lock() {
            Ok(()) => Ok(Self(file)),
            Err(TryLockError::WouldBlock) => Err(Error::Locked),
            Err(TryLockError::Error(e)) => Err(e.into()),
        }
    }

    pub(crate) fn page_count(&self) -> Result<u64> {
        Ok(self.0.metadata()?.len() / PAGE_SIZE as u64)
    }

    pub(crate) fn read(&self, id: PageId) -> Result<Page> {
        let mut bytes = [0; PAGE_SIZE];
        read_at(&self.0, &mut bytes, offset(id)?)?;
        Page::from_disk(bytes, id)
    }

    /// Writes consecutive pages, starting at `id`.
    pub(crate) fn write(&self, id: PageId, bytes: &[u8]) -> Result<()> {
        Ok(write_at(&self.0, bytes, offset(id)?)?)
    }

    /// Makes all writes durable. On macOS, `sync_all` uses `F_FULLFSYNC`.
    pub(crate) fn sync(&self) -> Result<()> {
        // A fuzz test makes thousands of commits per second and never cuts the power.
        if cfg!(fuzzing) {
            return Ok(());
        }
        Ok(self.0.sync_all()?)
    }
}

fn offset(id: PageId) -> Result<u64> {
    id.checked_mul(PAGE_SIZE as u64)
        .ok_or_else(|| Error::Corrupt(format!("page id {id} is out of range")))
}

/// Makes the directory entry of a new file durable.
#[cfg(unix)]
pub(crate) fn sync_parent(path: &Path) -> io::Result<()> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    File::open(parent.unwrap_or(Path::new(".")))?.sync_all()
}

/// Windows has no directory sync. NTFS logs the directory entry.
#[cfg(not(unix))]
pub(crate) fn sync_parent(_: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(unix)]
fn read_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, buf, offset)
}

#[cfg(unix)]
fn write_at(file: &File, buf: &[u8], offset: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(file, buf, offset)
}

#[cfg(windows)]
fn read_at(file: &File, mut buf: &mut [u8], mut offset: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        match file.seek_read(buf, offset) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => {
                buf = &mut buf[n..];
                offset += n as u64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[cfg(windows)]
fn write_at(file: &File, mut buf: &[u8], mut offset: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        match file.seek_write(buf, offset) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => {
                buf = &buf[n..];
                offset += n as u64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
