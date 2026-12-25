//! The key of a write, so that a client without an answer can send the same write again.
//!
//! The file gets only hashes. Nobody can use them as a token or as a key. The hash of the request also
//! needs the key, so nobody can test a guess of the request.

use std::time::Duration;

use aws_lc_rs::digest::{Context, SHA256};
use aws_lc_rs::hmac;
use hyper::header::{HeaderMap, HeaderName};
use lobster_core::RequestKey;

use super::errors::Code;
use super::route::{Reply, Route, Step};
use crate::changes::Once;
use crate::token::Token;

const IDEMPOTENCY_KEY: HeaderName = HeaderName::from_static("idempotency-key");
/// 22 of the characters have 128 bits.
const MIN_KEY: usize = 22;
const MAX_KEY: usize = 64;
/// A client with too many keys waits for the end of the first one, which can take an hour.
const FULL_WAIT: Duration = Duration::from_secs(60);

/// The key of a request, before the server has its body.
pub struct Key {
    client: [u8; 16],
    key: [u8; 16],
    /// The random text of the client. It is never in the file.
    secret: hmac::Key,
}

impl Key {
    /// Reads the header. `has_place` is `false` when the file cannot keep keys.
    pub fn read(
        headers: &HeaderMap,
        route: Route,
        token: Option<&Token>,
        has_place: bool,
    ) -> Step<Option<Self>> {
        let mut values = headers.get_all(IDEMPOTENCY_KEY).iter();
        let Some(value) = values.next() else { return Ok(None) };
        let refuse = |message: &str| Err(Reply::error(Code::INVALID_REQUEST, message));
        let is_valid = (MIN_KEY..=MAX_KEY).contains(&value.len())
            && value.as_bytes().iter().all(|c| c.is_ascii_alphanumeric() || b"-_".contains(c));
        if values.next().is_some() || !is_valid {
            return refuse(
                "Idempotency-Key must be there one time, with 22 to 64 of the characters A-Z, \
                 a-z, 0-9, - and _",
            );
        }
        // Without this error, a client would believe that it can repeat the request.
        let Some(token) = token.filter(|_| matches!(route, Route::Write | Route::Load)) else {
            return refuse("Idempotency-Key works only with /v1/write and /v1/load");
        };
        if !has_place {
            return refuse("this file has an old format, which cannot keep an Idempotency-Key");
        }
        Ok(Some(Self {
            client: half(&[b"client", token.sha256.as_bytes()]),
            key: half(&[b"key", value.as_bytes()]),
            secret: hmac::Key::new(hmac::HMAC_SHA256, value.as_bytes()),
        }))
    }

    /// Adds the request to the key. No other header changes what a write does.
    pub fn of(self, route: Route, body: &[u8]) -> RequestKey {
        let mut hashing = self.start(route);
        hashing.add(body);
        hashing.end()
    }

    /// The same as [`Key::of`] for a body that arrives in parts.
    pub fn start(&self, route: Route) -> Hashing {
        let mut context = hmac::Context::with_key(&self.secret);
        // An address has no zero byte.
        for part in [route.rules().0.as_bytes(), &[0]] {
            context.update(part);
        }
        Hashing { client: self.client, key: self.key, context }
    }
}

/// A key while the body of its request arrives.
pub struct Hashing {
    client: [u8; 16],
    key: [u8; 16],
    context: hmac::Context,
}

impl Hashing {
    pub fn add(&mut self, part: &[u8]) {
        self.context.update(part);
    }

    pub fn end(self) -> RequestKey {
        let mut request = [0; 32];
        request.copy_from_slice(self.context.sign().as_ref());
        RequestKey { client: self.client, key: self.key, request }
    }
}

/// Between two parts is a zero byte. Only the last part can have one too, so other parts give
/// another hash.
fn hash(parts: &[&[u8]]) -> [u8; 32] {
    let mut context = Context::new(&SHA256);
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            context.update(&[0]);
        }
        context.update(part);
    }
    let mut hash = [0; 32];
    hash.copy_from_slice(context.finish().as_ref());
    hash
}

fn half(parts: &[&[u8]]) -> [u8; 16] {
    let mut half = [0; 16];
    half.copy_from_slice(&hash(parts)[..16]);
    half
}

/// The answer to a write with a key.
pub fn reply<T>(once: Once<T>, answer: impl FnOnce(T) -> Reply) -> Step<Reply> {
    match once {
        Once::New(value) => Ok(answer(value)),
        Once::Repeated(value) => {
            let mut reply = answer(value);
            reply.extra.is_replay = true;
            Ok(reply)
        }
        Once::OtherRequest => {
            let message = "the Idempotency-Key belongs to another request, and nothing was saved";
            Err(Reply::error(Code::KEY_REUSED, message).hint("make a new key for each write"))
        }
        Once::Full => {
            let message = "this token has too many writes with a key, and nothing was saved";
            let hint = "a key needs its place for 70 minutes. Put more records into one write";
            Err(Reply::error(Code::BUSY, message).hint(hint).wait(FULL_WAIT))
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use hyper::header::HeaderValue;

    use super::*;

    fn token(sha256: &str) -> Token {
        let text = format!(r#"{{"name":"a","role":"write","sha256":"{sha256}","last_day":null}}"#);
        serde_json::from_str(&text).unwrap()
    }

    fn read(values: &[&str], route: Route, token: &Token) -> Result<Option<Key>, u16> {
        let mut headers = HeaderMap::new();
        for value in values {
            headers.append(IDEMPOTENCY_KEY, HeaderValue::from_str(value).unwrap());
        }
        Key::read(&headers, route, Some(token), true).map_err(|reply| reply.status.as_u16())
    }

    #[test]
    fn a_key_has_one_form() {
        let token = token("12");
        assert!(read(&[], Route::Write, &token).unwrap().is_none());
        for good in ["a".repeat(22), "Z".repeat(64), "-_09azAZ-_09azAZ-_09azAZ".to_owned()] {
            assert!(read(&[&good], Route::Write, &token).unwrap().is_some(), "{good}");
            assert!(read(&[&good], Route::Load, &token).unwrap().is_some(), "{good}");
            assert_eq!(read(&[&good], Route::Query, &token).err(), Some(400));
            assert_eq!(read(&[&good], Route::PutFile, &token).err(), Some(400));
            assert_eq!(read(&[&good, &good], Route::Write, &token).err(), Some(400));
        }
        let quotes = "\"".repeat(30);
        for bad in ["", &"a".repeat(21), &"a".repeat(65), &"a b".repeat(10), &quotes] {
            assert_eq!(read(&[bad], Route::Write, &token).err(), Some(400), "{bad}");
        }
    }

    #[test]
    fn a_file_with_an_old_format_takes_no_key() {
        let mut headers = HeaderMap::new();
        assert!(Key::read(&headers, Route::Write, Some(&token("1")), false).is_ok());
        headers.append(IDEMPOTENCY_KEY, HeaderValue::from_static("0123456789012345678901"));
        assert!(Key::read(&headers, Route::Write, Some(&token("1")), false).is_err());
    }

    #[test]
    fn each_part_changes_the_hash() {
        let text = "a".repeat(22);
        let of = |text: &str, sha256: &str, route: Route, body: &[u8]| {
            read(&[text], Route::Write, &token(sha256)).unwrap().unwrap().of(route, body)
        };
        let one = of(&text, "12", Route::Write, b"{}");
        assert_eq!(one, of(&text, "12", Route::Write, b"{}"));
        let two = of(&text, "13", Route::Write, b"{}");
        assert!(one.client != two.client && one.key == two.key);
        assert_ne!(one.request, of(&text, "12", Route::Write, b"{} ").request);
        assert_ne!(one.request, of(&text, "12", Route::Load, b"{}").request);
        // The parts of a body give the same key as the whole body.
        for parts in [&[&b"{"[..], b"}"][..], &[b"", b"{}", b""]] {
            let mut hashing =
                read(&[&text], Route::Write, &token("12")).unwrap().unwrap().start(Route::Write);
            parts.iter().for_each(|part| hashing.add(part));
            assert_eq!(one, hashing.end());
        }
        // Without the key, nobody can compute the hash of a request that they guess.
        let other = of(&"b".repeat(22), "12", Route::Write, b"{}");
        assert!(one.key != other.key && one.request != other.request);
        for guess in [&[&b"{}"[..]][..], &[Route::Write.rules().0.as_bytes(), b"{}"]] {
            assert_ne!(one.request, hash(guess));
        }
    }
}
