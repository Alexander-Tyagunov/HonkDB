//! Makes a key from a password. This is the only place that knows how.
//!
//! A guess must be slow and need much memory, because a person selects the password. The accounts file
//! and the key ring have the kind and the cost with each password, so that both can change later without new passwords for
//! everybody.

use anyhow::{Result, anyhow, bail};
use argon2::{Algorithm, Argon2, Block, Params, Version};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

const LEAST: usize = 12;
/// More bytes only cost time.
pub const MOST: usize = 256;
/// 64 MiB and 3 passes, as in the second choice of RFC 9106. The tests need many keys.
const MEMORY_KIB: u32 = if cfg!(test) { 64 } else { 64 << 10 };
const PASSES: u32 = 3;
/// The library uses one thread, so more lanes give nothing.
const LANES: u32 = 1;
/// A changed file must not take all memory or make a sign-in endless.
const MOST_MEMORY_KIB: u32 = 128 << 10;
const MOST_PASSES: u32 = 10;
const MOST_LANES: u32 = 4;
const KEY: usize = 32;

/// How to make the key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Work {
    /// Argon2id, version 1.3.
    Argon2id { memory_kib: u32, passes: u32, lanes: u32 },
}

impl Work {
    /// The work for a new password.
    pub fn new() -> Self {
        Self::Argon2id { memory_kib: MEMORY_KIB, passes: PASSES, lanes: LANES }
    }

    /// Makes the key. It takes long, so it needs a thread that can wait.
    pub fn key(self, salt: &[u8], password: &str) -> Result<Zeroizing<[u8; KEY]>> {
        let Self::Argon2id { memory_kib, passes, lanes } = self;
        if memory_kib > MOST_MEMORY_KIB || passes > MOST_PASSES || lanes > MOST_LANES {
            bail!("the file has a wrong cost for a password");
        }
        let wrong = |error| anyhow!("the file has a wrong cost for a password: {error}");
        let params = Params::new(memory_kib, passes, lanes, Some(KEY)).map_err(wrong)?;
        // The library does not clear memory that it allocates, and the last blocks give the key.
        let mut blocks = Zeroizing::new(Vec::new());
        blocks.try_reserve_exact(params.block_count())?;
        blocks.resize(params.block_count(), Block::default());
        let mut key = Zeroizing::new([0; KEY]);
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into_with_memory(
                password.as_bytes(),
                salt,
                &mut key[..],
                &mut blocks[..],
            )
            .map_err(wrong)?;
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

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;
    use crate::token::hex;

    /// WEB-03. The tag comes from the reference program: `printf password | argon2 somesalt -id
    /// -t 2 -k 256 -p 1 -l 32`, which is also a test of the reference library.
    #[test]
    fn the_key_is_argon2id() {
        let work = Work::Argon2id { memory_kib: 256, passes: 2, lanes: 1 };
        let expected = "9dfeb910e80bad0311fee20f9c0e2b12c17987b4cac90c2ef54d5b3021c68bfe";
        assert_eq!(hex(work.key(b"somesalt", "password").unwrap().as_ref()), expected);
        let text = serde_json::to_string(&Work::new()).unwrap();
        assert!(text.starts_with(r#"{"kind":"argon2id","memory_kib":"#), "{text}");
    }
}
