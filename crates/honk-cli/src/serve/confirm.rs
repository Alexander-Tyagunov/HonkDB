//! The signature of a person for a change of users, roles, triggers or scheduled actions.
//!
//! Such a change gives rights, or runs later without the client. So the key of a request is not enough
//! for it: a stolen token must not make new users. The computer of a person has a second key, which
//! never goes to the server. The server gives it a random value, and the computer signs this value
//! together with the exact request. Each value works one time and for two minutes, and only for the
//! user who asked for it. The values are only in the memory, so none works after a new start.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::Result;
use aws_lc_rs::digest::{SHA256, digest};
use aws_lc_rs::signature::{ED25519, UnparsedPublicKey};
use hyper::http::request::Parts;

use super::api::App;
use super::errors::Code;
use super::route::{Reply, Step};
use crate::mcp::Client;
use crate::token::{hex, random, unhex};
use crate::users::Signed;

/// It has the value, a dot, and the signature as 128 hexadecimal digits.
pub const HEADER: &str = "honk-signature";
/// A client that shows pages in a browser asks for no more than `write` with it, also for an admin.
pub const MOST_ROLE: &str = "honk-most";
const LIFE: Duration = Duration::from_secs(2 * 60);
/// The values that one user can have at one time. A new one takes the place of the oldest.
const MAX_VALUES: usize = 16;

/// The values that nobody used yet, with the id of the user.
#[derive(Default)]
pub struct Values(Mutex<HashMap<String, (String, Instant)>>);

impl Values {
    /// Makes a value for a user.
    pub fn add(&self, user: &str, now: Instant) -> Result<String> {
        let value = hex(&random::<32>()?);
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.retain(|_, (_, start)| now.saturating_duration_since(*start) < LIFE);
        let own = all.iter().filter(|(_, (owner, _))| owner == user);
        let mut own: Vec<_> = own.map(|(value, (_, start))| (*start, value.clone())).collect();
        if own.len() >= MAX_VALUES {
            own.sort();
            all.remove(&own[0].1);
        }
        all.insert(value.clone(), (user.to_owned(), now));
        Ok(value)
    }

    /// Says if the value belongs to this user and is new enough. It never works again.
    fn take(&self, value: &str, user: &str, now: Instant) -> bool {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let is_own = all.get(value).is_some_and(|(owner, _)| owner == user);
        // Another user cannot use up a value.
        let found = if is_own { all.remove(value) } else { None };
        found.is_some_and(|(_, start)| now.saturating_duration_since(start) < LIFE)
    }
}

/// What the computer of a person signs. No part can have the end of a line in it, so two different
/// requests never have the same text.
pub fn text(instance: &str, value: &str, method: &str, path: &str, body: &[u8]) -> String {
    let body = hex(digest(&SHA256, body).as_ref());
    format!("honk-signature-1\n{instance}\n{value}\n{method} {path}\n{body}\n")
}

fn is_right(user: &Signed, signature: &str, text: &str) -> bool {
    let (Some(key), Some(signature)) = (user.confirm.as_deref().and_then(unhex), unhex(signature))
    else {
        return false;
    };
    UnparsedPublicKey::new(&ED25519, key).verify(text.as_bytes(), &signature).is_ok()
}

impl App {
    /// Gives the computer of a person a value for one signature.
    pub(super) fn sign_value(&self, client: &Client) -> Step<Reply> {
        let user = client.token.as_deref().filter(|user| user.confirm.is_some());
        let user = user.ok_or_else(only_people)?;
        let value = self.values.add(&user.id, Instant::now()).map_err(|_| Reply::crashed())?;
        let answer = serde_json::json!({ "value": value, "instance": self.instance });
        Ok(Reply::json(answer.to_string()))
    }

    /// Says if the request has a signature. A wrong one is an error, also when the request needs none.
    pub(super) fn is_signed(&self, parts: &Parts, client: &Client, body: &[u8]) -> Step<bool> {
        let mut headers = parts.headers.get_all(HEADER).iter();
        let Some(header) = headers.next() else { return Ok(false) };
        let user = client.token.as_deref().filter(|user| user.confirm.is_some());
        let user = user.ok_or_else(only_people)?;
        let both = header.to_str().ok().filter(|_| headers.next().is_none());
        let is_signed = both.and_then(|both| both.split_once('.')).is_some_and(|(value, sign)| {
            // The value is gone after the first look, also when the signature is wrong.
            self.values.take(value, &user.id, Instant::now()) && {
                let (method, path) = (parts.method.as_str(), parts.uri.path());
                is_right(user, sign, &text(&self.instance, value, method, path, body))
            }
        });
        if is_signed {
            return Ok(true);
        }
        let message = "the signature does not belong to this request, or it is too old";
        Err(Reply::error(Code::WRONG_SIGNATURE, message)
            .hint("get a new value from /v1/sign for each request, and sign it within two minutes"))
    }
}

fn only_people() -> Reply {
    Reply::error(Code::FORBIDDEN, "only the computer of a person can sign, and not an app")
        .hint("the owner of the database makes a person with: honk user setup")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    #[test]
    fn a_value_works_one_time_for_its_user_and_for_two_minutes() {
        let (values, now) = (Values::default(), Instant::now());
        let value = values.add("a", now).unwrap();
        assert!(!values.take(&value, "b", now));
        assert!(!values.take("", "a", now));
        assert!(values.take(&value, "a", now), "another user did not use it up");
        assert!(!values.take(&value, "a", now));

        let old = values.add("a", now).unwrap();
        assert!(!values.take(&old, "a", now + LIFE));
        let of_other = values.add("b", now).unwrap();
        let first = values.add("a", now).unwrap();
        for i in 1..=MAX_VALUES as u64 {
            values.add("a", now + Duration::from_millis(i)).unwrap();
        }
        assert!(!values.take(&first, "a", now), "the oldest one made place");
        assert!(values.take(&of_other, "b", now), "and only the one of this user");
        assert_eq!(values.0.lock().unwrap().len(), MAX_VALUES);
        values.add("c", now + 2 * LIFE).unwrap();
        assert_eq!(values.0.lock().unwrap().len(), 1);
    }

    #[test]
    fn another_request_has_another_text() {
        let base = ["i", "v", "POST", "/v1/write", "{}"];
        let text = |p: [&str; 5]| text(p[0], p[1], p[2], p[3], p[4].as_bytes());
        for i in 0..base.len() {
            let mut other = base;
            other[i] = "x";
            assert_ne!(text(base), text(other));
        }
    }
}
