//! The file of the key ring, `~/.honk/ring/keys`.
//!
//! Argon2id makes one value from the password, and HKDF makes two keys from it: one opens the tokens,
//! and the other one opens the keys for signatures. Each secret is sealed for itself with AES-256-GCM
//! and a new random nonce, together with the address, the certificate and the name that it belongs to.
//! So somebody who can change the file cannot give the token of one database to another server.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail, ensure};
use aws_lc_rs::aead::{AES_256_GCM, Aad, Nonce, RandomizedNonceKey};
use aws_lc_rs::hkdf::{HKDF_SHA256, Salt};
use honk_views::files::replace_with;
use rustls::pki_types::CertificateDer;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::keys::{ConfirmKey, Keys};
use super::tries;
use crate::frames::home;
use crate::frames::store::{Store, read_own};
use crate::token::{hex, random, unhex};
use crate::web::password::{self, Work};

const FORMAT: u32 = 1;
/// The labels of the two keys that open the ring.
const USE: &[u8] = b"honk-ring-1 use";
const CONFIRM: &[u8] = b"honk-ring-1 confirm";

/// The content of the file.
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Ring {
    format: u32,
    salt: String,
    work: Work,
    /// It has no secret. It opens with the right password, also in a ring without entries.
    check: Sealed,
    pub entries: Vec<Entry>,
}

/// A database that this computer joined.
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub of: Of,
    keys: SealedKeys,
    /// New keys that the server got, or not: the answer did not arrive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    next: Option<SealedKeys>,
    /// The password of the ring changed after these keys were made. Somebody with an old copy of the
    /// ring and the old password can still use them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub needs_new: bool,
}

/// What the keys belong to. All of it is sealed with them.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Of {
    /// Such as `ssh://db.example.com port 7600`.
    pub address: String,
    /// The name of the user, or `None` until the server gave its answer.
    pub name: Option<String>,
    /// How the server calls this computer.
    pub computer: String,
    /// The certificate of the server in DER, as hexadecimal digits. A server behind a socket has none:
    /// there, the system proves its user.
    pub certificate: Option<String>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SealedKeys {
    token: Sealed,
    confirm: Sealed,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Sealed {
    nonce: String,
    text: String,
}

/// What the password opens. The keys are only in the memory, and it is empty after their end.
pub struct Opener {
    tokens: RandomizedNonceKey,
    /// Only for a command that signs.
    confirm: Option<RandomizedNonceKey>,
}

impl Of {
    /// The certificate for the connection.
    pub fn certificate(&self) -> Result<Option<CertificateDer<'static>>> {
        let Some(text) = &self.certificate else { return Ok(None) };
        let cert = unhex(text).context("the certificate in the key ring is damaged")?;
        Ok(Some(CertificateDer::from(cert)))
    }

    pub fn is_of(&self, address: &str, name: &str) -> bool {
        let own = self.name.as_deref();
        self.address == address && own.is_some_and(|own| own.eq_ignore_ascii_case(name))
    }
}

/// The place of the ring of this person.
pub fn place() -> Result<PathBuf> {
    Ok(home()?.join(".honk").join("ring").join("keys"))
}

/// Reads a ring. `None` is no ring, and a damaged one is an error: nobody may put an empty one there.
pub fn load(path: &Path) -> Result<Option<Ring>> {
    let folder = path.parent().context("the key ring has no folder")?;
    if !folder.try_exists()? {
        return Ok(None);
    }
    Store::existing(folder)?;
    let Some(text) = read_own(path)? else { return Ok(None) };
    let ring = serde_json::from_str::<Ring>(&text);
    let ring = ring.with_context(|| format!("the key ring {} is damaged", path.display()))?;
    ensure!(ring.format == FORMAT, "the key ring {} is from another version", path.display());
    Ok(Some(ring))
}

/// Saves a ring in the place of `old`. When another program changed the file since, nothing happens.
pub fn save(path: &Path, old: Option<&Ring>, new: &Ring) -> Result<()> {
    Store::open(path.parent().context("the key ring has no folder")?)?;
    let same = |now: Option<&Ring>| -> Result<bool> {
        Ok(serde_json::to_string(&now)? == serde_json::to_string(&old)?)
    };
    let read = |path: &Path| {
        ensure!(same(load(path)?.as_ref())?, "another command changed the key ring. Try again");
        Ok(new.clone())
    };
    replace_with(path, read, |_| Ok(()))
}

/// The entry for an address. `None` is no entry, when nobody asked for a name.
pub fn find(path: &Path, address: &str, name: Option<&str>) -> Result<Option<Entry>> {
    let ring = load(path)?;
    let entries = ring.map(|ring| ring.entries).unwrap_or_default();
    let mut here: Vec<_> = entries.into_iter().filter(|one| one.of.address == address).collect();
    let names: Vec<_> = here.iter().filter_map(|one| one.of.name.clone()).collect();
    let names = names.join(", ");
    if let Some(name) = name {
        let entry = here.into_iter().find(|one| one.of.is_of(address, name));
        // The error does not repeat the name: somebody can write a password there by mistake.
        let known = if names.is_empty() { "nobody".into() } else { names };
        return entry.map(Some).with_context(|| {
            format!(
                "the key ring has no user with this name for {address}, only {known}. To join: honk login add"
            )
        });
    }
    let unfinished = here.iter().any(|one| one.of.name.is_none());
    here.retain(|one| one.of.name.is_some());
    if here.is_empty() && unfinished {
        bail!("this computer did not finish to join {address}. Run honk login add again");
    }
    ensure!(
        here.len() <= 1,
        "the key ring has more than one user for {address}. Use --login: {names}"
    );
    Ok(here.pop())
}

impl Entry {
    pub fn new(of: Of, keys: &Keys, opener: &Opener) -> Result<Self> {
        let keys = opener.seal(&of, keys)?;
        Ok(Self { of, keys, next: None, needs_new: false })
    }

    /// The token, without the key for signatures.
    pub fn token(&self, opener: &Opener) -> Result<Zeroizing<String>> {
        ensure!(
            self.next.is_none(),
            "this computer did not finish to change its keys. Run honk login renew"
        );
        opener.token(&self.of, &self.keys)
    }

    pub fn confirm_key(&self, opener: &Opener) -> Result<ConfirmKey> {
        opener.confirm_key(&self.of, &self.keys)
    }

    pub fn keys(&self, opener: &Opener) -> Result<Keys> {
        opener.keys(&self.of, &self.keys)
    }

    /// The new keys whose answer did not arrive.
    pub fn next(&self, opener: &Opener) -> Result<Option<Keys>> {
        self.next.as_ref().map(|next| opener.keys(&self.of, next)).transpose()
    }

    pub fn set_next(&mut self, keys: Option<&Keys>, opener: &Opener) -> Result<()> {
        self.next = keys.map(|keys| opener.seal(&self.of, keys)).transpose()?;
        Ok(())
    }

    /// The server has the new keys, so the old ones are of no use.
    pub fn take_next(&mut self, next: &Keys, opener: &Opener) -> Result<()> {
        self.keys = opener.seal(&self.of, next)?;
        (self.next, self.needs_new) = (None, false);
        Ok(())
    }

    pub fn has_next(&self) -> bool {
        self.next.is_some()
    }

    /// Seals everything again, for another address, name, certificate or password.
    fn seal_again(&mut self, of: Of, old: &Opener, new: &Opener) -> Result<()> {
        let (keys, next) = (self.keys(old)?, self.next(old)?);
        self.keys = new.seal(&of, &keys)?;
        self.of = of;
        self.set_next(next.as_ref(), new)
    }

    /// The same for something else that the keys belong to.
    pub fn set_of(&mut self, of: Of, opener: &Opener) -> Result<()> {
        self.seal_again(of, opener, opener)
    }
}

impl Ring {
    /// An empty ring, and what opens it.
    pub fn new(password: &str) -> Result<(Self, Opener)> {
        password::check("honk", password)?;
        let (salt, work) = (random::<16>()?, Work::new());
        let opener = Opener::new(work, &salt, password, true)?;
        let check = seal(&opener.tokens, b"", b"check")?;
        let ring = Self { format: FORMAT, salt: hex(&salt), work, check, entries: Vec::new() };
        Ok((ring, opener))
    }

    /// Opens the ring at `path`, and counts wrong passwords. Only a command that signs needs `signs`.
    pub fn open(&self, path: &Path, password: &str, signs: bool) -> Result<Opener> {
        tries::start(path)?;
        let salt = unhex(&self.salt).context("the key ring is damaged")?;
        let opener = Opener::new(self.work, &salt, password, signs)?;
        ensure!(self.is_opened_by(&opener), "the password of the key ring is wrong");
        tries::done(path)?;
        Ok(opener)
    }

    /// Not after a change of the password.
    pub fn is_opened_by(&self, opener: &Opener) -> bool {
        open(&opener.tokens, &self.check, b"check").is_ok()
    }

    /// The same keys with another password. All entries need new keys after it.
    pub fn with_password(&self, old: &Opener, password: &str) -> Result<(Self, Opener)> {
        let (mut ring, new) = Self::new(password)?;
        for entry in &self.entries {
            let mut entry = entry.clone();
            entry.seal_again(entry.of.clone(), old, &new)?;
            entry.needs_new = entry.of.name.is_some();
            ring.entries.push(entry);
        }
        Ok((ring, new))
    }
}

impl Opener {
    fn new(work: Work, salt: &[u8], password: &str, signs: bool) -> Result<Self> {
        let key = work.key(salt, password)?;
        let derived = Salt::new(HKDF_SHA256, salt).extract(&*key);
        let expand = |label: &[u8]| {
            let mut key = Zeroizing::new([0; 32]);
            let labels = [label];
            let done = derived.expand(&labels, HKDF_SHA256).and_then(|out| out.fill(&mut *key));
            done.map_err(|_| anyhow!("cannot make a key"))?;
            RandomizedNonceKey::new(&AES_256_GCM, &*key).map_err(|_| anyhow!("cannot use a key"))
        };
        Ok(Self { tokens: expand(USE)?, confirm: signs.then(|| expand(CONFIRM)).transpose()? })
    }

    fn for_confirm(&self) -> Result<&RandomizedNonceKey> {
        self.confirm.as_ref().context("the key for signatures is closed")
    }

    fn seal(&self, of: &Of, keys: &Keys) -> Result<SealedKeys> {
        Ok(SealedKeys {
            token: seal(&self.tokens, keys.token.as_bytes(), &bound(of, "token")?)?,
            confirm: seal(self.for_confirm()?, &*keys.confirm.0, &bound(of, "confirm")?)?,
        })
    }

    fn token(&self, of: &Of, keys: &SealedKeys) -> Result<Zeroizing<String>> {
        let token = open(&self.tokens, &keys.token, &bound(of, "token")?)?;
        Ok(Zeroizing::new(std::str::from_utf8(&token).context("a key is damaged")?.to_owned()))
    }

    fn confirm_key(&self, of: &Of, keys: &SealedKeys) -> Result<ConfirmKey> {
        let key = open(self.for_confirm()?, &keys.confirm, &bound(of, "confirm")?)?;
        let mut seed = Zeroizing::new([0; 32]);
        ensure!(key.len() == seed.len(), "a key is damaged");
        seed.copy_from_slice(&key);
        Ok(ConfirmKey(seed))
    }

    fn keys(&self, of: &Of, keys: &SealedKeys) -> Result<Keys> {
        Ok(Keys { token: self.token(of, keys)?, confirm: self.confirm_key(of, keys)? })
    }
}

/// The bytes that a secret is sealed with. JSON, so no two different entries have the same.
fn bound(of: &Of, what: &str) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec(&(FORMAT, what, of))?)
}

fn seal(key: &RandomizedNonceKey, secret: &[u8], bound: &[u8]) -> Result<Sealed> {
    // The place for the tag, so that the vector does not move and leave a copy.
    let mut text = Zeroizing::new(Vec::with_capacity(secret.len() + AES_256_GCM.tag_len()));
    text.extend_from_slice(secret);
    let nonce = key.seal_in_place_append_tag(Aad::from(bound), &mut *text);
    let nonce = nonce.map_err(|_| anyhow!("cannot seal a key"))?;
    Ok(Sealed { nonce: hex(nonce.as_ref()), text: hex(&text) })
}

fn open(key: &RandomizedNonceKey, sealed: &Sealed, bound: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let damaged = || anyhow!("somebody changed the key ring, or it is damaged");
    let nonce = unhex(&sealed.nonce).and_then(|nonce| <[u8; 12]>::try_from(nonce).ok());
    let nonce = nonce.ok_or_else(damaged)?;
    let mut text = Zeroizing::new(unhex(&sealed.text).ok_or_else(damaged)?);
    let opened = key.open_in_place(Nonce::from(&nonce), Aad::from(bound), &mut text);
    let size = opened.map_err(|_| damaged())?.len();
    text.truncate(size);
    Ok(text)
}
