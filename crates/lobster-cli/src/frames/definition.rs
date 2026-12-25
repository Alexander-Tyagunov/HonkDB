//! The published frames: private files in one folder, and never in the database.
//!
//! `ID.frame` has the definition, `ID.token` the token for the database server, and `ID.key` a new
//! key until the owner moves it to the website. The program for frames reads the definition again for
//! each request, so a stop works at once and also while the program is down.

use std::fmt;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use lobster_core::{Date, sync_parent};
use lobster_plot::LinkNames;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::prepared::{Prepared, Shows};
use super::website;
use crate::token::{hash, hex, lock, private, random, replace_with};
use crate::web::accounts::open_own;
use crate::web::identity::check_owner;
use crate::web::secret::ServerToken;

const FORMAT: u32 = 1;
/// More bytes are not a definition or a token.
const MOST_BYTES: u64 = 128 << 10;
/// Each frame can have a result in the memory.
pub const MOST_FRAMES: usize = 100;

const FRAME: &str = "frame";
const TOKEN: &str = "token";
const KEY: &str = "key";
/// A token before it takes the place of the old one.
const NEXT_TOKEN: &str = "token.new";

/// The start of a secret shows what it is, also to a program that looks for leaked secrets.
pub const KEY_START: &str = "lfk_";
pub const PASS_START: &str = "lfp_";
pub const SESSION_START: &str = "lfs_";

/// A new secret with 256 random bits.
pub fn new_secret(start: &str) -> Result<Zeroizing<String>> {
    Ok(Zeroizing::new(format!("{start}{}", hex(&random::<32>()?))))
}

/// The hash of a secret, or `None` when the text does not have its form.
pub fn hash_of(start: &str, text: &str) -> Option<String> {
    is_hex(text.strip_prefix(start)?, 64).then(|| hash(text))
}

fn is_hex(text: &str, length: usize) -> bool {
    text.len() == length && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The name of a frame in its address: 128 random bits. It has only the digits of a number, so it
/// can be a part of a file name.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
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

/// What the owner published.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    format: u32,
    /// Each change makes a new version. A pass, a session and a result belong to one version.
    pub version: u64,
    pub title: String,
    pub shows: Shows,
    /// The fields that name linked records, from the schema at the time of the command.
    pub names: LinkNames,
    /// The origin of the website, see [`website::origin`].
    pub website: String,
    pub refresh_minutes: u32,
    pub is_rounded: bool,
    /// The last day of the token, in UTC and as days after 1970-01-01.
    pub last_day: i32,
    /// The folder with the socket of `lobster serve`.
    pub socket: PathBuf,
    /// The role of the token.
    pub database_role: String,
    pub key_sha256: String,
}

/// How a frame reaches the database.
#[derive(Clone, Debug)]
pub struct Access {
    pub socket: PathBuf,
    pub database_role: String,
    pub last_day: i32,
}

impl Definition {
    /// The first version. Its key comes with [`Folder::add`].
    pub fn new(prepared: Prepared, names: LinkNames, access: Access) -> Self {
        let Prepared { title, shows, website, refresh_minutes, is_rounded } = prepared;
        let Access { socket, database_role, last_day } = access;
        Self {
            format: FORMAT,
            version: 1,
            title,
            shows,
            names,
            website,
            refresh_minutes,
            is_rounded,
            last_day,
            socket,
            database_role,
            key_sha256: String::new(),
        }
    }

    /// The last day is a part of the time of a frame, in UTC.
    pub fn is_live(&self) -> bool {
        Date::today().days() <= self.last_day
    }

    fn check(&self) -> Result<()> {
        ensure!(self.format == FORMAT, "it needs another version of this program");
        ensure!(website::origin(&self.website)? == self.website, "its website has another form");
        Ok(())
    }
}

/// The folder with all frames.
#[derive(Clone)]
pub struct Folder(PathBuf);

impl Folder {
    /// Makes the folder when it is not there.
    pub fn open(path: &Path) -> Result<Self> {
        use std::os::unix::fs::DirBuilderExt;
        let path = std::path::absolute(path)?;
        let made = fs::DirBuilder::new().recursive(true).mode(0o700).create(&path);
        made.with_context(|| format!("cannot make the folder {}", path.display()))?;
        let folder = Self(path);
        folder.check()?;
        Ok(folder)
    }

    /// Takes a folder that is there, and makes none.
    pub fn existing(path: &Path) -> Result<Self> {
        let folder = Self(std::path::absolute(path)?);
        folder.check()?;
        Ok(folder)
    }

    /// Only the owner can use the folder, and it is not a link.
    fn check(&self) -> Result<()> {
        let data = fs::symlink_metadata(&self.0);
        let data = data.with_context(|| format!("cannot read {}", self.0.display()))?;
        check_owner(&self.0, &data, &[rustix::process::geteuid().as_raw()], 0o077)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    fn file(&self, id: &Id, end: &str) -> PathBuf {
        self.0.join(format!("{id}.{end}"))
    }

    /// One command at a time. The lock is for the whole folder, so a frame can lose all its files.
    fn lock(&self) -> Result<fs::File> {
        lock(&self.0.join("frames"))
    }

    /// The names of all frames.
    pub fn all(&self) -> Result<Vec<Id>> {
        self.check()?;
        let mut all = Vec::new();
        for entry in fs::read_dir(&self.0)? {
            let name = entry?.file_name();
            let id = name.to_str().and_then(|name| name.strip_suffix(".frame"));
            all.extend(id.and_then(Id::read));
        }
        all.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(all)
    }

    /// Reads a definition, or returns `None` when there is no such frame. An error means that nobody
    /// knows what the owner wants, so the frame must show nothing.
    pub fn find(&self, id: &Id) -> Result<Option<Definition>> {
        self.check()?;
        let path = self.file(id, FRAME);
        let Some(text) = read_own(&path)? else { return Ok(None) };
        let definition: Definition = serde_json::from_str(&text)
            .with_context(|| format!("{} has a wrong content", path.display()))?;
        definition.check().with_context(|| format!("cannot use {}", path.display()))?;
        Ok(Some(definition))
    }

    /// The same, but a frame after its last day is not there.
    pub fn live(&self, id: &Id) -> Result<Option<Definition>> {
        Ok(self.find(id)?.filter(Definition::is_live))
    }

    /// The file with the token, for a change that keeps it.
    pub fn token_path(&self, id: &Id) -> PathBuf {
        self.file(id, TOKEN)
    }

    /// The token of a frame for the database server.
    pub fn token(&self, id: &Id) -> Result<ServerToken> {
        self.check()?;
        let text = token_text(&self.file(id, TOKEN))?;
        ServerToken::new(text).context("the file has no token")
    }

    /// Publishes a frame. Returns its name and the new file with its key.
    pub fn add(&self, mut definition: Definition, token: &str) -> Result<(Id, PathBuf)> {
        self.check()?;
        let _lock = self.lock()?;
        ensure!(self.all()?.len() < MOST_FRAMES, "there are {MOST_FRAMES} frames. Stop one first");
        let (id, secret) = (Id::new()?, new_secret(KEY_START)?);
        definition.key_sha256 = hash(&secret);
        let key = self.file(&id, KEY);
        let write = || {
            write_new(&self.file(&id, TOKEN), token)?;
            write_new(&key, &secret)?;
            // The frame works from this moment, so its definition is the last file.
            replace_with(&self.file(&id, FRAME), |_| Ok(definition), |_| Ok(()))
        };
        match write() {
            Ok(()) => Ok((id, key)),
            Err(error) => {
                self.remove(&id)?;
                Err(error)
            }
        }
    }

    /// Changes a definition in one step. The caller has the lock.
    fn edit(&self, id: &Id, change: impl FnOnce(&mut Definition)) -> Result<()> {
        let read = |_: &Path| self.find(id)?.with_context(|| format!("there is no frame {id}"));
        replace_with(&self.file(id, FRAME), read, |definition| {
            change(definition);
            Ok(())
        })
    }

    /// Replaces what a frame shows. All passes, sessions and results of the earlier version end.
    pub fn change(&self, id: &Id, new: Definition, token: &str) -> Result<()> {
        self.check()?;
        let _lock = self.lock()?;
        ensure!(self.find(id)?.is_some(), "there is no frame {id}");
        // Between the two steps, the token and the definition can have different roles or last days.
        // Then the frame shows nothing.
        let (path, next) = (self.file(id, TOKEN), self.file(id, NEXT_TOKEN));
        remove_if_there(&next)?;
        write_new(&next, token)?;
        fs::rename(&next, &path)?;
        sync_parent(&path)?;
        self.edit(id, |old| {
            let key_sha256 = std::mem::take(&mut old.key_sha256);
            *old = Definition { version: old.version + 1, key_sha256, ..new };
        })
    }

    /// Makes a new key, and returns its file. The old key and its unused passes end at once.
    pub fn replace_key(&self, id: &Id, ends_sessions: bool) -> Result<PathBuf> {
        self.check()?;
        let _lock = self.lock()?;
        ensure!(self.find(id)?.is_some(), "there is no frame {id}");
        let (path, secret) = (self.file(id, KEY), new_secret(KEY_START)?);
        // It has the old key, if the owner did not move it.
        remove_if_there(&path)?;
        write_new(&path, &secret)?;
        self.edit(id, |definition| {
            definition.key_sha256 = hash(&secret);
            definition.version += u64::from(ends_sessions);
        })?;
        Ok(path)
    }

    /// Stops a frame for ever. It works also when somebody changed the rights of the folder.
    pub fn stop(&self, id: &Id) -> Result<()> {
        let _lock = self.lock()?;
        ensure!(self.remove(id)?, "there is no frame {id}");
        Ok(())
    }

    /// Removes all files of a frame, and tells if there was one.
    fn remove(&self, id: &Id) -> Result<bool> {
        let definition = self.file(id, FRAME);
        // Without its definition, the frame is stopped, also when a later step fails.
        let mut was_there = remove_if_there(&definition)?;
        sync_parent(&definition)?;
        for end in [TOKEN, KEY, NEXT_TOKEN, "frame.new", "frame.lock"] {
            was_there |= remove_if_there(&self.file(id, end))?;
        }
        sync_parent(&definition)?;
        Ok(was_there)
    }
}

/// Reads a token from a private file, without the end of its line.
pub fn token_text(path: &Path) -> Result<Zeroizing<String>> {
    let text = read_own(path)?.with_context(|| format!("there is no file {}", path.display()))?;
    Ok(Zeroizing::new(text.trim().to_owned()))
}

fn read_own(path: &Path) -> Result<Option<Zeroizing<String>>> {
    let Some(file) = open_own(path)? else { return Ok(None) };
    let mut text = Zeroizing::new(String::new());
    let size = file.take(MOST_BYTES + 1).read_to_string(&mut text);
    let size = size.with_context(|| format!("cannot read {}", path.display()))?;
    if size as u64 > MOST_BYTES {
        bail!("{} is too large", path.display());
    }
    Ok(Some(text))
}

fn write_new(path: &Path, text: &str) -> Result<()> {
    let file = private().create_new(true).open(path);
    let mut file = file.with_context(|| format!("cannot make {}", path.display()))?;
    file.write_all(text.as_bytes())?;
    file.write_all(b"\n")?;
    Ok(file.sync_all()?)
}

fn remove_if_there(path: &Path) -> Result<bool> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error).with_context(|| format!("cannot remove {}", path.display())),
    }
}
