//! The people who are signed in.
//!
//! A session has a cookie and proofs, see [`super::proofs`]. A request needs both of them. The token
//! for the database server never goes to the browser.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::Result;
use tokio::sync::watch;

use super::clock::{Clock, Moment};
use super::home::message::Given;
use super::proofs::{Proofs, Signature};
use super::secret::ServerToken;
use crate::token::{hash, hex, random};

/// A session ends after this time without a request.
pub const IDLE: Duration = Duration::from_secs(30 * 60);
/// A session ends after this time in all cases.
pub const LONGEST: Duration = Duration::from_secs(12 * 60 * 60);
/// After this time, the server must say again that the token is good.
pub const LOOK_AGAIN: Duration = Duration::from_secs(60);
/// The same when a page asks if its session is over. Several tabs can ask at one time.
const LOOK_AGAIN_FOR_PAGE: Duration = Duration::from_secs(if cfg!(test) { 0 } else { 5 });
/// After this time, an export needs the password again.
const CONFIRMED: Duration = Duration::from_secs(if cfg!(test) { 5 } else { 15 * 60 });
const MOST_FOR_ONE: usize = 10;
const MOST: usize = 10_000;

/// One person at one browser.
pub struct Session {
    pub name: String,
    /// The account when the person signed in.
    pub version: String,
    /// The sign-in at the start page that this session comes from, see [`super::home`].
    sign_in: Option<String>,
    /// What the token permitted when the person signed in.
    rights: String,
    /// The memory is empty when the last request with it ends.
    pub token: Arc<ServerToken>,
    proofs: Proofs,
    start: Moment,
    used: Moment,
    checked: Moment,
    /// The person typed the password at this time.
    confirmed: Moment,
    /// It goes away with the session, whatever ends it, and each [`End`] sees that.
    alive: watch::Sender<()>,
}

/// Sees at once when a session is not in the list any more.
#[derive(Clone)]
pub struct End(watch::Receiver<()>);

impl End {
    pub async fn wait(mut self) {
        // Nobody sends a value, so this returns only when the sender is gone.
        let _ = self.0.changed().await;
    }

    pub fn is_over(&self) -> bool {
        self.0.has_changed().is_err()
    }
}

/// What a request needs from its session.
#[derive(Clone)]
pub struct Signed {
    /// The hash of the cookie.
    pub id: String,
    pub name: String,
    pub version: String,
    pub rights: String,
    pub sign_in: Option<String>,
    pub token: Arc<ServerToken>,
    /// The time since the sign-in.
    pub age: Duration,
    /// The time since the last use, also at another database of the same sign-in.
    pub idle: Duration,
    /// The last look at the token is too long ago.
    pub needs_look: bool,
    /// The password is too long ago for an export of all data.
    pub needs_password: bool,
    pub end: End,
}

/// The two secrets of a new session.
pub struct Issued {
    pub cookie: String,
    pub proof: String,
}

/// The value that names the session of a cookie to its pages. All tabs of a browser share the cookie,
/// so another person can sign in while a page still has the data of the last one. The page compares
/// this value, and each of its requests repeats it.
///
/// It gives no access. It comes from the hash of the cookie, with a text that nothing else uses, so
/// that nobody can get the cookie or the name in the list of sessions from it. No log has it.
pub fn session_value(cookie: &str) -> String {
    hash(&format!("honk web session id v1\0{}", hash(cookie)))
}

/// It has only hashes of the secrets.
#[derive(Default)]
pub struct Sessions {
    all: Mutex<HashMap<String, Session>>,
    clock: Clock,
}

impl Sessions {
    pub fn new(clock: Clock) -> Self {
        Self { all: Mutex::default(), clock }
    }

    /// The time comes after the lock, so it is never before a time in the list.
    fn lock(&self) -> (MutexGuard<'_, HashMap<String, Session>>, Moment) {
        let all = self.all.lock().unwrap_or_else(PoisonError::into_inner);
        (all, self.clock.now())
    }

    /// Ends the sessions of everybody.
    pub fn clear(&self) {
        self.lock().0.clear();
    }

    /// Starts a session with new secrets. The client cannot choose them. With `given`, the session belongs to
    /// a sign-in at the start page, and it is as old as this sign-in.
    pub fn start(
        &self,
        name: &str,
        version: String,
        rights: String,
        token: ServerToken,
        public: Vec<u8>,
        given: Option<&Given>,
    ) -> Result<Issued> {
        let (mut all, now) = self.lock();
        let (proofs, proof) = Proofs::new(public, now)?;
        let issued = Issued { cookie: hex(&random::<32>()?), proof };
        all.retain(|_, session| session.is_alive(now));
        let count = all.values().filter(|session| session.name == name).count();
        if count >= MOST_FOR_ONE || all.len() >= MOST {
            let own = |session: &&Session| count < MOST_FOR_ONE || session.name == name;
            let oldest = all.iter().filter(|(_, s)| own(s)).min_by_key(|(_, s)| s.used.steady());
            if let Some(id) = oldest.map(|(id, _)| id.clone()) {
                all.remove(&id);
            }
        }
        let start = given.map_or(now, |given| given.start);
        let session = Session {
            name: name.into(),
            sign_in: given.map(|given| given.sign_in.clone()),
            version,
            rights,
            token: Arc::new(token),
            proofs,
            start,
            used: now,
            checked: now,
            confirmed: start,
            alive: watch::Sender::new(()),
        };
        all.insert(hash(&issued.cookie), session);
        Ok(issued)
    }

    /// Finds the session with both secrets, and counts this as a use.
    pub fn find(&self, cookie: &str, proof: &str) -> Option<Signed> {
        let id = hash(cookie);
        let (mut all, now) = self.lock();
        let session = all.get_mut(&id)?;
        if !session.is_alive(now) {
            all.remove(&id);
            return None;
        }
        if !session.proofs.has(proof, now) {
            return None;
        }
        session.used = now;
        Some(session.signed(id, now, LOOK_AGAIN))
    }

    /// Finds the session of a page that asks if it is over. This is not a use. The result is not for
    /// a request with data: the cookie alone gives none.
    pub fn peek(&self, cookie: &str) -> Option<Signed> {
        self.peek_at(&hash(cookie))
    }

    /// The same for [`Signed::id`], while the server works for a request.
    pub fn peek_at(&self, id: &str) -> Option<Signed> {
        let (all, now) = self.lock();
        let session = all.get(id).filter(|session| session.is_alive(now))?;
        Some(session.signed(id.to_owned(), now, LOOK_AGAIN_FOR_PAGE))
    }

    /// Runs a function on the living session of a cookie. The cookie alone gives no data.
    fn with<T>(
        &self,
        cookie: &str,
        work: impl FnOnce(&mut Session, Moment) -> Result<Option<T>>,
    ) -> Result<Option<T>> {
        let (mut all, now) = self.lock();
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

    /// The time for [`Self::looked`] and [`Self::confirm`]. Take it before the question: the computer
    /// can sleep before the answer is here.
    pub fn now(&self) -> Moment {
        self.clock.now()
    }

    /// The server said that the token is good, to a question from the time `asked`.
    pub fn looked(&self, id: &str, asked: Moment) {
        if let Some(session) = self.lock().0.get_mut(id) {
            session.checked = asked;
        }
    }

    /// The person typed the password again at the time `typed`.
    pub fn confirm(&self, id: &str, typed: Moment) {
        if let Some(session) = self.lock().0.get_mut(id) {
            session.confirmed = typed;
        }
    }

    pub fn end(&self, id: &str) {
        self.lock().0.remove(id);
    }

    /// Ends all sessions of a person.
    pub fn end_all(&self, name: &str) {
        self.lock().0.retain(|_, session| session.name != name);
    }

    /// Ends all sessions of a sign-in at the start page.
    pub fn end_of(&self, sign_in: &str) {
        self.lock().0.retain(|_, session| session.sign_in.as_deref() != Some(sign_in));
    }

    /// Somebody used a page with this sign-in at another database.
    pub fn used_at(&self, sign_in: &str, at: Moment) {
        let (mut all, now) = self.lock();
        for session in all.values_mut().filter(|one| one.sign_in.as_deref() == Some(sign_in)) {
            session.used = session.used.or_later(at, now);
        }
    }

    /// The person permitted exports at the start page at the time `at`.
    pub fn confirm_of(&self, sign_in: &str, at: Moment) {
        let (mut all, now) = self.lock();
        for session in all.values_mut().filter(|one| one.sign_in.as_deref() == Some(sign_in)) {
            session.confirmed = session.confirmed.or_later(at, now);
        }
    }

    /// The last use of each sign-in at the start page.
    pub fn uses(&self) -> HashMap<String, Moment> {
        let (all, now) = self.lock();
        let mut uses = HashMap::<String, Moment>::new();
        for session in all.values() {
            if let Some(sign_in) = &session.sign_in {
                let used = uses.entry(sign_in.clone()).or_insert(session.used);
                *used = used.or_later(session.used, now);
            }
        }
        uses
    }

    /// Removes the sessions that are over, so that their tokens leave the memory.
    pub fn sweep(&self) {
        let (mut all, now) = self.lock();
        all.retain(|_, session| session.is_alive(now));
    }
}

impl Session {
    fn is_alive(&self, now: Moment) -> bool {
        self.used.is_within(IDLE, now) && self.start.is_within(LONGEST, now)
    }

    fn signed(&self, id: String, now: Moment, look_again: Duration) -> Signed {
        Signed {
            id,
            name: self.name.clone(),
            version: self.version.clone(),
            rights: self.rights.clone(),
            sign_in: self.sign_in.clone(),
            token: Arc::clone(&self.token),
            age: self.start.elapsed(now).unwrap_or(LONGEST),
            idle: self.used.elapsed(now).unwrap_or(IDLE),
            needs_look: !self.checked.is_within(look_again, now),
            needs_password: !self.confirmed.is_within(CONFIRMED, now),
            end: End(self.alive.subscribe()),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use zeroize::Zeroizing;

    use super::*;
    use crate::web::clock::Hands;
    use crate::web::proofs::{Browser, PROOF_TIME};

    fn begin(sessions: &Sessions, name: &str, public: Vec<u8>) -> Issued {
        let token = ServerToken::new(Zeroizing::new("hnk_1".into())).unwrap();
        sessions.start(name, "1".into(), "write".into(), token, public, None).unwrap()
    }

    /// The page gets a new proof in time, so only the session can be over.
    fn is_found(sessions: &Sessions, one: &Issued) -> bool {
        let (mut all, now) = sessions.lock();
        let Some(session) = all.values_mut().next() else { return false };
        let proof = session.proofs.add(now).unwrap();
        drop(all);
        sessions.find(&one.cookie, &proof).is_some()
    }

    fn seconds(time: Duration) -> i64 {
        time.as_secs().try_into().unwrap()
    }

    /// WEB-07
    #[test]
    fn a_session_ends_without_use_and_after_its_longest_time() {
        let hands = Hands::still();
        let sessions = Sessions::new(hands.clock());
        let one = begin(&sessions, "anna", Vec::new());
        let step = IDLE - Duration::from_secs(1);
        let mut at = Duration::ZERO;
        while at + step < LONGEST {
            at += step;
            hands.at(at);
            assert!(is_found(&sessions, &one), "{at:?}");
        }
        hands.at(LONGEST);
        assert!(!is_found(&sessions, &one));

        hands.at(Duration::ZERO);
        let two = begin(&sessions, "anna", Vec::new());
        hands.at(IDLE);
        assert!(!is_found(&sessions, &two));
        hands.at(Duration::ZERO);
        assert!(!is_found(&sessions, &two), "it is gone, and not only late");
    }

    /// WEB-07: a night of sleep, or somebody who sets the clock.
    #[test]
    fn one_clock_is_enough_to_end_a_session() {
        let (night, idle) = (13 * 60 * 60, seconds(IDLE));
        for (steady, day, is_alive) in [
            (Some(0), Some(night), false),
            (Some(night), Some(0), false),
            (Some(night), Some(-night), false),
            (None, Some(0), false),
            (Some(0), None, false),
            (Some(idle - 1), Some(-night), true),
            (Some(idle), Some(-night), false),
        ] {
            let hands = Hands::still();
            let sessions = Sessions::new(hands.clock());
            let one = begin(&sessions, "anna", Vec::new());
            hands.set(steady, day);
            assert_eq!(sessions.peek(&one.cookie).is_some(), is_alive, "{steady:?} {day:?}");
            let challenge = sessions.challenge(&one.cookie).unwrap();
            assert_eq!(challenge.is_some(), is_alive, "{steady:?} {day:?}");
            sessions.sweep();
            assert_eq!(sessions.lock().0.len(), usize::from(is_alive), "the token is gone");
            assert_eq!(is_found(&sessions, &one), is_alive, "{steady:?} {day:?}");
        }
    }

    /// WEB-09, WEB-23, WEB-26: the look at the token, the proof, and the password for an export.
    #[test]
    fn one_clock_is_enough_to_end_all_that_a_session_permits() {
        for is_day in [false, true] {
            let hands = Hands::still();
            let sessions = Sessions::new(hands.clock());
            let one = begin(&sessions, "anna", Vec::new());
            let set = |by| {
                let (steady, day) = if is_day { (0, by) } else { (by, 0) };
                hands.set(Some(steady), Some(day));
            };
            let found = || sessions.find(&one.cookie, &one.proof);
            set(seconds(CONFIRMED) - 1);
            assert!(!found().unwrap().needs_password);
            set(seconds(CONFIRMED));
            assert!(found().unwrap().needs_password);
            set(seconds(LOOK_AGAIN) - 1);
            assert!(!found().unwrap().needs_look);
            set(seconds(LOOK_AGAIN));
            assert!(found().unwrap().needs_look);
            set(seconds(PROOF_TIME) - 1);
            assert!(found().is_some());
            set(seconds(PROOF_TIME));
            assert!(found().is_none());
            assert!(sessions.peek(&one.cookie).is_some(), "the session goes on");
        }
    }

    /// WEB-23
    #[test]
    fn an_export_needs_the_password_again_after_some_time() {
        let hands = Hands::still();
        let sessions = Sessions::new(hands.clock());
        let one = begin(&sessions, "anna", Vec::new());
        let needs = || sessions.find(&one.cookie, &one.proof).unwrap().needs_password;
        assert!(!needs());
        hands.at(CONFIRMED);
        assert!(needs());
        let typed = sessions.now();
        sessions.confirm(&hash(&one.cookie), typed);
        assert!(!needs());
        // The computer slept between the password and the end of its check.
        hands.at(CONFIRMED * 2);
        sessions.confirm(&hash(&one.cookie), typed);
        assert!(needs());
    }

    /// WEB-07, WEB-26
    #[test]
    fn a_page_that_nobody_touches_does_not_make_a_session_longer() {
        let (hands, browser) = (Hands::still(), Browser::new());
        let sessions = Sessions::new(hands.clock());
        let one = begin(&sessions, "anna", browser.public());
        hands.at(IDLE - Duration::from_secs(1));
        let challenge = sessions.challenge(&one.cookie).unwrap().unwrap();
        let (origin, signature) = ("http://a", browser.sign("http://a", &challenge));
        let signed = Signature { origin, challenge: &challenge, signature: &signature };
        let proof = sessions.resume(&one.cookie, &signed).unwrap().unwrap();
        assert!(sessions.peek(&one.cookie).is_some());
        hands.at(IDLE);
        assert!(sessions.peek(&one.cookie).is_none());
        assert!(sessions.find(&one.cookie, &proof).is_none());
    }

    /// WEB-26
    #[test]
    fn a_request_needs_both_secrets_of_one_session() {
        let sessions = Sessions::default();
        let one = begin(&sessions, "anna", Vec::new());
        let two = begin(&sessions, "bo", Vec::new());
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
        let other = begin(&sessions, "bo", Vec::new());
        let all: Vec<_> =
            (0..=MOST_FOR_ONE).map(|_| begin(&sessions, "anna", Vec::new())).collect();
        let alive = all.iter().filter(|s| sessions.find(&s.cookie, &s.proof).is_some()).count();
        assert_eq!(alive, MOST_FOR_ONE);
        assert!(sessions.find(&other.cookie, &other.proof).is_some());
    }

    /// Ends the session with this ID.
    type End = fn(&Sessions, &str);

    /// WEB-07: the work for a request can see the end, whatever the reason is.
    #[test]
    fn each_end_of_a_session_is_seen_at_once() {
        let ends: [(&str, End); 4] = [
            ("sign-out", |sessions, id| sessions.end(id)),
            ("new password", |sessions, _| sessions.end_all("anna")),
            ("lost port", |sessions, _| sessions.clear()),
            ("time", |sessions, _| sessions.sweep()),
        ];
        for (name, end) in ends {
            let hands = Hands::still();
            let sessions = Sessions::new(hands.clock());
            let other = begin(&sessions, "bo", Vec::new());
            let one = begin(&sessions, "anna", Vec::new());
            let signed = sessions.peek(&one.cookie).unwrap();
            assert!(!signed.end.is_over(), "{name}");
            assert!(sessions.peek_at(&signed.id).is_some(), "{name}");
            sessions.end(&hash(&other.cookie));
            assert!(!signed.end.is_over(), "{name}: another person left");
            hands.at(if name == "time" { IDLE } else { Duration::ZERO });
            end(&sessions, &signed.id);
            assert!(signed.end.is_over(), "{name}");
            assert!(sessions.peek_at(&signed.id).is_none(), "{name}");
        }
    }

    /// WEB-18
    #[test]
    fn the_token_leaves_the_memory_with_its_session() {
        let sessions = Sessions::default();
        let one = begin(&sessions, "anna", Vec::new());
        let signed = sessions.find(&one.cookie, &one.proof).unwrap();
        let weak = Arc::downgrade(&signed.token);
        assert_eq!(format!("{:?}", signed.token), "ServerToken(hidden)");
        sessions.end(&signed.id);
        drop(signed);
        // `Zeroizing` writes zeros when the last owner is gone.
        assert!(weak.upgrade().is_none());
    }
}
