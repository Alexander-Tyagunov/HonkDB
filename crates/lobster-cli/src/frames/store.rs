//! A private folder with the definitions of an owner and their tokens. The names of the files are
//! `ID.END`.

use std::fmt;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use zeroize::Zeroizing;

use super::definition::is_hex;
use crate::token::{hex, private, random};
use crate::web::accounts::open_own;
use crate::web::identity::check_owner;

/// More bytes are not a definition or a token.
const MOST_BYTES: u64 = 128 << 10;

/// The name of a frame or of a chart: 128 random bits. It has only the digits of a number, so it
/// can be a part of a file name.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id(String);

impl Id {
    pub fn new() -> Result<Self> {
        Ok(Self(hex(&random::<16>()?)))
    }

    pub fn read(text: &str) -> Option<Self> {
        is_hex(text, 32).then(|| Self(text.to_owned()))
    }
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The folder.
#[derive(Clone)]
pub struct Store(PathBuf);

impl Store {
    /// Makes the folder when it is not there.
    pub fn open(path: &Path) -> Result<Self> {
        use std::os::unix::fs::DirBuilderExt;
        let path = std::path::absolute(path)?;
        let made = fs::DirBuilder::new().recursive(true).mode(0o700).create(&path);
        made.with_context(|| format!("cannot make the folder {}", path.display()))?;
        let store = Self(path);
        store.check()?;
        Ok(store)
    }

    /// Takes a folder that is there, and makes none.
    pub fn existing(path: &Path) -> Result<Self> {
        let store = Self(std::path::absolute(path)?);
        store.check()?;
        Ok(store)
    }

    /// Only the owner can use the folder, and it is not a link.
    pub fn check(&self) -> Result<()> {
        let data = fs::symlink_metadata(&self.0);
        let data = data.with_context(|| format!("cannot read {}", self.0.display()))?;
        check_owner(&self.0, &data, &[rustix::process::geteuid().as_raw()], 0o077)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn file(&self, id: &Id, end: &str) -> PathBuf {
        self.0.join(format!("{id}.{end}"))
    }

    /// The names of all files with this end.
    pub fn all(&self, end: &str) -> Result<Vec<Id>> {
        self.check()?;
        let mut all = Vec::new();
        for entry in fs::read_dir(&self.0)? {
            let name = entry?.file_name();
            let id = name.to_str().and_then(|name| name.strip_suffix(end)?.strip_suffix('.'));
            all.extend(id.and_then(Id::read));
        }
        all.sort();
        Ok(all)
    }
}

/// Reads a token from a private file, without the end of its line.
pub fn token_text(path: &Path) -> Result<Zeroizing<String>> {
    let text = read_own(path)?.with_context(|| format!("there is no file {}", path.display()))?;
    Ok(Zeroizing::new(text.trim().to_owned()))
}

pub fn read_own(path: &Path) -> Result<Option<Zeroizing<String>>> {
    let Some(file) = open_own(path)? else { return Ok(None) };
    let mut text = Zeroizing::new(String::new());
    let size = file.take(MOST_BYTES + 1).read_to_string(&mut text);
    let size = size.with_context(|| format!("cannot read {}", path.display()))?;
    if size as u64 > MOST_BYTES {
        bail!("{} is too large", path.display());
    }
    Ok(Some(text))
}

pub fn write_new(path: &Path, text: &str) -> Result<()> {
    let file = private().create_new(true).open(path);
    let mut file = file.with_context(|| format!("cannot make {}", path.display()))?;
    file.write_all(text.as_bytes())?;
    file.write_all(b"\n")?;
    Ok(file.sync_all()?)
}

pub fn remove_if_there(path: &Path) -> Result<bool> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error).with_context(|| format!("cannot remove {}", path.display())),
    }
}
