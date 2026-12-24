//! The memory for requests and answers that are on their way.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

const KIB: usize = 1 << 10;
/// A request waits for its place. After this time, it gets "busy".
const WAIT: Duration = Duration::from_secs(10);
/// Answers up to this size need no place. With all connections, they are 6 MiB.
const SMALL: usize = 16 << 10;

/// In KiB. Only requests with a session use more than a few of them.
pub struct Memory {
    requests: Arc<Semaphore>,
    answers: Arc<Semaphore>,
}

impl Memory {
    /// JSON needs up to 16 times its size when it is open, so the requests have a small part.
    pub fn new(bytes: usize) -> Self {
        let places = |bytes: usize| Arc::new(Semaphore::new(bytes / KIB));
        Self { requests: places(bytes / 64), answers: places(bytes / 4) }
    }

    pub async fn request(&self, bytes: usize) -> Option<OwnedSemaphorePermit> {
        take(&self.requests, bytes).await
    }

    pub async fn answer(&self, bytes: usize) -> Option<OwnedSemaphorePermit> {
        take(&self.answers, if bytes <= SMALL { 0 } else { bytes }).await
    }
}

async fn take(from: &Arc<Semaphore>, bytes: usize) -> Option<OwnedSemaphorePermit> {
    let count = u32::try_from(bytes.div_ceil(KIB)).ok()?;
    tokio::time::timeout(WAIT, Arc::clone(from).acquire_many_owned(count)).await.ok()?.ok()
}
