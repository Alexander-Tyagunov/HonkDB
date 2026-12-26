//! The accounts of people, in the file `DB.web-accounts`.
//!
//! Each account has its own token for `lobster serve`, so the engine limits each person, and the
//! history shows the name. The token is encrypted with a key from the password. The file thus has no
//! token and no password that somebody can use at once. A wrong password is a key that opens nothing.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use anyhow::{Context, Result, anyhow, bail};
use aws_lc_rs::aead::{AES_256_GCM, Aad, Nonce, RandomizedNonceKey};
use clap::Subcommand;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::password::{self, Work};
use super::secret::ServerToken;
use crate::token::{self, Role, Stamp, hex, random};

const FORMAT: u32 = 1;

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Account {
    pub name: String,
    /// Changes with each password. A session of an earlier version is not valid any more.
    pub version: String,
    work: Work,
    salt: String,
    nonce: String,
    /// The token for the server.
    sealed: String,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct AccountFile {
    format: u32,
    /// Signs the cookies of known browsers, see [`super::throttle`].
    browser_key: String,
    accounts: Vec<Account>,
}

#[derive(Subcommand)]
pub enum Command {
    /// Make an account and its token for the server. It asks for the password
    Add {
        #[arg(value_parser = crate::remote::local())]
        db: PathBuf,
        /// The name for the sign-in. The history shows it
        name: String,
        /// read or write for the complete database, or a role from `lobster role`
        #[arg(long, default_value = "read")]
        role: String,
        /// The account stops after this number of days
        #[arg(long, default_value_t = 365, value_parser = clap::value_parser!(u16).range(1..))]
        days: u16,
        /// Read the password from this file, or from - for the standard input
        #[arg(long)]
        from: Option<PathBuf>,
    },
    /// Show the names
    List {
        #[arg(value_parser = crate::remote::local())]
        db: PathBuf,
    },
    /// Remove an account and its token. All its sessions end
    Remove {
        #[arg(value_parser = crate::remote::local())]
        db: PathBuf,
        name: String,
    },
}

pub fn run(command: Command) -> Result<()> {
    super::user::check_start()?;
    let mut out = io::stdout();
    match command {
        Command::Add { db, name, role, days, from } => {
            let password = match from {
                Some(file) => read_password(&file)?,
                None => super::prompt::new_password()?,
            };
            add(&db, &name, &role, days, &password)?;
            writeln!(out, "{name} can sign in now")?;
        }
        Command::List { db } => {
            for account in read(&path(&db))?.accounts {
                writeln!(out, "{}", account.name)?;
            }
        }
        Command::Remove { db, name } => {
            let name = remove(&db, &name)?;
            writeln!(out, "removed {name}")?;
        }
    }
    Ok(())
}

/// Makes a token and an account. Nobody sees the token.
pub fn add(db: &Path, name: &str, role: &str, days: u16, password: &str) -> Result<()> {
    let name = plain(name);
    password::check(&name, password)?;
    let (role, only) = match role {
        "read" => (Role::Read, None),
        "write" => (Role::Write, None),
        "admin" => {
            bail!("an account for the web cannot be admin. Use write, and the lobster command")
        }
        other => (Role::Write, Some(other)),
    };
    let path = path(db);
    if read(&path)?.accounts.iter().any(|account| account.name == name) {
        bail!("there is an account '{name}' already. Remove it first");
    }
    let secret = Zeroizing::new(token::add(db, &name, role, only, Some(days))?);
    let saved = Account::seal(&name, &secret, password).and_then(|account| {
        token::replace_with(&path, read, |file| {
            if file.browser_key.is_empty() {
                file.browser_key = hex(&random::<32>()?);
            }
            file.format = FORMAT;
            file.accounts.push(account);
            Ok(())
        })
    });
    if saved.is_err() {
        // This function made the token, and nobody can use it.
        let _ = token::remove(db, &name);
    }
    saved
}

/// Removes an account and its token. The token goes first, because only a token gives data. When the
/// second step fails, the account is still in the list, and the same command does the rest.
pub fn remove(db: &Path, name: &str) -> Result<String> {
    let name = plain(name);
    // The lock of the file holds during both steps, so no change of the password makes a new token
    // between them.
    token::replace_with(&path(db), read, |file| {
        let before = file.accounts.len();
        file.accounts.retain(|account| account.name != name);
        if file.accounts.len() == before {
            bail!("there is no account '{name}'");
        }
        token::remove_if_there(db, &name)?;
        Ok(())
    })?;
    Ok(name)
}

/// Two names that differ only in upper and lower case would confuse people.
pub fn plain(name: &str) -> String {
    name.trim().to_ascii_lowercase()
}

fn path(db: &Path) -> PathBuf {
    token::with_suffix(db, ".web-accounts")
}

fn read_password(file: &Path) -> Result<Zeroizing<String>> {
    let mut text = Zeroizing::new(String::with_capacity(4096));
    let read = if file == Path::new("-") {
        io::stdin().lock().take(4096).read_to_string(&mut text)
    } else {
        fs::File::open(file).and_then(|file| file.take(4096).read_to_string(&mut text))
    };
    read.with_context(|| format!("cannot read the password from {}", file.display()))?;
    Ok(Zeroizing::new(text.trim_end_matches(['\r', '\n']).to_owned()))
}

impl Account {
    fn seal(name: &str, secret: &str, password: &str) -> Result<Self> {
        let (version, salt, work) = (hex(&random::<16>()?), random::<16>()?, Work::new());
        let key = work.key(&salt, password)?;
        let mut sealed = Zeroizing::new(secret.as_bytes().to_vec());
        let nonce = aead(&key)?
            .seal_in_place_append_tag(Aad::from(bound(name, &version)), &mut *sealed)
            .map_err(|_| anyhow!("the token cannot be encrypted"))?;
        Ok(Self {
            name: name.into(),
            version,
            work,
            salt: hex(&salt),
            nonce: hex(nonce.as_ref()),
            sealed: hex(&sealed),
        })
    }

    /// Returns `None` for a wrong password.
    fn open(&self, password: &str) -> Result<Option<ServerToken>> {
        let parts = (unhex(&self.salt), unhex(&self.nonce), unhex(&self.sealed));
        let (Some(salt), Some(nonce), Some(sealed)) = parts else {
            bail!("the account '{}' is damaged", self.name);
        };
        let nonce: [u8; 12] =
            nonce.try_into().map_err(|_| anyhow!("the account '{}' is damaged", self.name))?;
        let key = self.work.key(&salt, password)?;
        let mut sealed = Zeroizing::new(sealed);
        let aad = Aad::from(bound(&self.name, &self.version));
        let opened = aead(&key)?.open_in_place(Nonce::from(&nonce), aad, &mut sealed);
        let Ok(opened) = opened else { return Ok(None) };
        let text = Zeroizing::new(String::from_utf8_lossy(opened).into_owned());
        Ok(ServerToken::new(text))
    }

    /// For a name that nobody has. It needs the same work as a real one, and opens for nobody.
    fn nobody() -> Self {
        Self {
            name: String::new(),
            version: String::new(),
            work: Work::new(),
            salt: "00".repeat(16),
            nonce: "00".repeat(12),
            sealed: "00".repeat(84),
        }
    }
}

/// The parts of the account that nobody can exchange: a token of one name does not open for
/// another one.
fn bound(name: &str, version: &str) -> Vec<u8> {
    format!("lobster web account\0{FORMAT}\0{name}\0{version}").into_bytes()
}

fn aead(key: &[u8; 32]) -> Result<RandomizedNonceKey> {
    RandomizedNonceKey::new(&AES_256_GCM, key).map_err(|_| anyhow!("the key cannot be used"))
}

pub fn unhex(text: &str) -> Option<Vec<u8>> {
    let digits = text.as_bytes();
    if !digits.len().is_multiple_of(2) || !digits.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let pairs = digits.chunks(2).map(|pair| std::str::from_utf8(pair).ok());
    pairs.map(|pair| u8::from_str_radix(pair?, 16).ok()).collect()
}

fn read(path: &Path) -> Result<AccountFile> {
    parse(path, open_own(path)?)
}

/// A file that is not there has no accounts.
fn parse(path: &Path, file: Option<fs::File>) -> Result<AccountFile> {
    let Some(mut file) = file else { return Ok(AccountFile::default()) };
    let mut text = Vec::new();
    file.read_to_end(&mut text).with_context(|| format!("cannot read {}", path.display()))?;
    serde_json::from_slice(&text).with_context(|| format!("{} has a wrong content", path.display()))
}

/// Opens a file, or returns `None` when there is none. It must be a usual file and not a link. The
/// look is at the open file, so nobody can exchange it after the look.
pub fn open_usual(path: &Path) -> Result<Option<fs::File>> {
    let mut options = fs::OpenOptions::new();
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

/// The accounts of a web server that runs.
pub struct Accounts {
    /// `None` for an account that is only in the memory.
    files: Option<Files>,
    loaded: Mutex<Loaded>,
}

/// It reads the file of the accounts again after a change.
struct Files {
    db: PathBuf,
    path: PathBuf,
}

#[derive(Default)]
struct Loaded {
    stamp: Option<Stamp>,
    browser_key: Vec<u8>,
    by_name: HashMap<String, Account>,
}

impl Accounts {
    pub fn of(db: &Path) -> Self {
        let files = Files { db: db.into(), path: path(db) };
        Self { files: Some(files), loaded: Mutex::default() }
    }

    /// One account for the time of this process. No file has the token, also not encrypted.
    #[cfg(any(unix, test))]
    pub fn held(name: &str, token: &ServerToken, password: &str) -> Result<Self> {
        let account = Account::seal(name, token.expose(), password)?;
        let loaded = Loaded {
            stamp: None,
            browser_key: random::<32>()?.to_vec(),
            by_name: HashMap::from([(name.to_owned(), account)]),
        };
        Ok(Self { files: None, loaded: Mutex::new(loaded) })
    }

    /// Refuses a file that other users of the computer can use, or one with an error.
    pub fn check(&self) -> Result<usize> {
        self.with(|loaded| loaded.by_name.len())
    }

    fn with<T>(&self, look: impl FnOnce(&Loaded) -> T) -> Result<T> {
        let mut loaded = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(Files { path, .. }) = &self.files else { return Ok(look(&loaded)) };
        let opened = open_own(path);
        let stamp = match &opened {
            Ok(Some(file)) => token::stamp(&file.metadata()?).ok(),
            _ => None,
        };
        if stamp.is_none() || stamp != loaded.stamp {
            // An error in the file refuses all accounts.
            *loaded = Loaded::default();
            let file = parse(path, opened?)?;
            if file.format > FORMAT {
                bail!("{} is from a newer version", path.display());
            }
            let browser_key = unhex(&file.browser_key).context("the browser key is damaged")?;
            let by_name = file.accounts.into_iter().map(|a| (a.name.clone(), a)).collect();
            *loaded = Loaded { stamp, browser_key, by_name };
        }
        Ok(look(&loaded))
    }

    /// The version of an account, or `None` when it is gone.
    pub fn version(&self, name: &str) -> Result<Option<String>> {
        self.with(|loaded| loaded.by_name.get(name).map(|account| account.version.clone()))
    }

    pub fn browser_key(&self) -> Result<Vec<u8>> {
        self.with(|loaded| loaded.browser_key.clone())
    }

    /// Returns the version and the token, or `None` for a wrong name or password. Both take the
    /// same time.
    pub fn open(&self, name: &str, password: &str) -> Result<Option<(String, ServerToken)>> {
        let account = self.with(|loaded| loaded.by_name.get(name).cloned())?;
        let is_known = account.is_some();
        let account = account.unwrap_or_else(Account::nobody);
        let token = account.open(password)?;
        Ok(token.filter(|_| is_known).map(|token| (account.version, token)))
    }

    /// Gives the account a new password and a new token for the server. An old copy of the file is
    /// then useless. A stop in the middle leaves the old or the new password, and never none:
    ///
    /// 1. The new token comes beside the old one.
    /// 2. The file of the accounts changes in one step, with the new token.
    /// 3. The old token goes away. If this fails, the next sign-in does it, see [`Self::tidy`].
    ///
    /// The lock of the file holds during 1 and 2, so nobody removes the new token between them.
    pub fn change_password(&self, name: &str, old: &str, new: &str) -> Result<Change> {
        let Some(Files { db, path }) = &self.files else { return Ok(Change::Fixed) };
        let Some((version, token)) = self.open(name, old)? else { return Ok(Change::Wrong) };
        let secret = Zeroizing::new(token::new_secret()?);
        let account = Account::seal(name, &secret, new)?;
        token::replace_with(path, read, |file| {
            let place = file.accounts.iter_mut().find(|a| a.name == name && a.version == version);
            // Another command changed or removed the account in the meantime.
            let place = place.context("the account changed, try again")?;
            token::add_next(db, name, token.expose(), &secret)?;
            *place = account;
            Ok(())
        })?;
        Ok(match token::keep_only(db, name, &secret) {
            Ok(()) => Change::Done,
            Err(error) => Change::OldTokenStays(error),
        })
    }

    /// Removes tokens that a stopped change of the password left.
    pub fn tidy(&self, name: &str, version: &str, token: &ServerToken) -> Result<()> {
        let Some(Files { db, path }) = &self.files else { return Ok(()) };
        if !token::has_others(db, name, token.expose())? {
            return Ok(());
        }
        token::replace_with(path, read, |file| {
            let is_current = |account: &Account| account.name == name && account.version == version;
            if !file.accounts.iter().any(is_current) {
                bail!("the account changed");
            }
            token::keep_only(db, name, token.expose())
        })
    }
}

/// What a change of the password did.
#[derive(Debug)]
pub enum Change {
    /// The old password is not correct.
    Wrong,
    /// The account is only in the memory, and ends with this process.
    Fixed,
    Done,
    /// The new password is saved, but the server still accepts the old token.
    OldTokenStays(anyhow::Error),
}
