//! Makes guessing slow, without a way to lock a person out.
//!
//! Each wrong password makes the next try for this name wait longer. A stranger who guesses at the
//! name of a person would make this person wait too. Thus a browser that signed in once gets a cookie,
//! which is valid only for this name, and has its own waiting time.
//!
//! There is no count for an address: all browsers of this computer have the same one, so one program
//! could stop everybody. The places in `api::Lane` limit the checks of all names together.
//!
//! All times here are from the clock that nobody can set, see [`super::clock::Moment::steady`].

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use aws_lc_rs::hmac::{HMAC_SHA256, Key, sign, verify};

use super::clock::Clock;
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
    next: Duration,
    last: Duration,
}

#[derive(Default)]
pub struct Throttle {
    all: Mutex<HashMap<Who, Count>>,
    clock: Clock,
}

impl Throttle {
    pub fn new(clock: Clock) -> Self {
        Self { all: Mutex::default(), clock }
    }

    /// Counts a try before the password is checked, so that many tries at the same time do not all
    /// pass. Returns the time to wait when it is too early, or when the clock gives no time.
    pub fn enter(&self, who: &Who) -> Result<(), Duration> {
        let mut all = self.lock();
        let now = self.clock.now().steady().ok_or(LONGEST)?;
        let next = all.get(who).map(|count| count.next.saturating_sub(now));
        if let Some(wait) = next.filter(|wait| !wait.is_zero()) {
            return Err(wait);
        }
        if all.len() >= MOST {
            all.retain(|_, count| now.saturating_sub(count.last) < FORGET);
        }
        if all.len() >= MOST {
            // Many invented names must not push out the ones that somebody guesses at.
            all.retain(|_, count| count.wrong > 1);
        }
        if all.len() >= MOST && !all.contains_key(who) {
            return Ok(());
        }
        let count = all.entry(who.clone()).or_insert(Count { wrong: 0, next: now, last: now });
        if now.saturating_sub(count.last) >= FORGET {
            count.wrong = 0;
        }
        count.wrong = count.wrong.saturating_add(1);
        count.last = now;
        if count.wrong >= FREE {
            let seconds = 1_u64 << (count.wrong - FREE).min(6);
            count.next = now + Duration::from_secs(seconds).min(LONGEST);
        }
        Ok(())
    }

    /// The password was correct.
    pub fn succeed(&self, who: &Who) {
        self.lock().remove(who);
    }

    /// The server was too busy to look at the password, so this was not a try.
    pub fn cancel(&self, who: &Who) {
        if let Some(count) = self.lock().get_mut(who) {
            count.wrong = count.wrong.saturating_sub(1);
            count.next = count.last;
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<Who, Count>> {
        self.all.lock().unwrap_or_else(PoisonError::into_inner)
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
    use crate::web::clock::Hands;

    /// WEB-05
    #[test]
    fn guesses_get_slow_but_a_known_browser_does_not_wait_for_them() {
        let hands = Hands::still();
        let throttle = Throttle::new(hands.clock());
        let stranger = Who::Name("anna".into());
        let mut tries = 0;
        let mut now = Duration::ZERO;
        while now < Duration::from_secs(24 * 60 * 60) {
            match throttle.enter(&stranger) {
                Ok(()) => tries += 1,
                Err(wait) => {
                    assert!(wait <= LONGEST);
                    now += wait;
                    hands.at(now);
                }
            }
        }
        assert!(tries < 1500, "{tries} guesses in a day");
        let _ = throttle.enter(&stranger);
        assert!(throttle.enter(&stranger).is_err());
        assert!(throttle.enter(&Who::Browser("b".into())).is_ok());
    }

    /// WEB-05: somebody sets the time of the computer.
    #[test]
    fn the_time_of_day_does_not_change_a_wait() {
        let year = 365 * 24 * 60 * 60;
        let hands = Hands::still();
        let throttle = Throttle::new(hands.clock());
        let anna = Who::Name("anna".into());
        for _ in 0..FREE {
            throttle.enter(&anna).unwrap();
        }
        let wait = throttle.enter(&anna).unwrap_err();
        for day in [Some(year), Some(-year), None] {
            hands.set(Some(0), day);
            assert_eq!(throttle.enter(&anna), Err(wait), "{day:?}");
        }
        // Without a time, nobody knows if the wait is over.
        hands.set(None, Some(year));
        assert_eq!(throttle.enter(&anna), Err(LONGEST));
        assert_eq!(throttle.enter(&Who::Name("bo".into())), Err(LONGEST));
        // The wait ends after its real time, and the next one is longer: nothing is forgotten.
        hands.set(Some(wait.as_secs().try_into().unwrap()), Some(-year));
        throttle.enter(&anna).unwrap();
        assert!(throttle.enter(&anna).unwrap_err() > wait);
    }

    #[test]
    fn a_busy_server_does_not_count_as_a_wrong_password() {
        let throttle = Throttle::new(Hands::still().clock());
        let anna = Who::Name("anna".into());
        for _ in 0..100 {
            throttle.enter(&anna).unwrap();
            throttle.cancel(&anna);
        }
        for _ in 0..FREE {
            throttle.enter(&anna).unwrap();
        }
        assert!(throttle.enter(&anna).is_err());
    }

    #[test]
    fn invented_names_do_not_fill_the_memory_or_free_a_name() {
        let throttle = Throttle::new(Hands::still().clock());
        let anna = Who::Name("anna".into());
        for _ in 0..FREE {
            throttle.enter(&anna).unwrap();
        }
        for i in 0..MOST + 100 {
            let _ = throttle.enter(&Who::Name(format!("n{i}")));
        }
        assert!(throttle.lock().len() <= MOST);
        assert!(throttle.enter(&anna).is_err());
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
