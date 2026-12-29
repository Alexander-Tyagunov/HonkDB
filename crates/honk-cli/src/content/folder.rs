//! Folders and files where no step follows a link: each folder is opened from the one around it.

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::path::Path;

use anyhow::{Result, bail, ensure};
use rustix::fs::{
    AtFlags, CWD, Dir, FlockOperation, Mode, OFlags, flock, mkdirat, openat, renameat, unlinkat,
};
use rustix::io::Errno;

const FOLDER: OFlags =
    OFlags::RDONLY.union(OFlags::DIRECTORY).union(OFlags::NOFOLLOW).union(OFlags::CLOEXEC);

pub struct Folder(OwnedFd);

impl Folder {
    /// Opens a folder that the person typed, so its path can go through a link. Nothing below it can.
    /// `None` when another command has it.
    pub fn open(path: &Path) -> io::Result<Option<Self>> {
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
        let folder = openat(CWD, path, flags, Mode::empty())?;
        match flock(&folder, FlockOperation::NonBlockingLockExclusive) {
            Err(Errno::WOULDBLOCK) => Ok(None),
            result => Ok(result.map(|()| Some(Self(folder)))?),
        }
    }

    pub fn again(&self) -> io::Result<Self> {
        self.0.try_clone().map(Self)
    }

    /// Opens a folder in this one. A link is an error.
    pub fn inner(&self, name: &str, make: bool) -> Result<Option<Self>> {
        if make {
            match mkdirat(&self.0, name, Mode::from_raw_mode(0o755)) {
                Err(Errno::EXIST) => {}
                result => result?,
            }
        }
        match openat(&self.0, name, FOLDER, Mode::empty()) {
            Err(Errno::NOENT) => Ok(None),
            Err(Errno::LOOP | Errno::NOTDIR) => {
                bail!("{name} is a link or a file, and not a folder")
            }
            result => Ok(Some(Self(result?))),
        }
    }

    /// Reads a usual file. A link is an error, and a pipe must not make this wait.
    pub fn read(&self, name: &str, most: u64) -> Result<Option<Vec<u8>>> {
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let file = match openat(&self.0, name, flags, Mode::empty()) {
            Err(Errno::NOENT) => return Ok(None),
            Err(Errno::LOOP) => bail!("{name} is a link"),
            file => File::from(file?),
        };
        let data = file.metadata()?;
        ensure!(data.is_file(), "{name} is not a usual file");
        ensure!(data.len() <= most, "{name} is too large");
        let mut content = Vec::new();
        file.take(most).read_to_end(&mut content)?;
        Ok(Some(content))
    }

    /// Writes a new file that everybody can read, as a web server must.
    pub fn write(&self, name: &str, content: &[u8]) -> Result<()> {
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mut file = File::from(openat(&self.0, name, flags, Mode::from_raw_mode(0o644))?);
        Ok(file.write_all(content)?)
    }

    /// Moves a file to another folder, and replaces the one there.
    pub fn move_to(&self, name: &str, folder: &Self, new: &str) -> io::Result<()> {
        Ok(renameat(&self.0, name, &folder.0, new)?)
    }

    /// Removes a file, or returns `false` when there is none.
    pub fn remove(&self, name: &str) -> io::Result<bool> {
        match unlinkat(&self.0, name, AtFlags::empty()) {
            Err(Errno::NOENT) => Ok(false),
            result => Ok(result.map(|()| true)?),
        }
    }

    /// Removes an empty folder, or returns `false` when something is in it.
    pub fn remove_folder(&self, name: &str) -> io::Result<bool> {
        match unlinkat(&self.0, name, AtFlags::REMOVEDIR) {
            Err(Errno::NOTEMPTY | Errno::EXIST) => Ok(false),
            result => Ok(result.map(|()| true)?),
        }
    }

    /// The names of all that is in it. One that is no text is not from this command.
    pub fn names(&self) -> io::Result<Vec<String>> {
        let mut all = Vec::new();
        for entry in Dir::read_from(&self.0)? {
            all.extend(entry?.file_name().to_str().ok().map(str::to_owned));
        }
        Ok(all)
    }
}
