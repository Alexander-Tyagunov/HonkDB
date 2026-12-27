//! Passes and sessions, only in the memory and only as hashes.
//!
//! A website gets a pass with its key and gives it to one reader. The page of the frame swaps it for a
//! session. Both belong to one frame and one version of it.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::Result;
use zeroize::Zeroizing;

use super::clock::Moment;
use super::definition::{Definition, Id, PASS_START, SESSION_START, hash_of, new_secret};
use crate::serve::guard::Bucket;
use crate::token::hash;

pub const PASS_TIME: Duration = Duration::from_secs(5 * 60);
/// A session cannot get more time.
pub const SESSION_TIME: Duration = Duration::from_secs(60 * 60);
/// A page asks each 30 seconds. After this time without a request it is closed, and its place is free.
pub const QUIET_TIME: Duration = Duration::from_secs(90);
/// For each frame. One website cannot fill the memory, or take the places of another frame.
pub const MOST_PASSES: usize = 100;
pub const MOST_SESSIONS: usize = 500;
/// The requests of one session: the first ones at once, and then each second.
const BURST: f64 = 10.0;
const PER_SECOND: f64 = 1.0;

struct Pass {
    id: Id,
    version: u64,
    /// The hash of the key that asked for it. A new key ends it.
    key: String,
    made: Moment,
}

struct Session {
    id: Id,
    version: u64,
    made: Moment,
    /// The last request of its page.
    used: Moment,
    bucket: Bucket,
}

impl Session {
    fn is_over(&self, now: Moment) -> bool {
        now.since(self.made) >= SESSION_TIME || now.since(self.used) >= QUIET_TIME
    }
}

#[derive(Default)]
struct All {
    passes: HashMap<String, Pass>,
    sessions: HashMap<String, Session>,
}

/// The result of a swap.
#[derive(Debug, PartialEq)]
pub enum Swap {
    Session(Zeroizing<String>),
    /// The pass is not good, or not good any more.
    Refused,
    /// There are too many sessions. The pass stays good.
    Full,
}

/// If a session can go on.
#[derive(Debug, PartialEq, Eq)]
pub enum Use {
    Good,
    Refused,
    Wait(Duration),
}

#[derive(Default)]
pub struct Passes(Mutex<All>);

impl Passes {
    fn lock(&self) -> MutexGuard<'_, All> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Makes a pass for a website that showed its key, or returns `None` when there are too many.
    pub fn issue(
        &self,
        id: &Id,
        definition: &Definition,
        now: Moment,
    ) -> Result<Option<Zeroizing<String>>> {
        let secret = new_secret(PASS_START)?;
        let mut all = self.lock();
        all.passes.retain(|_, pass| now.since(pass.made) < PASS_TIME);
        if all.passes.values().filter(|pass| pass.id == *id).count() >= MOST_PASSES {
            return Ok(None);
        }
        let (version, key) = (definition.version, definition.key_sha256.clone());
        all.passes.insert(hash(&secret), Pass { id: id.clone(), version, key, made: now });
        Ok(Some(secret))
    }

    /// Swaps a pass for a session. One lock holds for the look and the change, so two requests with
    /// one pass never both get a session.
    pub fn swap(&self, id: &Id, definition: &Definition, pass: &str, now: Moment) -> Result<Swap> {
        let Some(key) = hash_of(PASS_START, pass) else { return Ok(Swap::Refused) };
        let secret = new_secret(SESSION_START)?;
        let mut all = self.lock();
        let All { passes, sessions } = &mut *all;
        let is_good = passes.get(&key).is_some_and(|pass| {
            pass.id == *id
                && pass.version == definition.version
                && pass.key == definition.key_sha256
                && now.since(pass.made) < PASS_TIME
        });
        if !is_good {
            // Somebody showed it at a wrong place, so nobody can use it again.
            passes.remove(&key);
            return Ok(Swap::Refused);
        }
        sessions.retain(|_, session| !session.is_over(now));
        if sessions.values().filter(|session| session.id == *id).count() >= MOST_SESSIONS {
            return Ok(Swap::Full);
        }
        passes.remove(&key);
        let bucket = Bucket::new(BURST, now.steady);
        let (id, version) = (id.clone(), definition.version);
        let session = Session { id, version, made: now, used: now, bucket };
        sessions.insert(hash(&secret), session);
        Ok(Swap::Session(secret))
    }

    /// Returns `true` when there is such a session. It can be over, or belong to another frame.
    pub fn has_session(&self, session: &str) -> bool {
        hash_of(SESSION_START, session).is_some_and(|key| self.lock().sessions.contains_key(&key))
    }

    /// Looks if a session is good for this frame now.
    pub fn check(&self, id: &Id, definition: &Definition, session: &str, now: Moment) -> Use {
        let Some(key) = hash_of(SESSION_START, session) else { return Use::Refused };
        let mut all = self.lock();
        let Some(session) = all.sessions.get_mut(&key) else { return Use::Refused };
        if session.is_over(now) || session.version != definition.version {
            all.sessions.remove(&key);
            return Use::Refused;
        }
        session.used = now;
        match session.bucket.take(BURST, PER_SECOND, now.steady) {
            Err(wait) => Use::Wait(wait),
            // A wrong frame counts too, so it is no way around the limit.
            Ok(()) if session.id != *id => Use::Refused,
            Ok(()) => Use::Good,
        }
    }

    /// Ends all passes and sessions of a frame.
    pub fn end(&self, id: &Id) {
        let mut all = self.lock();
        all.passes.retain(|_, pass| pass.id != *id);
        all.sessions.retain(|_, session| session.id != *id);
    }

    pub fn end_all(&self) {
        *self.lock() = All::default();
    }

    /// Removes what is over.
    pub fn sweep(&self, now: Moment) {
        let mut all = self.lock();
        all.passes.retain(|_, pass| now.since(pass.made) < PASS_TIME);
        all.sessions.retain(|_, session| !session.is_over(now));
    }

    /// The frames that have a pass or a session, for the look at stopped ones.
    pub fn frames(&self) -> Vec<Id> {
        let all = self.lock();
        let passes = all.passes.values().map(|pass| &pass.id);
        let mut ids: Vec<Id> = Vec::new();
        for id in passes.chain(all.sessions.values().map(|session| &session.id)) {
            if !ids.contains(id) {
                ids.push(id.clone());
            }
        }
        ids
    }
}
