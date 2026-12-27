//! A computer joins a database, or gets new keys for it.
//!
//! An answer can get lost at each moment. So the ring always has the new keys before the server gets
//! them, and a second run of the same command finishes the work.

use std::path::Path;

use anyhow::{Context, Result, bail, ensure};

use super::file::{self, Entry, Of, Opener, Ring};
use super::keys::Keys;
use crate::remote::client::Client;
use crate::remote::client::Refused;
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

/// Gives this computer new keys at one server. The old ones stop there.
pub fn renew(client: &mut Client, ring: &Path, opener: &Opener, of: &Of) -> Result<()> {
    if let Some(next) = entry(ring, of)?.next(opener)? {
        if is_used(client, &next)? {
            return change(ring, of, |entry| entry.take_next(&next, opener));
        }
        client.set_keys(&entry(ring, of)?.keys(opener)?)?;
    }
    // Without an answer to this, the ring stays as it is.
    ensure!(
        client.is_known()?,
        "the server does not know this computer any more. Join again with: lobster login add"
    );
    let next = Keys::new()?;
    change(ring, of, |entry| entry.set_next(Some(&next), opener))?;
    let body = serde_json::to_vec(&next.public()?)?;
    let answered = client.sign(Call::Renew, &body);
    let answered = answered.and_then(|answer| answer.map_err(Refused::into_error));
    if answered.is_ok() || is_used(client, &next)? {
        return change(ring, of, |entry| entry.take_next(&next, opener));
    }
    change(ring, of, |entry| entry.set_next(None, opener))?;
    answered.map(drop)
}

/// Only the server knows if it saved the keys before an answer got lost.
fn is_used(client: &mut Client, next: &Keys) -> Result<bool> {
    client.set_keys(next)?;
    client.is_known().context(
        "nobody knows if the server has the new keys. The key ring has both: run lobster login renew \
         again",
    )
}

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
    ensure!(count > 0, "the key ring has no such entry for {address}. See: lobster login list");
    ensure!(count == 1, "the key ring has more than one user for {address}. Use --login NAME");
    let entry = ring.entries.iter_mut().find(|entry| is_meant(entry));
    entry.context("the key ring has no such entry")
}
