//! The places for connections.
//!
//! All browsers of this computer have one address, so a limit for each address protects nobody. A
//! connection is thus a stranger until it sends a request with a session. When strangers have all of
//! their places, a new one takes the place of the oldest that waits for nothing. Connections of
//! people who are signed in have their own places, and nobody takes them.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::Notify;

/// It is more than the password checks that can wait, so there is always one to replace.
const MOST_STRANGERS: usize = 128;
const MOST_KNOWN: usize = 256;

#[derive(Default)]
pub struct Places(Mutex<All>);

#[derive(Default)]
struct All {
    last: u64,
    /// In the order of their start.
    strangers: BTreeMap<u64, Arc<State>>,
    known: usize,
}

#[derive(Default)]
struct State {
    /// A password check of this connection waits or runs.
    works: AtomicBool,
    stop: Notify,
}

/// The place of one connection. It is free again at its end.
pub struct Place {
    all: Arc<Places>,
    id: u64,
    state: Arc<State>,
    is_known: AtomicBool,
}

impl Places {
    fn lock(&self) -> MutexGuard<'_, All> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Gives a place to a new connection, or `None` when all strangers wait for a password check.
    pub fn enter(self: &Arc<Self>) -> Option<Arc<Place>> {
        let mut all = self.lock();
        if all.strangers.len() >= MOST_STRANGERS {
            let waits = |(_, state): &(&u64, &Arc<State>)| !state.works.load(Ordering::Acquire);
            let oldest = *all.strangers.iter().find(waits)?.0;
            all.strangers.remove(&oldest)?.stop.notify_one();
        }
        all.last += 1;
        let (id, state) = (all.last, Arc::<State>::default());
        all.strangers.insert(id, Arc::clone(&state));
        let is_known = AtomicBool::new(false);
        Some(Arc::new(Place { all: Arc::clone(self), id, state, is_known }))
    }
}

impl Place {
    /// A request with a session came. The connection keeps its place from now on.
    pub fn is_signed_in(&self) {
        if self.is_known.load(Ordering::Acquire) {
            return;
        }
        let mut all = self.all.lock();
        // It can be gone already, because a new connection took its place.
        if all.known < MOST_KNOWN && all.strangers.remove(&self.id).is_some() {
            all.known += 1;
            self.is_known.store(true, Ordering::Release);
        }
    }

    /// No other connection takes this place until the end of the result.
    pub fn work(self: &Arc<Self>) -> Work {
        self.state.works.store(true, Ordering::Release);
        Work(Arc::clone(self))
    }

    /// Waits until another connection takes this place.
    pub async fn taken(&self) {
        self.state.stop.notified().await;
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut all = self.all.lock();
        if self.is_known.load(Ordering::Acquire) {
            all.known -= 1;
        } else {
            all.strangers.remove(&self.id);
        }
    }
}

/// See [`Place::work`].
pub struct Work(Arc<Place>);

impl Drop for Work {
    fn drop(&mut self) {
        self.0.state.works.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    fn is_taken(place: &Place) -> bool {
        !place.all.lock().strangers.contains_key(&place.id)
    }

    fn count(places: &Places) -> (usize, usize) {
        let all = places.lock();
        (all.strangers.len(), all.known)
    }

    #[test]
    fn a_new_stranger_takes_only_the_place_of_an_idle_one() {
        let places = Arc::<Places>::default();
        let all: Vec<_> = (0..MOST_STRANGERS).map(|_| places.enter().unwrap()).collect();
        let works = all[0].work();
        all[1].is_signed_in();
        let more: Vec<_> = (0..2).map(|_| places.enter().unwrap()).collect();
        assert!(!is_taken(&all[0]), "it checks a password");
        assert!(is_taken(&all[2]), "the oldest that waits for nothing");
        assert_eq!(count(&places), (MOST_STRANGERS, 1));
        // It is too late for a session now.
        all[2].is_signed_in();
        assert_eq!(count(&places).1, 1);
        let busy: Vec<_> = all.iter().chain(&more).map(Place::work).collect();
        assert!(places.enter().is_none());
        drop((works, busy, more, all));
        assert_eq!(count(&places), (0, 0));
    }
}
