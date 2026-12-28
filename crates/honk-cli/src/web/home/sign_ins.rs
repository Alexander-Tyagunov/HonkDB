//! The people who are signed in at the start page, and the codes that lead them to a database.
//!
//! A code is for one sign-in, one database and one tab. It works one time, and only for a short time. The
//! tab made a secret, and the code has only its hash, so a code that somebody else sees opens nothing.
//!
//! Nothing here waits or sends. The caller holds one lock around it, see [`super::Home`], so a code that is
//! used during a sign-out gives no session.

use std::collections::{BTreeSet, HashMap};
use std::time::Duration;

use anyhow::Result;
use aws_lc_rs::constant_time::verify_slices_are_equal;

use super::message::Given;
use crate::token::{hash, hex, random};
use crate::web::clock::Moment;
use crate::web::proofs::{Proofs, Signature};
use crate::web::sessions::{IDLE, Issued, LONGEST};

const CODE_TIME: Duration = Duration::from_secs(30);
/// A database reports a use some seconds late. Until then, an old sign-in opens nothing, but it does not
/// end yet.
pub const LATE: Duration = Duration::from_secs(10);
/// The most sign-ins at one time. A new one ends the oldest.
pub const MOST: usize = 10;
/// The most codes of one sign-in in [`CODES_TIME`].
pub const MOST_CODES: usize = 10;
const CODES_TIME: Duration = Duration::from_secs(60);
/// The time between two codes of one sign-in for the same database.
const BETWEEN: Duration = Duration::from_secs(1);

struct SignIn {
    /// Names it to the databases. It is another secret than the cookie, and gives no access.
    id: String,
    proofs: Proofs,
    start: Moment,
    used: Moment,
    /// The databases that got a code of it, so they can have a session.
    at: BTreeSet<usize>,
    codes: Vec<Code>,
    /// The time and the database of each code, for the limits.
    made: Vec<(Moment, usize)>,
}

struct Code {
    hash: String,
    database: usize,
    /// The hash of the secret of the tab.
    flow: String,
    start: Moment,
}

/// A sign-in that is over. These databases must end its sessions.
#[derive(Debug, PartialEq, Eq)]
pub struct Over {
    pub id: String,
    pub at: BTreeSet<usize>,
}

/// The names in it are the hashes of the cookies.
#[derive(Default)]
pub struct SignIns(HashMap<String, SignIn>);

impl SignIn {
    /// It can still open something.
    fn is_alive(&self, now: Moment) -> bool {
        self.used.is_within(IDLE, now) && self.start.is_within(LONGEST, now)
    }

    fn is_over(&self, now: Moment) -> bool {
        !self.used.is_within(IDLE + LATE, now) || !self.start.is_within(LONGEST, now)
    }
}

impl SignIns {
    /// Starts a sign-in for the browser with this public key. It returns the ones that end because of it.
    pub fn start(&mut self, public: Vec<u8>, now: Moment) -> Result<(Issued, Vec<Over>)> {
        let (proofs, proof) = Proofs::new(public, now)?;
        let issued = Issued { cookie: hex(&random::<32>()?), proof };
        let id = hex(&random::<16>()?);
        let mut over = self.sweep(now);
        if self.0.len() >= MOST {
            let oldest = self.0.values().min_by_key(|one| one.used.steady());
            if let Some(oldest) = oldest.map(|one| one.id.clone()) {
                over.extend(self.end(&oldest));
            }
        }
        let sign_in = SignIn {
            id,
            proofs,
            start: now,
            used: now,
            at: BTreeSet::new(),
            codes: Vec::new(),
            made: Vec::new(),
        };
        self.0.insert(hash(&issued.cookie), sign_in);
        Ok((issued, over))
    }

    /// Finds the sign-in with both secrets, and counts this as a use. Returns its id.
    pub fn find(&mut self, cookie: &str, proof: &str, now: Moment) -> Option<String> {
        let sign_in = self.0.get_mut(&hash(cookie)).filter(|one| one.is_alive(now))?;
        if !sign_in.proofs.has(proof, now) {
            return None;
        }
        sign_in.used = now;
        Some(sign_in.id.clone())
    }

    /// Returns a random text for a page that must sign it. The cookie alone gives nothing else.
    pub fn challenge(&mut self, cookie: &str, now: Moment) -> Result<Option<String>> {
        let sign_in = self.0.get_mut(&hash(cookie)).filter(|one| one.is_alive(now));
        sign_in.map(|one| one.proofs.challenge(now)).transpose()
    }

    /// Returns a new proof for a page of the browser that signed in. This is not a use.
    pub fn resume(
        &mut self,
        cookie: &str,
        signed: &Signature<'_>,
        now: Moment,
    ) -> Result<Option<String>> {
        let sign_in = self.0.get_mut(&hash(cookie)).filter(|one| one.is_alive(now));
        sign_in.map_or(Ok(None), |one| one.proofs.resume(signed, now))
    }

    /// Makes a code. It returns the time to wait when there were too many.
    pub fn open(
        &mut self,
        id: &str,
        database: usize,
        flow: &str,
        now: Moment,
    ) -> Result<Result<String, Duration>> {
        let Some(sign_in) = self.of(id).filter(|one| one.is_alive(now)) else {
            return Ok(Err(Duration::ZERO));
        };
        let left = |start: Moment, time: Duration| {
            start.elapsed(now).map_or(time, |age| time.saturating_sub(age))
        };
        sign_in.made.retain(|(start, _)| !left(*start, CODES_TIME).is_zero());
        let last = sign_in.made.iter().rfind(|(_, other)| *other == database);
        let mut wait = last.map_or(Duration::ZERO, |(start, _)| left(*start, BETWEEN));
        if sign_in.made.len() >= MOST_CODES {
            wait = wait.max(left(sign_in.made[0].0, CODES_TIME));
        }
        if !wait.is_zero() {
            return Ok(Err(wait));
        }
        let code = hex(&random::<32>()?);
        sign_in.made.push((now, database));
        sign_in.codes.retain(|code| code.start.is_within(CODE_TIME, now));
        let flow = flow.to_owned();
        sign_in.codes.push(Code { hash: hash(&code), database, flow, start: now });
        Ok(Ok(code))
    }

    /// Uses a code at a database. A code that somebody tries is gone, also when it does not fit.
    pub fn take(
        &mut self,
        database: usize,
        code: &str,
        secret: &str,
        now: Moment,
    ) -> Option<Given> {
        let hashed = hash(code);
        let is_it = |code: &Code| is_same(&code.hash, &hashed);
        let sign_in = self.0.values_mut().find(|one| one.codes.iter().any(is_it))?;
        let place = sign_in.codes.iter().position(is_it)?;
        let code = sign_in.codes.swap_remove(place);
        let is_good = code.start.is_within(CODE_TIME, now)
            && code.database == database
            && is_same(&code.flow, &hash(secret))
            && sign_in.is_alive(now);
        if !is_good {
            return None;
        }
        sign_in.at.insert(database);
        Some(Given { sign_in: sign_in.id.clone(), start: sign_in.start, token: None })
    }

    /// Somebody used a page of this database. Returns the other databases, whose sessions go on too.
    pub fn used(&mut self, id: &str, database: usize, at: Moment, now: Moment) -> BTreeSet<usize> {
        let Some(sign_in) = self.of(id).filter(|one| one.at.contains(&database)) else {
            return BTreeSet::new();
        };
        let used = sign_in.used.or_later(at, now);
        if used == sign_in.used {
            return BTreeSet::new();
        }
        sign_in.used = used;
        sign_in.at.iter().copied().filter(|other| *other != database).collect()
    }

    /// Says if the database can have a session of this sign-in.
    pub fn is_at(&self, id: &str, database: usize) -> bool {
        self.0.values().any(|one| one.id == id && one.at.contains(&database))
    }

    /// Says if the sign-in goes on.
    pub fn is_there(&self, id: &str) -> bool {
        self.0.values().any(|one| one.id == id)
    }

    /// Ends one sign-in, with its codes.
    pub fn end(&mut self, id: &str) -> Option<Over> {
        let cookie =
            self.0.iter().find(|(_, one)| one.id == id).map(|(cookie, _)| cookie.clone())?;
        let SignIn { id, at, .. } = self.0.remove(&cookie)?;
        Some(Over { id, at })
    }

    /// Ends all that are too old.
    pub fn sweep(&mut self, now: Moment) -> Vec<Over> {
        self.0.extract_if(|_, one| one.is_over(now)).map(over).collect()
    }

    pub fn end_all(&mut self) -> Vec<Over> {
        self.0.drain().map(over).collect()
    }

    /// This database stopped, and its sessions with it.
    pub fn forget(&mut self, database: usize) {
        for sign_in in self.0.values_mut() {
            sign_in.at.remove(&database);
            sign_in.codes.retain(|code| code.database != database);
        }
    }

    fn of(&mut self, id: &str) -> Option<&mut SignIn> {
        self.0.values_mut().find(|one| one.id == id)
    }
}

fn over((_, SignIn { id, at, .. }): (String, SignIn)) -> Over {
    Over { id, at }
}

fn is_same(one: &str, other: &str) -> bool {
    verify_slices_are_equal(one.as_bytes(), other.as_bytes()).is_ok()
}
