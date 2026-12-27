//! Encryption of the database file. See `docs/encryption.md`.
//!
//! All cryptography is from libraries: AES-256-GCM-SIV and random numbers from `aws-lc-rs`, and
//! Argon2id from `argon2`. This file only decides what is encrypted with which key, and where the
//! result is in the file.
//!
//! The file starts with two copies of an envelope, which has the data key, encrypted with the key of
//! the owner. Page `n` of the engine is page `n + 2` of the file.

use std::path::Path;
use std::sync::Arc;
use std::{fmt, fs, io};

use argon2::{Algorithm, Argon2, Block, Params, Version};
use aws_lc_rs::aead::{AES_256_GCM_SIV, Aad, Nonce, RandomizedNonceKey};
use aws_lc_rs::rand;
use lobster_store::{
    Error as StoreError, PAGE_SIZE, Storage, check_plain, envelope, read_envelope,
};
use zeroize::Zeroizing;

use crate::{InputError, Result};

const KEY: usize = 32;
const NONCE: usize = 12;
const TAG: usize = 16;
/// The end of each page: first the tag, then the nonce.
const RESERVED: usize = TAG + NONCE;
const TEXT: usize = PAGE_SIZE - RESERVED;
/// The two envelopes.
const FIRST: u64 = 2 * PAGE_SIZE as u64;

/// Argon2id as RFC 9106 recommends it when 2 GiB of memory are too much.
const MEMORY_KIB: u32 = 64 << 10;
const PASSES: u32 = 3;
const LANES: u32 = 4;
/// A person can make a file with any numbers, which must not take all memory or hours.
const MAX_MEMORY_KIB: u32 = 256 << 10;
const MAX_PASSES: u32 = 16;
const MAX_LANES: u32 = 16;

/// A person who has the file can try passwords without a limit, so a new one must be long.
const MIN_PASSWORD: usize = 15;
const MAX_PASSWORD: usize = 1024;

/// What opens an encrypted database. The memory is cleared at the end.
#[derive(Clone)]
pub enum Secret {
    /// A password that a person knows.
    Password(Zeroizing<String>),
    /// 32 random bytes from a file.
    Key(Zeroizing<[u8; KEY]>),
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret")
    }
}

impl Secret {
    /// Takes the password of an existing database.
    pub fn password(text: &str) -> Self {
        Self::Password(Zeroizing::new(text.to_owned()))
    }

    /// Takes a password for a new database. It is an error when the password is short.
    pub fn new_password(text: &str) -> Result<Self> {
        if text.chars().count() < MIN_PASSWORD {
            let what = format!("the password has less than {MIN_PASSWORD} characters");
            let hint = "four or more words that do not belong together make a good password";
            return Err(InputError::new(what).hint(hint).into());
        }
        if text.len() > MAX_PASSWORD {
            return Err(InputError::new("the password is too long").into());
        }
        Ok(Self::password(text))
    }

    /// Reads a key file from [`Self::write_new_key`].
    pub fn read_key(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let wrong = || InputError::new(format!("{} is not a key file", path.display()));
        // A wrong path can be a large file.
        if fs::metadata(path).map_err(StoreError::from)?.len() > 1024 {
            return Err(wrong().into());
        }
        let text = Zeroizing::new(fs::read(path).map_err(StoreError::from)?);
        let digits = text.trim_ascii();
        let mut key = Zeroizing::new([0; KEY]);
        if digits.len() != 2 * KEY {
            return Err(wrong().into());
        }
        for (byte, pair) in key.iter_mut().zip(digits.as_chunks::<2>().0) {
            let digit = |c: u8| char::from(c).to_digit(16).ok_or_else(wrong);
            *byte = (digit(pair[0])? * 16 + digit(pair[1])?) as u8;
        }
        Ok(Self::Key(key))
    }

    /// Writes a new key file with 64 hexadecimal digits, which only this user can read. It is an error
    /// if the file exists.
    pub fn write_new_key(path: impl AsRef<Path>) -> Result<()> {
        use std::fmt::Write as _;
        use std::io::Write as _;

        let key = random::<KEY>().map_err(StoreError::from)?;
        // Enough room from the start, so no copy stays in the memory.
        let mut text = Zeroizing::new(String::with_capacity(2 * KEY + 1));
        for byte in key.iter() {
            let _ = write!(text, "{byte:02x}");
        }
        text.push('\n');
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let write = || {
            let mut file = options.open(path.as_ref())?;
            file.write_all(text.as_bytes())?;
            file.sync_all()?;
            lobster_store::sync_parent(path.as_ref())
        };
        Ok(write().map_err(StoreError::from)?)
    }

    fn kind(&self) -> u8 {
        match self {
            Self::Password(_) => 1,
            Self::Key(_) => 2,
        }
    }
}

fn random<const N: usize>() -> io::Result<Zeroizing<[u8; N]>> {
    let mut bytes = Zeroizing::new([0; N]);
    rand::fill(&mut bytes[..]).map_err(|_| io::Error::other("no random numbers"))?;
    Ok(bytes)
}

fn cipher(key: &[u8; KEY]) -> io::Result<RandomizedNonceKey> {
    RandomizedNonceKey::new(&AES_256_GCM_SIV, key).map_err(|_| io::Error::other("no cipher"))
}

/// What an envelope says. The parts before the nonce are not secret, but a change of them makes the
/// key wrong.
struct Wrapped([u8; Self::LEN]);

impl Wrapped {
    /// Before it are the version, the kind of the secret, and three numbers for Argon2id.
    const SALT: usize = 14;
    const FILE: usize = Self::SALT + 16;
    const NONCE: usize = Self::FILE + 16;
    const KEY: usize = Self::NONCE + NONCE;
    const LEN: usize = Self::KEY + KEY + TAG;

    fn new(secret: &Secret, file: &[u8; 16], key: &[u8; KEY]) -> io::Result<Self> {
        let mut out = Self([0; Self::LEN]);
        out.0[0] = 1;
        out.0[1] = secret.kind();
        if matches!(secret, Secret::Password(_)) {
            for (at, number) in [(2, MEMORY_KIB), (6, PASSES), (10, LANES)] {
                out.0[at..at + 4].copy_from_slice(&number.to_le_bytes());
            }
            out.0[Self::SALT..Self::FILE].copy_from_slice(&random::<16>()?[..]);
        }
        out.0[Self::FILE..Self::NONCE].copy_from_slice(file);
        let owner = out.owner_key(secret)?.ok_or(io::ErrorKind::InvalidInput)?;
        let mut sealed = Zeroizing::new(*key);
        let (nonce, tag) = cipher(&owner)?
            .seal_in_place_separate_tag(Aad::from(out.aad()), &mut sealed[..])
            .map_err(|_| io::Error::other("cannot encrypt the key"))?;
        out.0[Self::NONCE..Self::KEY].copy_from_slice(nonce.as_ref());
        out.0[Self::KEY..Self::KEY + KEY].copy_from_slice(&sealed[..]);
        out.0[Self::KEY + KEY..].copy_from_slice(tag.as_ref());
        Ok(out)
    }

    fn aad(&self) -> [u8; 16 + Self::NONCE] {
        let mut aad = [0; 16 + Self::NONCE];
        aad[..16].copy_from_slice(b"LobsterDB key  1");
        aad[16..].copy_from_slice(&self.0[..Self::NONCE]);
        aad
    }

    fn file(&self) -> [u8; 16] {
        std::array::from_fn(|i| self.0[Self::FILE + i])
    }

    /// The key that encrypts the data key, or `None` when the file wants another kind of secret.
    fn owner_key(&self, secret: &Secret) -> io::Result<Option<Zeroizing<[u8; KEY]>>> {
        if self.0[0] != 1 || self.0[1] != secret.kind() {
            return Ok(None);
        }
        let password = match secret {
            Secret::Key(key) => return Ok(Some(key.clone())),
            Secret::Password(password) => password,
        };
        let number = |at| u32::from_le_bytes(std::array::from_fn(|i| self.0[at + i]));
        let (memory, passes, lanes) = (number(2), number(6), number(10));
        if memory > MAX_MEMORY_KIB || passes > MAX_PASSES || lanes > MAX_LANES {
            return Ok(None);
        }
        let Ok(params) = Params::new(memory, passes, lanes, Some(KEY)) else { return Ok(None) };
        let mut key = Zeroizing::new([0; KEY]);
        // The library does not clear memory that it allocates, and the last blocks give the key.
        let mut blocks = Zeroizing::new(Vec::new());
        blocks.try_reserve_exact(params.block_count()).map_err(|_| io::ErrorKind::OutOfMemory)?;
        blocks.resize(params.block_count(), Block::default());
        let salt = &self.0[Self::SALT..Self::FILE];
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into_with_memory(
                password.as_bytes(),
                salt,
                &mut key[..],
                &mut blocks[..],
            )
            .map_err(|error| io::Error::other(error.to_string()))?;
        Ok(Some(key))
    }

    /// The data key, or `None` when the secret is wrong or somebody changed the envelope.
    fn data_key(&self, secret: &Secret) -> io::Result<Option<Zeroizing<[u8; KEY]>>> {
        let Some(owner) = self.owner_key(secret)? else { return Ok(None) };
        let mut sealed = Zeroizing::new([0; KEY + TAG]);
        sealed.copy_from_slice(&self.0[Self::KEY..]);
        let nonce: [u8; NONCE] = std::array::from_fn(|i| self.0[Self::NONCE + i]);
        let opened = cipher(&owner)?
            .open_in_place(Nonce::from(&nonce), Aad::from(self.aad()), &mut sealed[..])
            .is_ok();
        let mut key = Zeroizing::new([0; KEY]);
        key.copy_from_slice(&sealed[..KEY]);
        Ok(opened.then_some(key))
    }
}

/// The newest envelope with its number, and whether the other copy says the same.
fn load(file: &dyn Storage) -> io::Result<Option<(u64, Wrapped, bool)>> {
    let mut found = Vec::new();
    for slot in 0..2 {
        let mut page = [0; PAGE_SIZE];
        match file.read_at(&mut page, slot * PAGE_SIZE as u64) {
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => continue,
            result => result?,
        }
        if let Some((number, bytes)) = read_envelope(slot, &page)
            && let Ok(bytes) = <[u8; Wrapped::LEN]>::try_from(bytes)
        {
            found.push((number, bytes));
        }
    }
    let same = found.len() == 2 && found[0].1 == found[1].1;
    let newest = found.into_iter().max_by_key(|(number, _)| *number);
    Ok(newest.map(|(number, bytes)| (number, Wrapped(bytes), same)))
}

/// Says why a file has no envelope. Damage must not look like the work of a person.
fn no_envelope(file: &dyn Storage) -> StoreError {
    let mut error = StoreError::Corrupt("the start of the file is damaged".into());
    for slot in 0..2 {
        let mut page = [0; PAGE_SIZE];
        if file.read_at(&mut page, slot * PAGE_SIZE as u64).is_err() {
            continue;
        }
        match check_plain(slot, &page) {
            Ok(()) => return StoreError::NotEncrypted,
            Err(StoreError::Corrupt(_)) => {}
            Err(newer) => error = newer,
        }
    }
    error
}

fn save(file: &dyn Storage, number: u64, wrapped: &Wrapped) -> io::Result<()> {
    file.write_at(&envelope(number, &wrapped.0), number % 2 * PAGE_SIZE as u64)?;
    file.sync()
}

type Wrap = lobster_store::Result<Box<dyn Storage>>;

/// Prepares an empty file.
pub(crate) fn create(file: Box<dyn Storage>, secret: Option<&Secret>) -> Wrap {
    let Some(secret) = secret else { return Ok(file) };
    let key = random::<KEY>()?;
    let wrapped = Wrapped::new(secret, &*random::<16>()?, &key)?;
    let pages = Pages { file: wrapped.file(), key: cipher(&key)? };
    Ok(Box::new(Encrypted::create(file, Arc::new(pages), wrapped)?))
}

/// Reads the data key of an existing file.
pub(crate) fn open(file: Box<dyn Storage>, secret: Option<&Secret>) -> Wrap {
    // Without a secret, the engine reports an encrypted file.
    let Some(secret) = secret else { return Ok(file) };
    let (_, wrapped, key) = unlock(&*file, secret)?;
    let pages = Arc::new(Pages { file: wrapped.file(), key: cipher(&key)? });
    Ok(Box::new(Encrypted { inner: file, pages, wrapped }))
}

/// Encrypts the data key with another secret.
pub(crate) fn change(file: Box<dyn Storage>, old: &Secret, new: &Secret) -> Wrap {
    let (number, wrapped, key) = unlock(&*file, old)?;
    let next = Wrapped::new(new, &wrapped.file(), &key)?;
    // One copy is always complete. `unlock` finishes a change that stopped between them.
    for number in [number + 1, number + 2] {
        save(&*file, number, &next)?;
    }
    open(file, Some(new))
}

fn unlock(
    file: &dyn Storage,
    secret: &Secret,
) -> lobster_store::Result<(u64, Wrapped, Zeroizing<[u8; KEY]>)> {
    let Some((mut number, wrapped, same)) = load(file)? else {
        return Err(no_envelope(file));
    };
    // The numbers are not secret, so a person can write the highest one.
    if number > u64::MAX - 8 {
        return Err(StoreError::WrongKey);
    }
    let key = wrapped.data_key(secret)?.ok_or(StoreError::WrongKey)?;
    if !same {
        // A power cut, or damage. An older secret must not stay in the file.
        number += 1;
        save(file, number, &wrapped)?;
    }
    Ok((number, wrapped, key))
}

/// The cipher for the pages of one file.
struct Pages {
    file: [u8; 16],
    key: RandomizedNonceKey,
}

impl Pages {
    /// A page is valid only in its file and at its place.
    fn aad(&self, id: u64) -> Aad<[u8; 40]> {
        let mut aad = [0; 40];
        aad[..16].copy_from_slice(b"LobsterDB page 1");
        aad[16..32].copy_from_slice(&self.file);
        aad[32..].copy_from_slice(&id.to_le_bytes());
        Aad::from(aad)
    }

    fn seal(&self, id: u64, page: &mut [u8]) -> io::Result<()> {
        let (text, end) = page.split_at_mut(TEXT);
        if end.iter().any(|byte| *byte != 0) {
            return Err(io::Error::other("the engine used the reserved bytes of a page"));
        }
        let (nonce, tag) = self
            .key
            .seal_in_place_separate_tag(self.aad(id), text)
            .map_err(|_| io::Error::other("cannot encrypt a page"))?;
        end[..TAG].copy_from_slice(tag.as_ref());
        end[TAG..].copy_from_slice(nonce.as_ref());
        Ok(())
    }

    fn open(&self, id: u64, page: &mut [u8]) -> io::Result<()> {
        // The file system fills a page that nobody wrote. The engine refuses it when a tree uses it.
        if page.iter().all(|byte| *byte == 0) {
            return Ok(());
        }
        let (sealed, nonce) = page.split_at_mut(TEXT + TAG);
        let nonce: [u8; NONCE] = std::array::from_fn(|i| nonce[i]);
        if self.key.open_in_place(Nonce::from(&nonce), self.aad(id), sealed).is_err() {
            page.fill(0);
            let what = format!("page {id} cannot be decrypted");
            return Err(io::Error::new(io::ErrorKind::InvalidData, what));
        }
        page[TEXT..].fill(0);
        Ok(())
    }
}

struct Encrypted {
    inner: Box<dyn Storage>,
    pages: Arc<Pages>,
    wrapped: Wrapped,
}

impl Encrypted {
    fn create(inner: Box<dyn Storage>, pages: Arc<Pages>, wrapped: Wrapped) -> io::Result<Self> {
        if inner.size()? != 0 {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        save(&*inner, 0, &wrapped)?;
        save(&*inner, 1, &wrapped)?;
        Ok(Self { inner, pages, wrapped })
    }
}

/// The number of the first page. The engine reads and writes only complete pages.
fn first_page(offset: u64, len: usize) -> io::Result<u64> {
    let page = PAGE_SIZE as u64;
    if !offset.is_multiple_of(page) || !len.is_multiple_of(PAGE_SIZE) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "this is not a complete page"));
    }
    Ok(offset / page)
}

fn moved(offset: u64) -> io::Result<u64> {
    offset.checked_add(FIRST).ok_or_else(|| io::ErrorKind::InvalidInput.into())
}

impl Storage for Encrypted {
    fn size(&self) -> io::Result<u64> {
        Ok(self.inner.size()?.saturating_sub(FIRST))
    }

    fn read_at(&self, bytes: &mut [u8], offset: u64) -> io::Result<()> {
        let first = first_page(offset, bytes.len())?;
        self.inner.read_at(bytes, moved(offset)?)?;
        let mut pages = (first..).zip(bytes.chunks_mut(PAGE_SIZE));
        pages.try_for_each(|(id, page)| self.pages.open(id, page))
    }

    fn write_at(&self, bytes: &[u8], offset: u64) -> io::Result<()> {
        let first = first_page(offset, bytes.len())?;
        let mut sealed = bytes.to_vec();
        for (id, page) in (first..).zip(sealed.chunks_mut(PAGE_SIZE)) {
            self.pages.seal(id, page)?;
        }
        self.inner.write_at(&sealed, moved(offset)?)
    }

    fn sync(&self) -> io::Result<()> {
        self.inner.sync()
    }

    fn sync_data(&self) -> io::Result<()> {
        self.inner.sync_data()
    }

    fn write_again(&self, offset: u64, len: usize) -> io::Result<()> {
        // A new nonce would change the bytes on the disk.
        self.inner.write_again(moved(offset)?, len)
    }

    fn reserved(&self) -> usize {
        RESERVED
    }

    fn for_copy(&self, file: Box<dyn Storage>) -> io::Result<Box<dyn Storage>> {
        let wrapped = Wrapped(self.wrapped.0);
        Ok(Box::new(Self::create(file, Arc::clone(&self.pages), wrapped)?))
    }
}

#[cfg(test)]
mod tests;
