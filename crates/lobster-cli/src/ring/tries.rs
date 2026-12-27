//! Counts wrong passwords for a key ring, for all programs of this computer together.
//!
//! This stops somebody who guesses at a page or at a command. It does not stop somebody who has a copy
//! of the ring: only the slow key of [`crate::web::password`] and a good password do.

use std::path::Path;

use anyhow::{Result, bail};
use lobster_core::Timestamp;
use lobster_views::files::{open_own, replace_with, with_suffix};
use serde::{Deserialize, Serialize};

use crate::frames::store::read_own;

/// These wrong passwords in a row cost no time.
const FREE: u32 = 5;
/// The longest time until the next try, in seconds.
const MOST: i64 = 5 * 60;

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Tries {
    /// Wrong passwords since the last right one.
    wrong: u32,
    /// The last one, in seconds after 1970-01-01.
    last: i64,
}

fn read(path: &Path) -> Result<Tries> {
    // A damaged file must not lock the person out, and it gives nobody more than some tries.
    let text = read_own(path)?;
    Ok(text.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default())
}

fn wait(tries: &Tries, now: i64) -> i64 {
    let Some(more) = tries.wrong.checked_sub(FREE) else { return 0 };
    let time = 1_i64.checked_shl(more.min(30)).map_or(MOST, |time| time.min(MOST));
    // With another time of the clock, the time since the last try is not known.
    if now < tries.last { 0 } else { (tries.last + time - now).max(0) }
}

/// Counts a try as a wrong one before its look at the password. So many programs at the same time get no
/// more tries than one.
pub fn start(ring: &Path) -> Result<()> {
    start_at(ring, Timestamp::now().micros().div_euclid(1_000_000))
}

pub fn start_at(ring: &Path, now: i64) -> Result<()> {
    replace_with(&with_suffix(ring, ".tries"), read, |tries| {
        let wait = wait(tries, now);
        if wait > 0 {
            bail!("too many wrong passwords for the key ring. Try again in {wait} seconds");
        }
        *tries = Tries { wrong: tries.wrong.saturating_add(1), last: now };
        Ok(())
    })
}

/// The password was right.
pub fn done(ring: &Path) -> Result<()> {
    let path = with_suffix(ring, ".tries");
    if open_own(&path)?.is_none() {
        return Ok(());
    }
    replace_with(&path, read, |tries| {
        *tries = Tries::default();
        Ok(())
    })
}
