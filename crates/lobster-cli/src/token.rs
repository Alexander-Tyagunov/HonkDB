//! The secret of an app for `lobster serve`.
//!
//! A token has 256 random bits, so nobody can find it from its SHA-256, and a slow hash adds nothing.
//! The file of the users has only this hash, see [`crate::users`].

use anyhow::Result;
use aws_lc_rs::digest::{SHA256, digest};

pub use lobster_views::files::{Stamp, replace_with, stamp, with_suffix};
pub use lobster_views::{hex, random};

/// It lets a person, and a program that looks for leaked secrets, see what a token is.
const PREFIX: &str = "lob_";

pub fn new_secret() -> Result<String> {
    Ok(format!("{PREFIX}{}", hex(&random::<32>()?)))
}

pub fn hash(secret: &str) -> String {
    hex(digest(&SHA256, secret.as_bytes()).as_ref())
}
