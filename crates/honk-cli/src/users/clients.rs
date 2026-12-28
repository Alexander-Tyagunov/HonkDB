//! The users of a server that runs.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::Result;

use super::{Signed, User, change, load, path, today};
use crate::token::{Stamp, hash, stamp};

/// It reads the file again after a change, so a change acts from the next request.
pub struct Users {
    db: PathBuf,
    path: PathBuf,
    loaded: Mutex<Loaded>,
    days: Mutex<Days>,
}

/// After an error with the file, the days of the keys wait for this time.
const PAUSE: Duration = Duration::from_secs(60);

/// The keys whose first request of a day is not in the file yet.
#[derive(Default)]
struct Days {
    waiting: HashSet<String>,
    is_saving: bool,
    not_before: Option<Instant>,
}

#[derive(Default)]
struct Loaded {
    stamp: Option<Stamp>,
    users: Vec<User>,
    /// The places of the user and of its key.
    by_hash: HashMap<String, (usize, usize)>,
}

impl Loaded {
    fn find(&self, hash: &str) -> Option<Signed> {
        let (user, key) = *self.by_hash.get(hash)?;
        let user = self.users.get(user)?;
        let key = user.keys.get(key).filter(|key| user.permits(key))?;
        Some(Signed::new(user, key))
    }
}

impl Users {
    pub fn of(db: &Path) -> Self {
        Self { db: db.into(), path: path(db), loaded: Mutex::default(), days: Mutex::default() }
    }

    /// The database whose users these are.
    pub fn db(&self) -> &Path {
        &self.db
    }

    /// Finds the user of a key. An error in the file refuses all users.
    pub fn find(&self, secret: &str) -> Result<Option<Signed>> {
        Ok(self.load()?.find(&hash(secret)))
    }

    /// Says if a user from [`Self::find`] still has its key and the same rights.
    pub fn has(&self, user: &Signed) -> Result<bool> {
        Ok(self.load()?.find(&user.sha256).as_ref() == Some(user))
    }

    /// Whether a user with this name can publish live views.
    #[cfg(unix)]
    pub fn can_publish(&self, name: &str) -> Result<bool> {
        let loaded = self.load()?;
        let mut own = loaded.users.iter().filter(|user| user.name == name && !user.has_ended());
        Ok(own.any(User::can_publish))
    }

    /// Says if today is the first day with this key, so the file must get the day.
    fn is_first_today(&self, user: &Signed) -> bool {
        let Ok(loaded) = self.load() else { return false };
        let place = loaded.by_hash.get(&user.sha256);
        let key = place.and_then(|(user, key)| loaded.users.get(*user)?.keys.get(*key));
        key.is_some_and(|key| key.used < today())
    }

    /// Notes that the key was used today, for the list of the users. Returns `true` when the caller must
    /// run [`Self::save_days`] now, because nobody else does.
    pub fn note_day(&self, user: &Signed, now: Instant) -> bool {
        if !self.is_first_today(user) {
            return false;
        }
        let mut days = self.days();
        days.waiting.insert(user.sha256.clone());
        if days.is_saving || days.not_before.is_some_and(|time| now < time) {
            return false;
        }
        days.is_saving = true;
        true
    }

    /// Saves the noted days. It can wait for the lock of the file, so only one thread does it at a time.
    pub fn save_days(&self) -> Result<()> {
        loop {
            let keys = std::mem::take(&mut self.days().waiting);
            let saved = change(&self.db, |file| {
                let own = file.users.iter_mut().flat_map(|user| &mut user.keys);
                own.filter(|key| keys.contains(&key.sha256)).for_each(|key| key.used = today());
                Ok(())
            });
            let mut days = self.days();
            if saved.is_err() {
                days.waiting.extend(keys);
                days.not_before = Some(Instant::now() + PAUSE);
            } else if !days.waiting.is_empty() {
                continue;
            }
            days.is_saving = false;
            return saved;
        }
    }

    fn days(&self) -> MutexGuard<'_, Days> {
        self.days.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reads the file again after a change.
    fn load(&self) -> Result<MutexGuard<'_, Loaded>> {
        let mut loaded = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
        let stamp = fs::metadata(&self.path).and_then(|file| stamp(&file)).ok();
        if stamp.is_none() || stamp != loaded.stamp {
            *loaded = Loaded::default();
            let users = load(&self.path)?.users;
            let places = users.iter().enumerate().flat_map(|(i, user)| {
                user.keys.iter().enumerate().map(move |(k, key)| (key.sha256.clone(), (i, k)))
            });
            *loaded = Loaded { stamp, by_hash: places.collect(), users };
        }
        Ok(loaded)
    }

    pub fn is_empty(&self) -> bool {
        load(&self.path).is_ok_and(|file| file.users.is_empty())
    }
}
