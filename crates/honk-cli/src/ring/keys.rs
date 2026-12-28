//! The two keys of one computer for one database.
//!
//! The first one goes to the server with each request, as the token of an app does. The second one never
//! leaves the computer. It signs the changes that give rights, see [`crate::serve::confirm`].

use anyhow::{Result, anyhow, ensure};
use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
use serde::Deserialize;
use zeroize::Zeroizing;

use crate::serve::confirm::text;
use crate::token::{hash, hex, new_secret, random};
use crate::users::people::{Joining, NewKeys};

pub struct Keys {
    /// The token that goes with each request.
    pub token: Zeroizing<String>,
    pub confirm: ConfirmKey,
}

/// The private Ed25519 key for the signatures.
#[derive(Clone)]
pub struct ConfirmKey(pub(super) Zeroizing<[u8; 32]>);

/// The answer of `/v1/sign`.
#[derive(Deserialize)]
pub struct ToSign {
    value: String,
    instance: String,
}

impl Keys {
    pub fn new() -> Result<Self> {
        let confirm = ConfirmKey(Zeroizing::new(random()?));
        Ok(Self { token: Zeroizing::new(new_secret()?), confirm })
    }

    /// What this computer sends to join. It has no key, only what the server must know.
    pub fn joining(&self, password: &str, name: Option<&str>, computer: &str) -> Result<Joining> {
        let NewKeys { key_sha256, confirm_key } = self.public()?;
        Ok(Joining {
            password: password.into(),
            name: name.map(Into::into),
            computer: computer.into(),
            key_sha256,
            confirm_key,
        })
    }

    /// What the server must know of these keys.
    pub fn public(&self) -> Result<NewKeys> {
        let confirm_key = hex(self.confirm.pair()?.public_key().as_ref());
        Ok(NewKeys { key_sha256: hash(&self.token), confirm_key })
    }
}

impl ConfirmKey {
    fn pair(&self) -> Result<Ed25519KeyPair> {
        Ed25519KeyPair::from_seed_unchecked(&*self.0).map_err(|_| anyhow!("a key is damaged"))
    }

    /// Signs one request, and returns the header for it.
    pub fn sign(&self, to_sign: &ToSign, method: &str, path: &str, body: &[u8]) -> Result<String> {
        let ToSign { value, instance } = to_sign;
        // The server could send a text that means something else to another server.
        let is_plain = |text: &str| text.bytes().all(|byte| byte.is_ascii_hexdigit());
        ensure!(is_plain(value) && is_plain(instance), "the server gave a wrong value to sign");
        let sign = self.pair()?.sign(text(instance, value, method, path, body).as_bytes());
        Ok(format!("{value}.{}", hex(sign.as_ref())))
    }
}
