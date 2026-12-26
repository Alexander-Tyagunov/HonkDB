//! Tokens: who can use a server.
//!
//! They are in the file `DB.tokens` and not in the database. Thus a backup has no tokens, and a
//! restore cannot bring back one that was removed. The file has only the SHA-256 of each token. A
//! token has 256 random bits, so nobody can find it from the hash, and a slow hash adds nothing.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{self, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, anyhow, bail};
use aws_lc_rs::digest::{SHA256, digest};
use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use clap::{Subcommand, ValueEnum};
use lobster_core::{Access, Database, Date, StoreError, sync_parent};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::term;

/// It lets a person, and a program that looks for leaked secrets, see what a token is.
const PREFIX: &str = "lob_";
const MAX_NAME: usize = 64;
/// How long a command waits for another one that changes the same file.
const LOCK_TIME: Duration = Duration::from_secs(10);

/// Each role can also do what the earlier ones can.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Query and describe
    Read,
    /// Also change records and add collections
    Write,
    /// Also make backups and read the metrics
    Admin,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Token {
    pub name: String,
    pub role: Role,
    /// A role of the database, which permits only some records. Then `role` is `write`, and a
    /// program that does not know this field refuses the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only: Option<String>,
    pub sha256: String,
    /// The last day, in UTC and as days after 1970-01-01.
    pub last_day: Option<i32>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct TokenFile {
    tokens: Vec<Token>,
}

#[derive(Subcommand)]
pub enum Command {
    /// Make a token and print it one time
    Add {
        #[arg(value_parser = crate::remote::local())]
        db: PathBuf,
        /// Who or what uses it, for example "website". It is the result of `me()` in a role
        name: String,
        /// read, write or admin for the complete database, or a role from `lobster role`
        #[arg(long, default_value = "read")]
        role: String,
        /// It stops after this number of days
        #[arg(long, default_value_t = 90, value_parser = clap::value_parser!(u16).range(1..))]
        days: u16,
        /// It never stops
        #[arg(long, conflicts_with = "days")]
        no_end: bool,
    },
    /// Show the names, the roles and the last days
    List {
        #[arg(value_parser = crate::remote::local())]
        db: PathBuf,
    },
    /// Remove a token. A server that runs refuses it from the next request
    Remove {
        #[arg(value_parser = crate::remote::local())]
        db: PathBuf,
        name: String,
    },
}

pub fn run(command: Command) -> Result<()> {
    let mut out = term::out();
    match command {
        Command::Add { db, name, role, days, no_end } => {
            let days = (!no_end).then_some(days);
            let secret = match Role::from_str(&role, false) {
                Ok(role) => add(&db, &name, role, None, days)?,
                Err(_) => {
                    let found = look_for(&db, &role)?;
                    let secret = add(&db, &name, Role::Write, Some(&role), days)?;
                    eprintln!("{}", found.note(&role));
                    secret
                }
            };
            eprintln!("This is the only time that you see this token:");
            writeln!(out, "{secret}")?;
        }
        Command::List { db } => {
            for token in read::<TokenFile>(&path(&db))?.tokens {
                let end = match token.last_day.map(|day| Date::from_days(day.into())) {
                    None => "no end".into(),
                    Some(Some(day)) => format!("until {day}"),
                    Some(None) => "not valid".into(),
                };
                let role = format!("{:?}", token.role).to_lowercase();
                let role = token.only.unwrap_or(role);
                writeln!(out, "{}  {role}  {end}", token.name)?;
            }
        }
        Command::Remove { db, name } => {
            remove(&db, &name)?;
            writeln!(out, "removed {name}")?;
        }
    }
    Ok(())
}

/// Returns the token. Only its hash stays in the file.
pub fn add(
    db: &Path,
    name: &str,
    role: Role,
    only: Option<&str>,
    days: Option<u16>,
) -> Result<String> {
    // The name is in the log of the server.
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "-_.@+".contains(c);
    if name.is_empty() || name.len() > MAX_NAME || !name.chars().all(is_plain) {
        bail!("a name has 1 to {MAX_NAME} of the characters a-z, A-Z, 0-9 and -_.@+");
    }
    if !db.try_exists()? {
        bail!("there is no database {}", db.display());
    }
    if let Some(role) = only {
        look_for(db, role)?;
    }
    let secret = new_secret()?;
    let token = Token {
        name: name.into(),
        role,
        only: only.map(str::to_owned),
        sha256: hash(&secret),
        last_day: days.map(|days| Date::today().days() + i32::from(days)),
    };
    change(db, |file| {
        if file.tokens.iter().any(|token| token.name == name) {
            bail!("there is a token '{name}' already. Remove it first");
        }
        file.tokens.push(token);
        Ok(())
    })?;
    Ok(secret)
}

/// What a look into the database tells about a role.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Found {
    Works,
    Missing,
    /// This command cannot read the database, with the reason. A damaged file has another reason than
    /// one that a server has open.
    Unknown(String),
}

impl Found {
    /// What the person who makes a token for this role must know.
    fn note(&self, role: &str) -> String {
        match self {
            Self::Works => {
                format!("The token works only while the database has the role '{role}'.")
            }
            Self::Missing => format!(
                "The database has no role '{role}'. The server refuses this token until the role \
                 exists: make it with lobster role."
            ),
            Self::Unknown(reason) => format!(
                "The role '{role}' was not checked, because {reason}. The server refuses this token \
                 until the role exists and works."
            ),
        }
    }
}

/// Looks for a role, and refuses one whose rule does not work. Without a look, the server still refuses
/// each client of such a role.
fn look_for(db: &Path, role: &str) -> Result<Found> {
    let view = match Database::open(db).and_then(|db| db.read()) {
        Ok(view) => view,
        Err(error) => return Ok(Found::Unknown(why_unread(&error))),
    };
    let catalog = view.catalog();
    if let Some(broken) = catalog.broken_roles().iter().find(|broken| broken.name == role) {
        bail!("does not work: {}. Correct it first: lobster role", broken.reason);
    }
    let is_there = catalog.roles.iter().any(|one| one.name == role);
    Ok(if is_there { Found::Works } else { Found::Missing })
}

/// Why this command cannot read the database.
fn why_unread(error: &lobster_core::Error) -> String {
    match error {
        lobster_core::Error::Store(StoreError::Locked) => {
            "another program has the database open".to_owned()
        }
        lobster_core::Error::Store(StoreError::Encrypted) => "the database is encrypted".to_owned(),
        error => format!("the database cannot be read: {error}. Look at it with lobster check"),
    }
}

pub fn new_secret() -> Result<String> {
    Ok(format!("{PREFIX}{}", hex(&random::<32>()?)))
}

/// Adds a second token with the name, the role and the last day of `old`. Both work until
/// [`keep_only`], so a program that stops in the middle locks nobody out.
pub fn add_next(db: &Path, name: &str, old: &str, new: &str) -> Result<()> {
    let old = hash(old);
    change(db, |file| {
        let found = file.tokens.iter().find(|token| token.name == name && token.sha256 == old);
        let next = Token { sha256: hash(new), ..found.context("the token is gone")?.clone() };
        file.tokens.push(next);
        Ok(())
    })
}

/// Tells if a name has more tokens than this one.
pub fn has_others(db: &Path, name: &str, secret: &str) -> Result<bool> {
    let secret = hash(secret);
    let tokens = read::<TokenFile>(&path(db))?.tokens;
    Ok(tokens.iter().any(|token| token.name == name && token.sha256 != secret))
}

/// Removes all other tokens of a name.
pub fn keep_only(db: &Path, name: &str, secret: &str) -> Result<()> {
    let secret = hash(secret);
    change(db, |file| {
        file.tokens.retain(|token| token.name != name || token.sha256 == secret);
        Ok(())
    })
}

/// Removes a token. A server refuses it from the next request.
pub fn remove(db: &Path, name: &str) -> Result<()> {
    if !remove_if_there(db, name)? {
        bail!("there is no token '{name}'");
    }
    Ok(())
}

/// Removes a token, or returns `false` when there is none.
pub fn remove_if_there(db: &Path, name: &str) -> Result<bool> {
    let mut is_there = false;
    change(db, |file| {
        let before = file.tokens.len();
        file.tokens.retain(|token| token.name != name);
        is_there = file.tokens.len() < before;
        Ok(())
    })?;
    Ok(is_there)
}

fn path(db: &Path) -> PathBuf {
    with_suffix(db, ".tokens")
}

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

fn change(db: &Path, change: impl FnOnce(&mut TokenFile) -> Result<()>) -> Result<()> {
    replace(&path(db), change)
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
    // Two commands at the same time would lose one change.
    let _lock = lock(path)?;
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
        let mut file = read(path)?;
        change(&mut file)?;
        out.write_all(&serde_json::to_vec_pretty(&file)?)?;
        out.sync_all()?;
        fs::rename(&new, path)?;
        // After a power cut, a removed token must not come back.
        Ok(sync_parent(path)?)
    })();
    if result.is_err() {
        // This function made the file.
        let _ = fs::remove_file(&new);
    }
    result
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

/// Bytes that nobody can guess.
pub fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| anyhow!("the system has no random numbers"))?;
    Ok(bytes)
}

pub fn hash(secret: &str) -> String {
    hex(digest(&SHA256, secret.as_bytes()).as_ref())
}

/// Two digits for each byte.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

impl Token {
    /// The role that limits this client to some records.
    pub fn access(&self) -> Option<Access> {
        let role = self.only.clone()?;
        Some(Access { role, user: self.name.clone() })
    }
}

/// The tokens of a server that runs. It reads the file again after a change.
pub struct Tokens {
    path: PathBuf,
    loaded: Mutex<Loaded>,
}

/// The time, the size and the number of the file. Each change makes a new file, so the number
/// changes also when the time and the size stay equal.
pub type Stamp = (SystemTime, u64, u64);

pub fn stamp(file: &fs::Metadata) -> io::Result<Stamp> {
    #[cfg(unix)]
    let number = std::os::unix::fs::MetadataExt::ino(file);
    #[cfg(not(unix))]
    let number = 0;
    Ok((file.modified()?, file.len(), number))
}

#[derive(Default)]
struct Loaded {
    stamp: Option<Stamp>,
    by_hash: HashMap<String, Token>,
}

impl Tokens {
    pub fn of(db: &Path) -> Self {
        Self { path: path(db), loaded: Mutex::default() }
    }

    /// Finds a valid token. An error in the file refuses all tokens.
    pub fn find(&self, secret: &str) -> Result<Option<Token>> {
        self.find_hash(&hash(secret))
    }

    /// Says if a token from [`Self::find`] is still valid, with the same rights.
    pub fn has(&self, token: &Token) -> Result<bool> {
        Ok(self.find_hash(&token.sha256)?.as_ref() == Some(token))
    }

    fn find_hash(&self, hash: &str) -> Result<Option<Token>> {
        let mut loaded = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
        let stamp = fs::metadata(&self.path).and_then(|file| stamp(&file)).ok();
        if stamp.is_none() || stamp != loaded.stamp {
            *loaded = Loaded::default();
            let tokens = read::<TokenFile>(&self.path)?.tokens;
            let by_hash = tokens.into_iter().map(|token| (token.sha256.clone(), token)).collect();
            *loaded = Loaded { stamp, by_hash };
        }
        let today = Date::today().days();
        let token = loaded.by_hash.get(hash);
        Ok(token.filter(|token| token.last_day.is_none_or(|day| today <= day)).cloned())
    }

    pub fn is_empty(&self) -> bool {
        read::<TokenFile>(&self.path).is_ok_and(|file| file.tokens.is_empty())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    #[test]
    fn a_token_works_until_its_last_day_or_until_someone_removes_it() {
        let dir = crate::test_dir::TestDir::new("tokens");
        let db = dir.join("a.lobster");
        fs::write(&db, "").unwrap();
        let secret = add(&db, "site", Role::Write, None, Some(1)).unwrap();
        let old = add(&db, "old", Role::Admin, None, Some(1)).unwrap();
        assert!(add(&db, "site", Role::Read, None, None).is_err());
        assert!(add(&db, "a\"b", Role::Read, None, None).is_err());
        assert!(!fs::read_to_string(path(&db)).unwrap().contains(&secret[PREFIX.len()..]));

        change(&db, |file| {
            file.tokens[1].last_day = Some(Date::today().days() - 1);
            Ok(())
        })
        .unwrap();
        let tokens = Tokens::of(&db);
        assert_eq!(tokens.find(&secret).unwrap().unwrap().role, Role::Write);
        assert!(tokens.find(&old).unwrap().is_none());
        assert!(tokens.find("").unwrap().is_none());

        run(Command::Remove { db: db.clone(), name: "site".into() }).unwrap();
        assert!(tokens.find(&secret).unwrap().is_none());
        fs::write(path(&db), "{").unwrap();
        assert!(tokens.find(&secret).is_err());
    }

    #[test]
    fn a_new_token_tells_what_is_known_about_its_role() {
        let dir = crate::test_dir::TestDir::new("token-role");
        let path = dir.join("a.lobster");
        let db = Database::create(&path).unwrap();
        db.change(|writer| {
            let name = lobster_core::Field::new("name", lobster_core::Type::String);
            writer.create_collection("items", vec![name])?;
            let (name, rule) = ("clerk".into(), "read items".into());
            writer.set_roles(vec![lobster_core::Role { name, rule }])
        })
        .unwrap();
        let look = |role: &str| look_for(&path, role).unwrap();
        let open = look("clerk");
        assert!(matches!(open, Found::Unknown(_)));
        assert_eq!(open, look("other"));
        drop(db);
        assert_eq!((look("clerk"), look("other")), (Found::Works, Found::Missing));
        fs::write(&path, "this is no database").unwrap();
        let damaged = look("clerk");

        assert!(Found::Missing.note("other").contains("has no role 'other'"));
        let reasons = [(&open, "another program has"), (&damaged, "lobster check")];
        for (found, reason) in reasons {
            let note = found.note("other");
            assert!(note.contains("was not checked, because"), "{note}");
            assert!(note.contains(reason), "{note}");
            assert_eq!(note.contains("another program"), *found == open, "{note}");
            assert!(!note.contains("encrypted"), "{note}");
        }
        for found in [Found::Missing, open, damaged] {
            let note = found.note("other");
            assert!(note.contains("The server refuses this token until the role exists"), "{note}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn only_a_usual_file_can_be_the_lock_file() {
        use std::os::unix::fs::symlink;

        let dir = crate::test_dir::TestDir::new("lock");
        let db = dir.join("a.lobster");
        fs::write(&db, "").unwrap();
        let place = with_suffix(&path(&db), ".lock");
        let refused = |kind: &str| {
            let start = Instant::now();
            let error = add(&db, "site", Role::Read, None, None).unwrap_err().to_string();
            assert!(error.contains(".tokens.lock is not a usual file"), "{kind}: {error}");
            // It does not wait for the other end of a pipe, and not for the lock.
            assert!(start.elapsed() < LOCK_TIME / 2, "{kind}");
            assert!(!path(&db).exists(), "{kind}");
        };

        let other = dir.join("other");
        fs::write(&other, "text").unwrap();
        symlink(&other, &place).unwrap();
        refused("a link to a file");
        assert_eq!(fs::read_to_string(&other).unwrap(), "text");
        fs::remove_file(&place).unwrap();

        let missing = dir.join("missing");
        symlink(&missing, &place).unwrap();
        refused("a link to nothing");
        assert!(!missing.exists());
        fs::remove_file(&place).unwrap();

        let made = std::process::Command::new("mkfifo").arg(&place).status().unwrap();
        assert!(made.success());
        refused("a pipe");
        // With a reader, the system opens the pipe, and the look at the open file refuses it.
        let reader = rustix::fs::open(
            &place,
            rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::NONBLOCK,
            rustix::fs::Mode::empty(),
        )
        .unwrap();
        refused("a pipe with a reader");
        drop(reader);
        fs::remove_file(&place).unwrap();

        fs::create_dir(&place).unwrap();
        refused("a folder");
        fs::remove_dir(&place).unwrap();

        add(&db, "site", Role::Read, None, None).unwrap();
        assert!(fs::symlink_metadata(&place).unwrap().is_file());
    }

    #[test]
    fn many_changes_at_one_time_are_all_saved_also_after_a_crash() {
        let dir = std::env::temp_dir().join(format!("lobster-lock-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let db = dir.join("a.lobster");
        fs::write(&db, "").unwrap();
        // A program stopped in the middle of a change.
        fs::write(with_suffix(&path(&db), ".new"), "{").unwrap();
        fs::write(with_suffix(&path(&db), ".lock"), "").unwrap();
        std::thread::scope(|scope| {
            for i in 0..16 {
                let db = &db;
                scope.spawn(move || add(db, &format!("n{i}"), Role::Read, None, None).unwrap());
            }
        });
        assert_eq!(read::<TokenFile>(&path(&db)).unwrap().tokens.len(), 16);
        assert!(!with_suffix(&path(&db), ".new").exists());
        fs::remove_dir_all(&dir).unwrap();
    }
}
