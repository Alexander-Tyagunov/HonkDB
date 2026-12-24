//! The people who are signed in.
//!
//! A session has a cookie and proofs, see [`super::proofs`]. A request needs both of them. The token
//! for the database server never goes to the browser.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::Result;

use super::proofs::{Proofs, Signature};
use super::secret::ServerToken;
use crate::token::{hash, hex, random};

/// A session ends after this time without a request.
pub const IDLE: Duration = Duration::from_secs(30 * 60);
/// A session ends after this time in all cases.
pub const LONGEST: Duration = Duration::from_secs(12 * 60 * 60);
/// After this time, the server must say again that the token is good.
pub const LOOK_AGAIN: Duration = Duration::from_secs(60);
/// After this time, an export needs the password again.
const CONFIRMED: Duration = Duration::from_secs(if cfg!(test) { 5 } else { 15 * 60 });
const MOST_FOR_ONE: usize = 10;
const MOST: usize = 10_000;

/// One person at one browser.
pub struct Session {
    pub name: String,
    /// The account when the person signed in.
    pub version: String,
    /// The memory is empty when the last request with it ends.
    pub token: Arc<ServerToken>,
    proofs: Proofs,
    start: Instant,
    used: Instant,
    checked: Instant,
    /// The person typed the password at this time.
    confirmed: Instant,
}

/// What a request needs from its session.
#[derive(Clone)]
pub struct Signed {
    /// The hash of the cookie.
    pub id: String,
    pub name: String,
    pub version: String,
    pub token: Arc<ServerToken>,
    /// The last look at the token is too long ago.
    pub needs_look: bool,
    /// The password is too long ago for an export of all data.
    pub needs_password: bool,
}

/// The two secrets of a new session.
pub struct Issued {
    pub cookie: String,
    pub proof: String,
}

/// It has only hashes of the secrets.
#[derive(Default)]
pub struct Sessions(Mutex<HashMap<String, Session>>);

impl Sessions {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Session>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ends the sessions of everybody.
    pub fn clear(&self) {
        self.lock().clear();
    }

    /// Starts a session with new secrets. The client cannot choose them.
    pub fn start(
        &self,
        name: &str,
        version: String,
        token: ServerToken,
        public: Vec<u8>,
    ) -> Result<Issued> {
        let now = Instant::now();
        let (proofs, proof) = Proofs::new(public, now)?;
        let issued = Issued { cookie: hex(&random::<32>()?), proof };
        let mut all = self.lock();
        all.retain(|_, session| session.is_alive(now));
        let count = all.values().filter(|session| session.name == name).count();
        if count >= MOST_FOR_ONE || all.len() >= MOST {
            let own = |session: &&Session| count < MOST_FOR_ONE || session.name == name;
            let oldest = all.iter().filter(|(_, s)| own(s)).min_by_key(|(_, s)| s.used);
            if let Some(id) = oldest.map(|(id, _)| id.clone()) {
                all.remove(&id);
            }
        }
        let session = Session {
            name: name.into(),
            version,
            token: Arc::new(token),
            proofs,
            start: now,
            used: now,
            checked: now,
            confirmed: now,
        };
        all.insert(hash(&issued.cookie), session);
        Ok(issued)
    }

    /// Finds the session with both secrets, and counts this as a use.
    pub fn find(&self, cookie: &str, proof: &str) -> Option<Signed> {
        self.find_at(cookie, proof, Instant::now())
    }

    fn find_at(&self, cookie: &str, proof: &str, now: Instant) -> Option<Signed> {
        let id = hash(cookie);
        let mut all = self.lock();
        let session = all.get_mut(&id)?;
        if !session.is_alive(now) {
            all.remove(&id);
            return None;
        }
        if !session.proofs.has(proof, now) {
            return None;
        }
        session.used = now;
        Some(Signed {
            id,
            name: session.name.clone(),
            version: session.version.clone(),
            token: Arc::clone(&session.token),
            needs_look: now.saturating_duration_since(session.checked) >= LOOK_AGAIN,
            needs_password: now.saturating_duration_since(session.confirmed) >= CONFIRMED,
        })
    }

    /// Runs a function on the living session of a cookie. The cookie alone gives no data.
    fn with<T>(
        &self,
        cookie: &str,
        work: impl FnOnce(&mut Session, Instant) -> Result<Option<T>>,
    ) -> Result<Option<T>> {
        let (mut all, now) = (self.lock(), Instant::now());
        let session = all.get_mut(&hash(cookie)).filter(|session| session.is_alive(now));
        session.map_or(Ok(None), |session| work(session, now))
    }

    /// Returns a random text for a page that must sign it to continue the session.
    pub fn challenge(&self, cookie: &str) -> Result<Option<String>> {
        self.with(cookie, |session, now| session.proofs.challenge(now).map(Some))
    }

    /// Returns a new proof for a page of the browser that signed in. This is not a use: a page that
    /// nobody touches must not keep its session.
    pub fn resume(&self, cookie: &str, signed: &Signature<'_>) -> Result<Option<String>> {
        self.with(cookie, |session, now| session.proofs.resume(signed, now))
    }

    /// The server said that the token is good.
    pub fn looked(&self, id: &str) {
        if let Some(session) = self.lock().get_mut(id) {
            session.checked = Instant::now();
        }
    }

    /// The person typed the password again.
    pub fn confirm(&self, id: &str) {
        if let Some(session) = self.lock().get_mut(id) {
            session.confirmed = Instant::now();
        }
    }

    pub fn end(&self, id: &str) {
        self.lock().remove(id);
    }

    /// Ends all sessions of a person.
    pub fn end_all(&self, name: &str) {
        self.lock().retain(|_, session| session.name != name);
    }

    /// Removes the sessions that are over, so that their tokens leave the memory.
    pub fn sweep(&self) {
        let now = Instant::now();
        self.lock().retain(|_, session| session.is_alive(now));
    }
}

impl Session {
    fn is_alive(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.used) < IDLE
            && now.saturating_duration_since(self.start) < LONGEST
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use zeroize::Zeroizing;

    use super::*;

    fn token() -> ServerToken {
        ServerToken::new(Zeroizing::new("lob_1".into())).unwrap()
    }

    /// WEB-07
    #[test]
    fn a_session_ends_without_use_and_after_its_longest_time() {
        let sessions = Sessions::default();
        let one = sessions.start("anna", "1".into(), token(), Vec::new()).unwrap();
        let start = Instant::now();
        // The page gets a new proof in time.
        let find = |after| {
            let now = start + after;
            let proof = sessions.lock().values_mut().next()?.proofs.add(now).unwrap();
            sessions.find_at(&one.cookie, &proof, now)
        };
        let step = IDLE - Duration::from_secs(1);
        let mut at = Duration::ZERO;
        while at + step < LONGEST {
            at += step;
            assert!(find(at).is_some(), "{at:?}");
        }
        assert!(find(LONGEST).is_none());
        let two = sessions.start("anna", "1".into(), token(), Vec::new()).unwrap();
        let later = Instant::now() + IDLE + Duration::from_secs(1);
        assert!(sessions.find_at(&two.cookie, &two.proof, later).is_none());
        assert!(sessions.find(&two.cookie, &two.proof).is_none(), "it is gone, and not only late");
    }

    /// WEB-23
    #[test]
    fn an_export_needs_the_password_again_after_some_time() {
        let sessions = Sessions::default();
        let one = sessions.start("anna", "1".into(), token(), Vec::new()).unwrap();
        let needs = || sessions.find(&one.cookie, &one.proof).unwrap().needs_password;
        assert!(!needs());
        for session in sessions.lock().values_mut() {
            session.confirmed = session.confirmed.checked_sub(CONFIRMED).unwrap();
        }
        assert!(needs());
        sessions.confirm(&hash(&one.cookie));
        assert!(!needs());
    }

    /// WEB-07, WEB-26
    #[test]
    fn a_new_proof_does_not_make_a_session_longer() {
        use crate::web::proofs::Browser;

        let (sessions, browser) = (Sessions::default(), Browser::new());
        let one = sessions.start("anna", "1".into(), token(), browser.public()).unwrap();
        let used = || sessions.lock().values().next().unwrap().used;
        let before = used();
        let challenge = sessions.challenge(&one.cookie).unwrap().unwrap();
        let (origin, signature) = ("http://a", browser.sign("http://a", &challenge));
        let signed = Signature { origin, challenge: &challenge, signature: &signature };
        assert!(sessions.resume(&one.cookie, &signed).unwrap().is_some());
        assert_eq!(used(), before);
    }

    /// WEB-26
    #[test]
    fn a_request_needs_both_secrets_of_one_session() {
        let sessions = Sessions::default();
        let one = sessions.start("anna", "1".into(), token(), Vec::new()).unwrap();
        let two = sessions.start("bo", "1".into(), token(), Vec::new()).unwrap();
        assert!(sessions.find(&one.cookie, &one.proof).is_some());
        for (cookie, proof) in [
            (&one.cookie, &two.proof),
            (&two.cookie, &one.proof),
            (&one.proof, &one.cookie),
            (&one.cookie, &String::new()),
            (&String::new(), &one.proof),
        ] {
            assert!(sessions.find(cookie, proof).is_none());
        }
    }

    #[test]
    fn one_person_has_a_limited_number_of_sessions() {
        let sessions = Sessions::default();
        let other = sessions.start("bo", "1".into(), token(), Vec::new()).unwrap();
        let all: Vec<_> = (0..=MOST_FOR_ONE)
            .map(|_| sessions.start("anna", "1".into(), token(), Vec::new()).unwrap())
            .collect();
        let alive = all.iter().filter(|s| sessions.find(&s.cookie, &s.proof).is_some()).count();
        assert_eq!(alive, MOST_FOR_ONE);
        assert!(sessions.find(&other.cookie, &other.proof).is_some());
    }

    /// WEB-18
    #[test]
    fn the_token_leaves_the_memory_with_its_session() {
        let sessions = Sessions::default();
        let one = sessions.start("anna", "1".into(), token(), Vec::new()).unwrap();
        let signed = sessions.find(&one.cookie, &one.proof).unwrap();
        let weak = Arc::downgrade(&signed.token);
        assert_eq!(format!("{:?}", signed.token), "ServerToken(hidden)");
        sessions.end(&signed.id);
        drop(signed);
        // `Zeroizing` writes zeros when the last owner is gone.
        assert!(weak.upgrade().is_none());
    }
}
