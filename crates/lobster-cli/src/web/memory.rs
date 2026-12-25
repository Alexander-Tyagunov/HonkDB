//! The memory for requests and answers that are on their way.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

const KIB: usize = 1 << 10;
/// A request waits for its place. After this time, it gets "busy".
const WAIT: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 10 });
/// Answers up to this size need no place. With all connections, they are 6 MiB.
const SMALL: usize = 16 << 10;

/// In KiB. Only requests with a session use more than a few of them.
pub struct Memory {
    requests: Pool,
    answers: Pool,
}

/// The memory for one answer of the database server. `more` is for the work on this answer, and comes
/// together with it. So nobody holds an answer and then waits for more memory.
#[derive(Clone, Copy)]
pub struct Room<'a> {
    memory: &'a Memory,
    more: usize,
}

impl Room<'_> {
    pub async fn answer(self, bytes: usize) -> Option<OwnedSemaphorePermit> {
        self.memory.answers.take(needed(bytes).saturating_add(self.more)).await
    }
}

struct Pool {
    places: Arc<Semaphore>,
    /// The number of places when all are free.
    all: usize,
}

impl Memory {
    /// JSON needs up to 16 times its size when it is open, so the requests have a small part.
    pub fn new(bytes: usize) -> Self {
        Self { requests: Pool::new(bytes / 64), answers: Pool::new(bytes / 4) }
    }

    /// Only for the answers with files of records.
    pub fn of_files(bytes: usize) -> Self {
        Self { requests: Pool::new(0), answers: Pool::new(bytes) }
    }

    pub async fn request(&self, bytes: usize) -> Option<OwnedSemaphorePermit> {
        self.requests.take(bytes).await
    }

    pub async fn answer(&self, bytes: usize) -> Option<OwnedSemaphorePermit> {
        self.room(0).answer(bytes).await
    }

    /// For an answer that needs `more` bytes for the work on it.
    pub fn room(&self, more: usize) -> Room<'_> {
        Room { memory: self, more }
    }
}

/// The error for an answer that got no place.
#[derive(Debug)]
pub struct Full;

impl fmt::Display for Full {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the web server is busy")
    }
}

/// What an answer needs when it is ready.
fn needed(bytes: usize) -> usize {
    if bytes <= SMALL { 0 } else { bytes }
}

/// Gives back what an answer of `bytes` does not need. Its place was for the work on it too.
pub fn keep(mut held: OwnedSemaphorePermit, bytes: usize) -> OwnedSemaphorePermit {
    held.split(needed(bytes).div_ceil(KIB)).unwrap_or(held)
}

/// Takes `bytes` out of a larger place, or returns `None` when it is too small.
pub fn part(held: &mut OwnedSemaphorePermit, bytes: usize) -> Option<OwnedSemaphorePermit> {
    held.split(bytes.div_ceil(KIB))
}

impl Pool {
    fn new(bytes: usize) -> Self {
        let all = bytes / KIB;
        Self { places: Arc::new(Semaphore::new(all)), all }
    }

    async fn take(&self, bytes: usize) -> Option<OwnedSemaphorePermit> {
        let count = bytes.div_ceil(KIB);
        // It would wait for a place that never comes.
        if count > self.all {
            return None;
        }
        let places = Arc::clone(&self.places).acquire_many_owned(u32::try_from(count).ok()?);
        tokio::time::timeout(WAIT, places).await.ok()?.ok()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use std::time::Instant;

    use super::*;

    #[tokio::test]
    async fn an_answer_that_can_never_get_a_place_does_not_wait() {
        let memory = Memory::new(4 << 20);
        let start = Instant::now();
        assert!(memory.answer((1 << 20) + 1).await.is_none());
        assert!(start.elapsed() < WAIT / 2);
        assert!(memory.answer(1 << 20).await.is_some());
    }

    #[tokio::test]
    async fn a_finished_answer_keeps_only_its_own_size() {
        let memory = Memory::new(4 << 20);
        let held = keep(memory.answer(1 << 20).await.unwrap(), 100 << 10);
        assert_eq!(held.num_permits(), 100);
        assert_eq!(memory.answers.places.available_permits(), 1024 - 100);
        assert_eq!(keep(held, 1).num_permits(), 0);
        assert_eq!(memory.answers.places.available_permits(), 1024);
    }
}
