//! The same as `folder.rs` for Windows, which opens no file from the folder around it.
//!
//! Each step looks if the name is a link, and then uses the path. So a program that can change the folder
//! at the same moment could lead a step to another place. The folder must belong to people whom the
//! person trusts, and `docs/website.md` says so.

use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Result, bail, ensure};
use honk_views::files::put;

/// The file that keeps other commands out. The system removes it together with the last handle.
const LOCK: &str = ".honk-lock";
/// `GENERIC_READ`, `GENERIC_WRITE` and `DELETE`.
const ACCESS: u32 = 0xC001_0000;
const DELETE_ON_CLOSE: u32 = 0x0400_0000;
/// `FILE_FLAG_OPEN_REPARSE_POINT`: opens a link itself, and not what it leads to.
const NO_FOLLOW: u32 = 0x0020_0000;
/// `ERROR_ACCESS_DENIED` while the file goes away, and `ERROR_SHARING_VIOLATION`.
const IN_USE: [i32; 2] = [5, 32];

pub struct Folder {
    path: PathBuf,
    lock: Arc<File>,
}

impl Folder {
    /// Opens a folder that the person typed, so its path can go through a link. Nothing below it can.
    /// `None` when another command has it.
    pub fn open(path: &Path) -> io::Result<Option<Self>> {
        // Also for a path that is longer than 260 characters.
        let path = fs::canonicalize(path)?;
        if !path.is_dir() {
            return Err(ErrorKind::NotADirectory.into());
        }
        let mut lock = OpenOptions::new();
        lock.write(true).create(true).truncate(false).access_mode(ACCESS).share_mode(0);
        lock.custom_flags(DELETE_ON_CLOSE | NO_FOLLOW);
        let place = path.join(LOCK);
        match lock.open(&place) {
            Ok(lock) => Ok(Some(Self { path, lock: Arc::new(lock) })),
            Err(error)
                if error.raw_os_error().is_some_and(|code| IN_USE.contains(&code))
                    && place.exists() =>
            {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    pub fn again(&self) -> io::Result<Self> {
        Ok(Self { path: self.path.clone(), lock: Arc::clone(&self.lock) })
    }

    fn at(&self, name: &str) -> io::Result<PathBuf> {
        if is_device(name) {
            let text = format!("Windows cannot have a file with the name {name}");
            return Err(io::Error::new(ErrorKind::InvalidFilename, text));
        }
        Ok(self.path.join(name))
    }

    pub fn inner(&self, name: &str, make: bool) -> Result<Option<Self>> {
        let path = self.at(name)?;
        if make {
            match fs::create_dir(&path) {
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                result => result?,
            }
        }
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
            Ok(data) if data.is_dir() => Ok(Some(Self { path, lock: Arc::clone(&self.lock) })),
            Ok(_) => bail!("{name} is a link or a file, and not a folder"),
        }
    }

    pub fn read(&self, name: &str, most: u64) -> Result<Option<Vec<u8>>> {
        let mut options = OpenOptions::new();
        options.read(true).custom_flags(NO_FOLLOW);
        let file = match options.open(self.at(name)?) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            file => file?,
        };
        let data = file.metadata()?;
        ensure!(!data.is_symlink(), "{name} is a link");
        ensure!(data.is_file(), "{name} is not a usual file");
        ensure!(data.len() <= most, "{name} is too large");
        let mut content = Vec::new();
        file.take(most).read_to_end(&mut content)?;
        Ok(Some(content))
    }

    pub fn write(&self, name: &str, content: &[u8]) -> Result<()> {
        let mut file = OpenOptions::new().write(true).create_new(true).open(self.at(name)?)?;
        Ok(file.write_all(content)?)
    }

    pub fn move_to(&self, name: &str, folder: &Self, new: &str) -> io::Result<()> {
        put(&self.at(name)?, &folder.at(new)?)
    }

    pub fn remove(&self, name: &str) -> io::Result<bool> {
        match fs::remove_file(self.at(name)?) {
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
            result => result.map(|()| true),
        }
    }

    pub fn remove_folder(&self, name: &str) -> io::Result<bool> {
        match fs::remove_dir(self.at(name)?) {
            Err(error) if error.kind() == ErrorKind::DirectoryNotEmpty => Ok(false),
            result => result.map(|()| true),
        }
    }

    pub fn names(&self) -> io::Result<Vec<String>> {
        let mut all = Vec::new();
        for entry in fs::read_dir(&self.path)? {
            all.extend(entry?.file_name().to_str().map(str::to_owned));
        }
        Ok(all)
    }
}

/// Some versions of Windows open a device for these names, also with an ending.
fn is_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().to_ascii_lowercase();
    let has_number = |start: &str| {
        let rest = stem.strip_prefix(start);
        rest.is_some_and(|rest| rest.len() == 1 && rest.bytes().all(|b| b.is_ascii_digit()))
    };
    matches!(stem.as_str(), "con" | "prn" | "aux" | "nul") || has_number("com") || has_number("lpt")
}
