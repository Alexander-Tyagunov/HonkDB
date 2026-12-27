//! Positional file access and the exclusive process lock.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::Path;

use crate::page::{PAGE_SIZE, Page, PageId};
use crate::{Error, Result};

/// The bytes of a database. A file is the usual storage. Tests use one that loses its power.
pub trait Storage: Send + Sync {
    /// The length in bytes.
    fn size(&self) -> io::Result<u64>;

    /// Fills `buf` from `offset`. It is an error when the storage ends before that.
    fn read_at(&self, buf: &mut [u8], offset: u64) -> io::Result<()>;

    /// Writes all bytes at `offset`, and makes the storage longer when necessary.
    fn write_at(&self, buf: &[u8], offset: u64) -> io::Result<()>;

    /// Returns after all earlier writes are durable, and the length too.
    fn sync(&self) -> io::Result<()>;

    /// Returns after all earlier writes are durable that went to bytes which the storage already had at an
    /// earlier [`Storage::sync`]. The engine expects nothing for a longer storage. This can be faster, and
    /// a storage that does not know a faster way does a complete sync.
    fn sync_data(&self) -> io::Result<()> {
        self.sync()
    }

    /// Writes bytes that are there already to the same place. The bytes on the disk must not change, so
    /// a power cut during the write does no harm.
    fn write_again(&self, offset: u64, len: usize) -> io::Result<()> {
        let mut bytes = vec![0; len];
        self.read_at(&mut bytes, offset)?;
        self.write_at(&bytes, offset)
    }

    /// The bytes at the end of each page that this storage needs for itself, at most 64. The engine
    /// keeps them 0 and never reads them. A storage that encrypts has the nonce and the tag there. It
    /// gets only complete pages, and reports a page that somebody changed as
    /// [`io::ErrorKind::InvalidData`].
    fn reserved(&self) -> usize {
        0
    }

    /// Makes the storage for a copy of this database in an empty file. A storage that encrypts must
    /// also encrypt the copy.
    fn for_copy(&self, file: Box<dyn Storage>) -> io::Result<Box<dyn Storage>> {
        Ok(file)
    }
}

impl Storage for File {
    fn size(&self) -> io::Result<u64> {
        Ok(self.metadata()?.len())
    }

    fn read_at(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
        read_at(self, buf, offset)
    }

    fn write_at(&self, buf: &[u8], offset: u64) -> io::Result<()> {
        write_at(self, buf, offset)
    }

    /// On macOS, `sync_all` uses `F_FULLFSYNC`.
    fn sync(&self) -> io::Result<()> {
        // A fuzz test makes thousands of commits per second and never cuts the power.
        if cfg!(fuzzing) { Ok(()) } else { self.sync_all() }
    }

    /// On Linux, this is `fdatasync`. It does not wait for the time of the last change, which costs a
    /// second write to the disk on ext4 and XFS. Other systems do a complete sync.
    fn sync_data(&self) -> io::Result<()> {
        if cfg!(all(target_os = "linux", not(fuzzing))) {
            File::sync_data(self)
        } else {
            self.sync()
        }
    }
}

/// The file of a database, with its lock.
///
/// A program that the process starts at this moment has a copy of the open file for a short time, and
/// that copy would keep the lock after the close. So the end of this value gives the lock back first.
///
/// Nothing in the engine may use the file after that, or two programs could write. So this type gives no
/// second handle to the file: all users of a store share this one value, and the last one ends it.
pub(crate) struct LockedFile(File);

impl Drop for LockedFile {
    fn drop(&mut self) {
        // After an error, the close gives the lock back.
        let _ = self.0.unlock();
    }
}

impl Storage for LockedFile {
    fn size(&self) -> io::Result<u64> {
        self.0.size()
    }

    fn read_at(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
        self.0.read_at(buf, offset)
    }

    fn write_at(&self, buf: &[u8], offset: u64) -> io::Result<()> {
        self.0.write_at(buf, offset)
    }

    fn sync(&self) -> io::Result<()> {
        self.0.sync()
    }

    fn sync_data(&self) -> io::Result<()> {
        Storage::sync_data(&self.0)
    }
}

/// Opens the file and takes the exclusive lock. With `create`, the file must not exist.
pub(crate) fn open(path: &Path, create: bool) -> Result<LockedFile> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(create);
    // Other users of the computer must not read a new database.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(LockedFile(file)),
        Err(TryLockError::WouldBlock) => Err(Error::Locked),
        Err(TryLockError::Error(e)) => Err(e.into()),
    }
}

/// Storage in pages.
pub(crate) struct PageFile(pub(crate) Box<dyn Storage>);

impl PageFile {
    pub(crate) fn page_count(&self) -> Result<u64> {
        Ok(self.0.size()? / PAGE_SIZE as u64)
    }

    pub(crate) fn read(&self, id: PageId) -> Result<Page> {
        let mut bytes = [0; PAGE_SIZE];
        self.0.read_at(&mut bytes, offset(id)?).map_err(damage)?;
        Page::from_disk(bytes, id, self.0.reserved())
    }

    /// Writes a page of the file again, without any change.
    pub(crate) fn write_again(&self, id: PageId) -> Result<()> {
        self.0.write_again(offset(id)?, PAGE_SIZE).map_err(damage)
    }

    /// Writes consecutive pages, starting at `id`.
    pub(crate) fn write(&self, id: PageId, bytes: &[u8]) -> Result<()> {
        Ok(self.0.write_at(bytes, offset(id)?)?)
    }

    pub(crate) fn sync(&self) -> Result<()> {
        Ok(self.0.sync()?)
    }

    /// See [`Storage::sync_data`].
    pub(crate) fn sync_data(&self) -> Result<()> {
        Ok(self.0.sync_data()?)
    }
}

/// A storage that encrypts finds a changed page before the engine sees it.
pub(crate) fn damage(error: io::Error) -> Error {
    if error.kind() == io::ErrorKind::InvalidData {
        return Error::Corrupt(error.to_string());
    }
    error.into()
}

fn offset(id: PageId) -> Result<u64> {
    id.checked_mul(PAGE_SIZE as u64)
        .ok_or_else(|| Error::Corrupt(format!("page id {id} is out of range")))
}

/// Makes the directory entry of a new file durable.
#[cfg(unix)]
pub fn sync_parent(path: &Path) -> io::Result<()> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    File::open(parent.unwrap_or(Path::new(".")))?.sync_all()
}

/// Windows has no directory sync. NTFS logs the directory entry.
#[cfg(not(unix))]
pub fn sync_parent(_: &Path) -> io::Result<()> {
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

#[cfg(test)]
mod tests;
