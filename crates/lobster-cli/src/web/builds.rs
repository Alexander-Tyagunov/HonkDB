//! The places for work that makes an answer from numbers, such as a plot or the file of a chart.
//!
//! This work needs a processor and more memory than its answer. It has a limit for its size, and it
//! gets the memory for this limit before it starts.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use hyper::StatusCode;
use hyper::body::Bytes;
use lobster_core::InputError;
use lobster_plot::{Limited, too_large};
use serde_json::Value as Json;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::timeout;

use super::api::broken;
use super::memory::{Memory, Room, keep, part};
use super::people::{People, Work};
use super::route::{Reply, Step};

/// The builds at one time, for all people.
const BUILDS: usize = 2;
/// The exports that one person can start at one time. A person can close the window of one and open
/// the next before the first one ends.
const EXPORTS: usize = 2;
/// The plots that one person can draw at one time. A window asks for one after the other, and a screen
/// that just closed can have one more, so this is enough for two windows. The automatic charts of a
/// page do not count, because the page draws them from the answers to normal queries.
const DRAWINGS: usize = 4;
const WAIT: Duration = Duration::from_secs(10);
/// The most bytes of an answer with a plot or a file, with the signs that JSON adds.
pub const MOST: usize = lobster_plot::MAX_FILE;
/// The memory of a build for each byte that its answer can have: the open rows, the parts, the open JSON,
/// and the text. The largest plot, with 9,600 numbers, long names, its picture and a file, needs up to 56 MiB
/// in a release build.
const FOR_EACH: usize = 8;

/// The places for builds.
pub struct Builds {
    places: Arc<Semaphore>,
    drawings: People,
    exports: People,
}

/// The place for one build, with its memory.
pub struct Place {
    place: OwnedSemaphorePermit,
    held: OwnedSemaphorePermit,
}

/// An answer, and its place in the memory.
pub struct Built {
    pub body: Bytes,
    pub held: OwnedSemaphorePermit,
}

impl Builds {
    pub fn new() -> Self {
        Self {
            places: Arc::new(Semaphore::new(BUILDS)),
            drawings: People::new(DRAWINGS),
            exports: People::new(EXPORTS),
        }
    }

    /// Counts a drawing of this person until the value ends.
    pub fn draw(&self, name: &str) -> Step<Work> {
        let message = "Other plots of this account are not ready yet. Wait for them.";
        enter(&self.drawings, name, message)
    }

    /// Counts an export of this person until the value ends.
    pub fn export(&self, name: &str) -> Step<Work> {
        let message = "Other exports of this account are not done yet. Wait for them.";
        enter(&self.exports, name, message)
    }

    /// Waits for a place for an answer of at most `most` bytes.
    pub async fn place(&self, memory: &Memory, most: usize) -> Step<Place> {
        let held = memory.room(needed(most)).answer(0).await.ok_or_else(Reply::busy)?;
        self.enter(held).await
    }

    /// Waits for a place for a build that has its memory. The place comes last, and its owner then
    /// waits for nothing else, so each place gets free again.
    async fn enter(&self, held: OwnedSemaphorePermit) -> Step<Place> {
        let place = timeout(WAIT, Arc::clone(&self.places).acquire_owned()).await;
        let place = place.ok().and_then(Result::ok).ok_or_else(Reply::busy)?;
        Ok(Place { place, held })
    }
}

/// The memory for a build whose answer has at most `most` bytes.
fn needed(most: usize) -> usize {
    most.saturating_mul(FOR_EACH)
}

fn enter(people: &People, name: &str, message: &str) -> Step<Work> {
    people.enter(name).ok_or_else(|| Reply::error(StatusCode::CONFLICT, message))
}

impl Place {
    /// Makes an answer, which keeps only the memory of its own size.
    pub async fn run(self, work: impl FnOnce() -> Step<Vec<u8>> + Send + 'static) -> Step<Built> {
        let work = move |held: OwnedSemaphorePermit| {
            let body = Bytes::from(work()?.into_boxed_slice());
            Ok(Built { held: keep(held, body.len()), body })
        };
        self.work(work).await?
    }

    /// Runs `work` on a thread that can wait, so that it does not hold up other requests. The place stays
    /// taken until the work ends, also when the client goes away.
    pub async fn work<T: Send + 'static>(
        self,
        work: impl FnOnce(OwnedSemaphorePermit) -> T + Send + 'static,
    ) -> Step<T> {
        let Self { place, held } = self;
        let task = tokio::task::spawn_blocking(move || {
            let _place = place;
            work(held)
        });
        task.await.map_err(|_| broken("the work on an answer stopped"))
    }

    /// Runs a part of the work on such a thread, and gives the place back with the result.
    async fn lend<T: Send + 'static>(
        self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Step<(T, Self)> {
        let task = tokio::task::spawn_blocking(move || (work(), self));
        task.await.map_err(|_| broken("the work on an answer stopped"))
    }
}

/// The place of one request that sends some queries and then builds from their rows. It has a place
/// while rows are open, and none while it waits for the database server. So a slow query does not
/// hold up the plots of other people.
pub struct Reading {
    builds: Arc<Builds>,
    pub memory: Arc<Memory>,
    place: Mutex<Option<Place>>,
}

impl Reading {
    pub fn new(builds: &Arc<Builds>, memory: &Arc<Memory>) -> Self {
        Self { builds: Arc::clone(builds), memory: Arc::clone(memory), place: Mutex::default() }
    }

    fn own(&self) -> MutexGuard<'_, Option<Place>> {
        self.place.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Gives the place back before the next query. The large rows of the last one must be gone.
    pub fn pause(&self) {
        self.own().take();
    }

    /// The memory for the answer to a query, with the memory for the build.
    pub fn room(&self) -> Room<'_> {
        self.memory.room(needed(MOST))
    }

    /// Waits for a place, and then opens the rows of an answer with `work`. `held` is the memory of
    /// the answer, from [`Reading::room`].
    pub async fn open<T: Send + 'static>(
        &self,
        mut held: OwnedSemaphorePermit,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Step<T> {
        let own = part(&mut held, needed(MOST));
        let own = own.ok_or_else(|| broken("an answer has no memory for the work on it"))?;
        let place = self.builds.enter(own).await?;
        let work = move || {
            let value = work();
            // The text of the answer is gone now.
            drop(held);
            value
        };
        let (value, place) = place.lend(work).await?;
        *self.own() = Some(place);
        Ok(value)
    }

    /// Runs work on the open rows on a thread for long work. The request keeps its place for the next
    /// part, and the work keeps it when the client goes away.
    pub async fn lend<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Step<T> {
        let (value, place) = self.place().await?.lend(work).await?;
        *self.own() = Some(place);
        Ok(value)
    }

    /// The place for the build, which is the one of the rows when there are some.
    pub async fn place(&self) -> Step<Place> {
        let own = self.own().take();
        match own {
            Some(place) => Ok(place),
            None => self.builds.place(&self.memory, MOST).await,
        }
    }
}

/// Writes an answer. It stops at the limit, and then the error is for the person.
pub fn json(answer: &Json, most: usize) -> Result<Vec<u8>, InputError> {
    let mut text = Vec::new();
    // Only the limit can stop a write to the memory.
    serde_json::to_writer(Limited::new(&mut text, most), answer).map_err(|_| too_large(most))?;
    Ok(text)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn the_limit_counts_the_signs_that_json_adds() {
        let text = Json::from("\"".repeat(10));
        assert_eq!(json(&text, 22).unwrap().len(), 22);
        let error = json(&text, 21).unwrap_err();
        assert!(error.hint.is_some(), "{error}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn only_a_few_builds_run_at_one_time() {
        let (builds, memory) = (Arc::new(Builds::new()), Arc::new(Memory::new(1 << 30)));
        let (now, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let mut all = tokio::task::JoinSet::new();
        for _ in 0..20 {
            let (builds, memory) = (Arc::clone(&builds), Arc::clone(&memory));
            let (now, most) = (Arc::clone(&now), Arc::clone(&most));
            all.spawn(async move {
                let work = move || {
                    most.fetch_max(now.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(10));
                    now.fetch_sub(1, Ordering::SeqCst);
                    Ok(vec![0; 10])
                };
                let place = builds.place(&memory, MOST).await.ok().unwrap();
                place.run(work).await.is_ok()
            });
        }
        assert!(all.join_all().await.into_iter().all(|is_done| is_done));
        assert_eq!(most.load(Ordering::SeqCst), BUILDS);
    }

    #[tokio::test]
    async fn work_that_never_gets_its_memory_does_not_start() {
        let memory = Memory::new(MOST);
        let reply = Builds::new().place(&memory, MOST).await.err().unwrap();
        assert_eq!(reply.status, StatusCode::SERVICE_UNAVAILABLE);
    }

    /// Returns `true` when nobody has a part of the memory for answers, which is a quarter.
    async fn is_free(memory: &Memory) -> bool {
        timeout(Duration::ZERO, memory.answer(256 << 20)).await.is_ok_and(|held| held.is_some())
    }

    #[tokio::test]
    async fn a_build_that_waits_for_memory_has_no_place() {
        let (builds, memory) = (Builds::new(), Memory::new(1 << 30));
        let slow = memory.answer(200 << 20).await.unwrap();
        let mut waiting = Box::pin(builds.place(&memory, MOST));
        assert!(timeout(Duration::from_millis(50), &mut waiting).await.is_err());
        assert_eq!(builds.places.available_permits(), BUILDS);
        drop(slow);
        let place = timeout(Duration::from_secs(1), waiting).await.unwrap().ok().unwrap();
        assert_eq!(builds.places.available_permits(), BUILDS - 1);
        drop(place);
        assert_eq!(builds.places.available_permits(), BUILDS);
        assert!(is_free(&memory).await);
    }

    #[tokio::test]
    async fn a_request_that_gives_up_returns_its_memory_and_its_place() {
        let (builds, memory) = (Builds::new(), Memory::new(1 << 30));
        let short = Duration::from_millis(50);
        let first = builds.place(&memory, MOST).await.ok().unwrap();
        let second = builds.place(&memory, MOST).await.ok().unwrap();
        // This one has its memory and waits for a place.
        assert!(timeout(short, builds.place(&memory, MOST)).await.is_err());
        drop((first, second));
        assert_eq!(builds.places.available_permits(), BUILDS);
        assert!(is_free(&memory).await);

        let failed = builds.place(&memory, MOST).await.ok().unwrap();
        assert!(failed.run(|| Err(Reply::busy())).await.is_err());
        // The client goes away while the work runs.
        let left = builds.place(&memory, MOST).await.ok().unwrap();
        let work = left.run(|| {
            std::thread::sleep(Duration::from_millis(200));
            Ok(vec![0; 10])
        });
        assert!(timeout(short, work).await.is_err());
        assert_eq!(builds.places.available_permits(), BUILDS - 1, "the work still runs");
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(builds.places.available_permits(), BUILDS);
        assert!(is_free(&memory).await);
    }

    /// Their answers together are larger than the memory.
    #[tokio::test(flavor = "multi_thread")]
    async fn requests_with_large_answers_do_not_wait_for_each_other() {
        let (builds, memory) = (Arc::new(Builds::new()), Arc::new(Memory::new(1 << 30)));
        let mut all = tokio::task::JoinSet::new();
        for _ in 0..20 {
            let reading = Reading::new(&builds, &memory);
            all.spawn(async move {
                let held = reading.room().answer(16 << 20).await.unwrap();
                reading.open(held, || ()).await.is_ok()
            });
        }
        let all = timeout(WAIT / 2, all.join_all()).await.unwrap();
        assert!(all.into_iter().all(|is_done| is_done));
        assert!(is_free(&memory).await);
    }

    #[tokio::test]
    async fn work_on_open_rows_has_its_own_thread_and_keeps_the_place() {
        let (builds, memory) = (Arc::new(Builds::new()), Arc::new(Memory::new(1 << 30)));
        let reading = Reading::new(&builds, &memory);
        let held = reading.room().answer(100 << 10).await.unwrap();
        assert!(reading.open(held, || ()).await.is_ok());
        let thread = reading.lend(|| std::thread::current().id()).await.ok().unwrap();
        assert_ne!(thread, std::thread::current().id());
        assert_eq!(builds.places.available_permits(), BUILDS - 1);

        // The client goes away while the work runs.
        let work = reading.lend(|| std::thread::sleep(Duration::from_millis(200)));
        assert!(timeout(Duration::from_millis(50), work).await.is_err());
        drop(reading);
        assert_eq!(builds.places.available_permits(), BUILDS - 1, "the work still runs");
        assert!(!is_free(&memory).await);
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(builds.places.available_permits(), BUILDS);
        assert!(is_free(&memory).await);
    }

    #[tokio::test]
    async fn a_request_has_a_place_only_while_its_rows_are_open() {
        let (builds, memory) = (Arc::new(Builds::new()), Arc::new(Memory::new(1 << 30)));
        let all: Vec<Reading> = (0..=BUILDS).map(|_| Reading::new(&builds, &memory)).collect();
        let (last, others) = all.split_last().unwrap();
        let open = async |reading: &Reading| {
            let held = reading.room().answer(100 << 10).await.unwrap();
            reading.open(held, || ()).await.is_ok()
        };
        for other in others {
            assert!(open(other).await);
        }
        let short = Duration::from_millis(50);
        assert!(timeout(short, open(last)).await.is_err(), "all places are taken");
        others[0].pause();
        assert!(timeout(short, open(last)).await.unwrap());
        // The build uses the place of the rows, so it does not wait for a second one.
        let place = timeout(short, last.place()).await.unwrap().ok().unwrap();
        assert!(place.run(|| Ok(vec![0; 10])).await.is_ok());
        assert!(timeout(short, open(&others[0])).await.unwrap());
    }
}
