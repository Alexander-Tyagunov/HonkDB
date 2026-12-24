//! The places for work that makes an answer from numbers, such as a plot or the file of a chart.
//!
//! This work needs a processor and more memory than its answer. It has a limit for its size, and it
//! gets the memory for this limit before it starts.

use std::sync::Arc;
use std::time::Duration;

use hyper::StatusCode;
use hyper::body::Bytes;
use lobster_core::InputError;
use lobster_plot::{Limited, too_large};
use serde_json::Value as Json;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::timeout;

use super::api::broken;
use super::memory::{Memory, keep};
use super::people::{People, Work};
use super::route::{Reply, Step};

/// The builds at one time, for all people.
const BUILDS: usize = 2;
/// The exports that one person can start at one time. A person can close the window of one and open
/// the next before the first one ends.
const EXPORTS: usize = 2;
const WAIT: Duration = Duration::from_secs(10);
/// The most bytes of an answer with a plot or a file, with the signs that JSON adds.
pub const MOST: usize = lobster_plot::MAX_FILE;
/// The memory of a build for each byte of its answer: the parts, the open JSON, and the text, which can
/// have two times its size while it grows.
const FOR_EACH: usize = 4;

/// The places for builds.
pub struct Builds {
    places: Arc<Semaphore>,
    exports: People,
}

/// An answer, and its place in the memory.
pub struct Built {
    pub body: Bytes,
    pub held: OwnedSemaphorePermit,
}

impl Builds {
    pub fn new() -> Self {
        Self { places: Arc::new(Semaphore::new(BUILDS)), exports: People::new(EXPORTS) }
    }

    /// Counts an export of this person until the value ends.
    pub fn enter(&self, name: &str) -> Step<Work> {
        self.exports.enter(name).ok_or_else(|| {
            let message = "Other exports of this account are not done yet. Wait for them.";
            Reply::error(StatusCode::CONFLICT, message)
        })
    }

    /// Makes an answer of at most `most` bytes. It keeps only the memory of its own size.
    pub async fn run(
        &self,
        memory: &Memory,
        most: usize,
        work: impl FnOnce() -> Step<Vec<u8>> + Send + 'static,
    ) -> Step<Built> {
        let work = move |held: OwnedSemaphorePermit| {
            let body = Bytes::from(work()?.into_boxed_slice());
            Ok(Built { held: keep(held, body.len()), body })
        };
        self.work(memory, most, work).await?
    }

    /// Runs `work` on a thread that can wait, so that it does not hold up other requests. It gets the
    /// memory for something of at most `most` bytes. The places stay taken until the work ends, also when
    /// the client goes away.
    pub async fn work<T: Send + 'static>(
        &self,
        memory: &Memory,
        most: usize,
        work: impl FnOnce(OwnedSemaphorePermit) -> T + Send + 'static,
    ) -> Step<T> {
        let place = timeout(WAIT, Arc::clone(&self.places).acquire_owned()).await;
        let place = place.ok().and_then(Result::ok).ok_or_else(Reply::busy)?;
        let held = memory.answer(most.saturating_mul(FOR_EACH)).await.ok_or_else(Reply::busy)?;
        let task = tokio::task::spawn_blocking(move || {
            let _place = place;
            work(held)
        });
        task.await.map_err(|_| broken("the work on an answer stopped"))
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
        let (builds, memory) = (Arc::new(Builds::new()), Arc::new(Memory::new(256 << 20)));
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
                builds.run(&memory, MOST, work).await.is_ok()
            });
        }
        assert!(all.join_all().await.into_iter().all(|is_done| is_done));
        assert_eq!(most.load(Ordering::SeqCst), BUILDS);
    }

    #[tokio::test]
    async fn work_that_never_gets_its_memory_does_not_start() {
        let memory = Memory::new(MOST);
        let work = || panic!("this must not run");
        let reply = Builds::new().run(&memory, MOST, work).await.err().unwrap();
        assert_eq!(reply.status, StatusCode::SERVICE_UNAVAILABLE);
    }
}
