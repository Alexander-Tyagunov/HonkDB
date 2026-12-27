//! A computer joins a database, or gets new keys for it.
//!
//! An answer can get lost at each moment. So the ring always has the new keys before the server gets
//! them, and a second run of the same command finishes the work.

use std::path::Path;

use anyhow::{Context, Result, bail, ensure};

use super::file::{self, Entry, Of, Opener, Ring};
use super::keys::Keys;
use crate::remote::client::{Answered, Client, Refused};
use crate::web::upstream::Call;

/// The keys for joining a server. A computer that did not finish uses its keys again, because the server
/// can know them already. The entry is in the ring after this, without a name.
pub fn prepare(
    ring: &Path,
    old: Option<&Ring>,
    new: &Ring,
    opener: &Opener,
    of: Of,
) -> Result<Keys> {
    let mut new = new.clone();
    let is_same = |entry: &&mut Entry| entry.of.address == of.address && entry.of.name.is_none();
    let keys = if let Some(entry) = new.entries.iter_mut().find(is_same) {
        entry.set_of(of, opener)?;
        entry.keys(opener)?
    } else {
        let keys = Keys::new()?;
        new.entries.push(Entry::new(of, &keys, opener)?);
        keys
    };
    file::save(ring, old, &new)?;
    Ok(keys)
}

/// Joins with the keys of [`prepare`], and returns the name of the user.
pub fn join(
    client: &mut Client,
    (ring, opener): (&Path, &Opener),
    (address, keys): (&str, &Keys),
    (password, name, computer): (&str, Option<&str>, &str),
) -> Result<String> {
    let answer = client.join(&keys.joining(password, name, computer)?)?;
    let user = answer["user"].as_str().context("the server did not say the name of the user")?;
    let old = file::load(ring)?.context("the key ring is gone")?;
    let mut new = old.clone();
    let is_new = |entry: &Entry| entry.of.address == address && entry.of.name.is_none();
    // The same user can join a second time, for example after 30 days without a request.
    new.entries.retain(|entry| is_new(entry) || !entry.of.is_of(address, user));
    let entry = new.entries.iter_mut().find(|entry| is_new(entry));
    let entry = entry.context("another command changed the key ring. Try again")?;
    let of = Of { name: Some(user.into()), ..entry.of.clone() };
    entry.set_of(of, opener)?;
    file::save(ring, Some(&old), &new)?;
    Ok(user.into())
}

/// What a change of the keys needs from a server.
pub trait Renews {
    /// Says if the server knows these keys, or an error when there is no answer.
    fn knows(&mut self, keys: &Keys) -> Result<bool>;

    /// Gives the computer with the keys `old` the keys `new`. [`Refused`] is a clear answer: the server
    /// did not save them. After another error, nobody knows it.
    fn renew(&mut self, old: &Keys, new: &Keys) -> Result<Answered>;
}

impl Renews for Client {
    fn knows(&mut self, keys: &Keys) -> Result<bool> {
        self.set_keys(keys)?;
        self.is_known()
    }

    fn renew(&mut self, old: &Keys, new: &Keys) -> Result<Answered> {
        self.set_keys(old)?;
        self.sign(Call::Renew, &serde_json::to_vec(&new.public()?)?)
    }
}

/// Gives this computer new keys at one server. The old ones stop there.
///
/// New keys that a request took along stay in the ring until the server has them or refuses them. The
/// request can still be on its way, and without them nobody could use this computer after it.
pub fn renew(server: &mut impl Renews, ring: &Path, opener: &Opener, of: &Of) -> Result<()> {
    if let Some(next) = entry(ring, of)?.next(opener)? {
        finish(server, (ring, opener, of), &next)?;
    }
    // Without an answer to this, the ring stays as it is.
    let old = entry(ring, of)?.keys(opener)?;
    ensure!(server.knows(&old)?, UNKNOWN);
    let next = Keys::new()?;
    change(ring, of, |entry| entry.set_next(Some(&next), opener))?;
    let answered = server.renew(&old, &next);
    if let Ok(Err(refused)) = answered {
        change(ring, of, |entry| entry.set_next(None, opener))?;
        return Err(refused.into_error());
    }
    if answered.is_ok() || server.knows(&next).context(NOBODY_KNOWS)? {
        return change(ring, of, |entry| entry.take_next(&next, opener));
    }
    answered.map(drop).context(NOBODY_KNOWS)
}

/// Sends keys again whose answer did not arrive. An old copy of the ring can have them too, so the
/// entry still needs new ones after this.
fn finish(
    server: &mut impl Renews,
    (ring, opener, of): (&Path, &Opener, &Of),
    next: &Keys,
) -> Result<()> {
    if !server.knows(next)? {
        let old = entry(ring, of)?.keys(opener)?;
        let answered = server.renew(&old, next);
        // A refusal can mean that the first request arrived in this moment.
        if !matches!(answered, Ok(Ok(_))) && !server.knows(next)? {
            ensure!(server.knows(&old)?, UNKNOWN);
            return answered?.map_err(Refused::into_error).map(drop);
        }
    }
    change(ring, of, |entry| {
        entry.take_next(next, opener)?;
        entry.needs_new = true;
        Ok(())
    })
}

const UNKNOWN: &str =
    "the server does not know this computer any more. Join again with: honk login add";
const NOBODY_KNOWS: &str = "nobody knows if the server has the new keys. The key ring has both: run \
                            honk login renew again";

fn entry(ring: &Path, of: &Of) -> Result<Entry> {
    let ring = file::load(ring)?.context("the key ring is gone")?;
    let entry = ring.entries.into_iter().find(|entry| entry.of == *of);
    entry.context("another command changed the key ring. Try again")
}

/// Changes one entry of the ring.
fn change(ring: &Path, of: &Of, work: impl FnOnce(&mut Entry) -> Result<()>) -> Result<()> {
    let old = file::load(ring)?.context("the key ring is gone")?;
    let mut new = old.clone();
    let Some(entry) = new.entries.iter_mut().find(|entry| entry.of == *of) else {
        bail!("another command changed the key ring. Try again");
    };
    work(entry)?;
    file::save(ring, Some(&old), &new)
}

/// The one entry that a person means.
pub fn select<'r>(ring: &'r mut Ring, address: &str, name: Option<&str>) -> Result<&'r mut Entry> {
    let is_meant = |entry: &Entry| {
        entry.of.address == address && name.is_none_or(|name| entry.of.is_of(address, name))
    };
    let count = ring.entries.iter().filter(|entry| is_meant(entry)).count();
    ensure!(count > 0, "the key ring has no such entry for {address}. See: honk login list");
    ensure!(count == 1, "the key ring has more than one user for {address}. Use --login NAME");
    let entry = ring.entries.iter_mut().find(|entry| is_meant(entry));
    entry.context("the key ring has no such entry")
}
