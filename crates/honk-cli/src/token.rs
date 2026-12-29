//! The secret of an app for `honk serve`.
//!
//! A token has 256 random bits, so nobody can find it from its SHA-256, and a slow hash adds nothing.
//! The file of the users has only this hash, see [`crate::users`].

use anyhow::Result;
use aws_lc_rs::digest::{SHA256, digest};

pub use honk_views::files::{Stamp, replace_with, stamp, with_suffix};
pub use honk_views::{hex, random};

/// It lets a person, and a program that looks for leaked secrets, see what a token is.
const PREFIX: &str = "hnk_";

pub fn new_secret() -> Result<String> {
    Ok(format!("{PREFIX}{}", hex(&random::<32>()?)))
}

pub fn hash(secret: &str) -> String {
    hash_bytes(secret.as_bytes())
}

pub fn hash_bytes(bytes: &[u8]) -> String {
    hex(digest(&SHA256, bytes).as_ref())
}

/// Reads hexadecimal digits, or returns `None` for another text.
pub fn unhex(text: &str) -> Option<Vec<u8>> {
    let digits = text.as_bytes();
    if !digits.len().is_multiple_of(2) || !digits.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let pairs = digits.chunks(2).map(|pair| std::str::from_utf8(pair).ok());
    pairs.map(|pair| u8::from_str_radix(pair?, 16).ok()).collect()
}
