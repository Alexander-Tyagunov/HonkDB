//! Makes a key from a password. This is the only place that knows how.
//!
//! A guess must be slow, because a person selects the password. The accounts file has the kind and
//! the cost for each account, so that both can change later without new passwords for everybody.

use std::num::NonZeroU32;

use anyhow::{Result, bail};
use aws_lc_rs::pbkdf2::{PBKDF2_HMAC_SHA512, derive};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

const LEAST: usize = 12;
/// More bytes only cost time.
pub const MOST: usize = 256;
const PASSES: u32 = if cfg!(test) { 1000 } else { 1_000_000 };
/// A changed file must not make a sign-in endless.
const MOST_PASSES: u32 = 10_000_000;

/// How to make the key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Work {
    /// PBKDF2 with HMAC-SHA-512.
    Pbkdf2Sha512 { passes: u32 },
}

impl Work {
    /// The work for a new password.
    pub fn new() -> Self {
        Self::Pbkdf2Sha512 { passes: PASSES }
    }

    /// Makes the key. It takes long, so it needs a thread that can wait.
    pub fn key(self, salt: &[u8], password: &str) -> Result<Zeroizing<[u8; 32]>> {
        let Self::Pbkdf2Sha512 { passes } = self;
        let Some(count) = NonZeroU32::new(passes).filter(|_| passes <= MOST_PASSES) else {
            bail!("the accounts file has a wrong number of passes");
        };
        let mut key = Zeroizing::new([0; 32]);
        derive(PBKDF2_HMAC_SHA512, count, salt, password.as_bytes(), key.as_mut());
        Ok(key)
    }
}

/// Refuses a password that is easy to guess.
pub fn check(name: &str, password: &str) -> Result<()> {
    if password.chars().count() < LEAST || password.len() > MOST {
        bail!("a password has {LEAST} characters or more, and at most {MOST} bytes");
    }
    if password.to_lowercase().contains(&name.to_lowercase()) {
        bail!("the password must not contain the name");
    }
    let mut different: Vec<char> = password.chars().collect();
    different.sort_unstable();
    different.dedup();
    if different.len() < 5 {
        bail!("the password needs 5 different characters or more");
    }
    Ok(())
}
