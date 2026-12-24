//! Makes guessing slow, without a way to lock a person out.
//!
//! Each wrong password makes the next try for this name wait longer. A stranger who guesses at the
//! name of a person would make this person wait too. Thus a browser that signed in once gets a cookie,
//! which is valid only for this name, and has its own waiting time.
//!
//! There is no count for an address: all browsers of this computer have the same one, so one program
//! could stop everybody. The places in `api::Lane` limit the checks of all names together.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use aws_lc_rs::hmac::{HMAC_SHA256, Key, sign, verify};

use crate::token::hex;

/// So many wrong passwords are free, because people make mistakes.
const FREE: u32 = 5;
/// Nobody waits longer than this for the next try.
pub const LONGEST: Duration = Duration::from_secs(60);
/// After this time without a try, the wrong passwords are forgotten.
const FORGET: Duration = Duration::from_secs(60 * 60);
const MOST: usize = 20_000;

/// Who tries.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Who {
    Name(String),
    /// A browser that signed in with this name before.
    Browser(String),
}

struct Count {
    wrong: u32,
    next: Instant,
    last: Instant,
}

#[derive(Default)]
pub struct Throttle(Mutex<HashMap<Who, Count>>);

impl Throttle {
    /// Counts a try before the password is checked, so that many tries at the same time do not all
    /// pass. Returns the time to wait when it is too early.
    pub fn enter(&self, who: &[Who]) -> Result<(), Duration> {
        self.enter_at(who, Instant::now())
    }

    fn enter_at(&self, who: &[Who], now: Instant) -> Result<(), Duration> {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let wait = |one: &Who| all.get(one).map(|count| count.next.saturating_duration_since(now));
        let longest = who.iter().filter_map(wait).max().unwrap_or_default();
        if !longest.is_zero() {
            return Err(longest);
        }
        if all.len() + who.len() > MOST {
            all.retain(|_, count| now.saturating_duration_since(count.last) < FORGET);
        }
        if all.len() + who.len() > MOST {
            // Many invented names must not push out the ones that somebody guesses at.
            all.retain(|_, count| count.wrong > 1);
        }
        for one in who {
            if all.len() >= MOST && !all.contains_key(one) {
                continue;
            }
            let count = all.entry(one.clone()).or_insert(Count { wrong: 0, next: now, last: now });
            if now.saturating_duration_since(count.last) >= FORGET {
                count.wrong = 0;
            }
            count.wrong = count.wrong.saturating_add(1);
            count.last = now;
            if count.wrong >= FREE {
                let seconds = 1_u64 << (count.wrong - FREE).min(6);
                count.next = now + Duration::from_secs(seconds).min(LONGEST);
            }
        }
        Ok(())
    }

    /// The password was correct.
    pub fn succeed(&self, who: &[Who]) {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        for one in who {
            all.remove(one);
        }
    }

    /// The server was too busy to look at the password, so this was not a try.
    pub fn cancel(&self, who: &[Who]) {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        for one in who {
            if let Some(count) = all.get_mut(one) {
                count.wrong = count.wrong.saturating_sub(1);
                count.next = count.last;
            }
        }
    }
}

/// The text of the cookie for a browser that signed in as `name`.
pub fn known_browser(key: &[u8], name: &str, id: &[u8; 16]) -> String {
    let id = hex(id);
    let tag = sign(&Key::new(HMAC_SHA256, key), format!("{id}\0{name}").as_bytes());
    format!("{id}.{}", hex(tag.as_ref()))
}

/// Returns the id of a browser when its cookie is for this name.
pub fn browser_of(key: &[u8], name: &str, cookie: &str) -> Option<String> {
    let (id, tag) = cookie.split_once('.')?;
    if id.len() != 32 || tag.len() != 64 || !tag.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let pairs = (0..32).map(|i| u8::from_str_radix(&tag[2 * i..2 * i + 2], 16).ok());
    let tag: Vec<u8> = pairs.collect::<Option<_>>()?;
    verify(&Key::new(HMAC_SHA256, key), format!("{id}\0{name}").as_bytes(), &tag).ok()?;
    Some(id.to_owned())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    /// WEB-05
    #[test]
    fn guesses_get_slow_but_a_known_browser_does_not_wait_for_them() {
        let (throttle, mut now) = (Throttle::default(), Instant::now());
        let stranger = [Who::Name("anna".into())];
        let mut tries = 0;
        let end = now + Duration::from_secs(24 * 60 * 60);
        while now < end {
            match throttle.enter_at(&stranger, now) {
                Ok(()) => tries += 1,
                Err(wait) => {
                    assert!(wait <= LONGEST);
                    now += wait;
                }
            }
        }
        assert!(tries < 1500, "{tries} guesses in a day");
        let _ = throttle.enter_at(&stranger, now);
        assert!(throttle.enter_at(&stranger, now).is_err());
        assert!(throttle.enter_at(&[Who::Browser("b".into())], now).is_ok());
    }

    #[test]
    fn a_busy_server_does_not_count_as_a_wrong_password() {
        let (throttle, now) = (Throttle::default(), Instant::now());
        let anna = [Who::Name("anna".into())];
        for _ in 0..100 {
            throttle.enter_at(&anna, now).unwrap();
            throttle.cancel(&anna);
        }
        for _ in 0..FREE {
            throttle.enter_at(&anna, now).unwrap();
        }
        assert!(throttle.enter_at(&anna, now).is_err());
    }

    #[test]
    fn invented_names_do_not_fill_the_memory_or_free_a_name() {
        let (throttle, now) = (Throttle::default(), Instant::now());
        let anna = [Who::Name("anna".into())];
        for _ in 0..FREE {
            throttle.enter_at(&anna, now).unwrap();
        }
        for i in 0..MOST + 100 {
            let _ = throttle.enter_at(&[Who::Name(format!("n{i}"))], now);
        }
        assert!(throttle.0.lock().unwrap().len() <= MOST);
        assert!(throttle.enter_at(&anna, now).is_err());
    }

    #[test]
    fn the_cookie_of_a_browser_is_for_one_name() {
        let cookie = known_browser(b"key", "anna", &[7; 16]);
        assert_eq!(browser_of(b"key", "anna", &cookie), Some("07".repeat(16)));
        assert_eq!(browser_of(b"key", "bo", &cookie), None);
        assert_eq!(browser_of(b"other", "anna", &cookie), None);
        for wrong in ["", ".", "a.b", &cookie[1..], &cookie.replace('.', "")] {
            assert_eq!(browser_of(b"key", "anna", wrong), None);
        }
        let wide = format!("{}.{}", "0".repeat(32), "é".repeat(32));
        assert_eq!(browser_of(b"key", "anna", &wide), None);
    }
}
