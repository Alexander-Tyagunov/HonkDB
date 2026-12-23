//! The memory and the places that requests share.

use std::sync::Arc;
use std::thread::available_parallelism;
use std::time::Duration;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

const MIB: u64 = 1 << 20;
const MAX_CONNECTIONS: usize = 512;
/// Writers mostly wait for the disk, and many of them share one commit.
const MAX_WRITES: usize = 128;
/// A request waits for a place. After this time, it gets "503 Service Unavailable".
const WAIT: Duration = Duration::from_secs(10);
pub const MAX_REQUEST: usize = 4 << 20;
pub const MAX_RESPONSE: usize = 16 << 20;

pub struct Limits {
    pub connections: Arc<Semaphore>,
    pub queries: Arc<Semaphore>,
    pub writes: Arc<Semaphore>,
    pub backups: Arc<Semaphore>,
    /// In KiB.
    requests: Arc<Semaphore>,
    /// In KiB.
    responses: Arc<Semaphore>,
    /// The memory for the rows and groups of one query.
    pub query_memory: usize,
    query_places: usize,
}

impl Limits {
    /// Divides `memory`: a half for queries, an eighth for responses, and a thirty-second for
    /// requests, because JSON needs several times its size when it is open. The page cache of 64
    /// MiB and the program use the rest.
    pub fn new(memory: u64) -> Self {
        let processors = available_parallelism().map_or(2, usize::from).clamp(2, 16);
        let for_queries = memory / 2;
        let query_places = processors.min((for_queries / (64 * MIB)).max(1) as usize);
        let query_memory = (for_queries / query_places as u64).min(256 * MIB) as usize;
        let kib = |bytes: u64, least: usize| {
            let count = (bytes / 1024).max(least as u64 / 1024).min(1 << 22);
            Arc::new(Semaphore::new(count as usize))
        };
        let count = |n| Arc::new(Semaphore::new(n));
        Self {
            connections: count(MAX_CONNECTIONS),
            queries: count(query_places),
            writes: count(MAX_WRITES),
            backups: count(1),
            requests: kib(memory / 32, MAX_REQUEST),
            responses: kib(memory / 8, MAX_RESPONSE),
            query_memory,
            query_places,
        }
    }

    /// Queries, writes, one backup, and the calls of the MCP library.
    pub fn threads(&self) -> usize {
        2 * self.query_places + MAX_WRITES + 4
    }

    pub async fn request(&self, bytes: usize) -> Option<OwnedSemaphorePermit> {
        reserve(&self.requests, bytes).await
    }

    pub async fn response(&self, bytes: usize) -> Option<OwnedSemaphorePermit> {
        reserve(&self.responses, bytes).await
    }
}

async fn reserve(from: &Arc<Semaphore>, bytes: usize) -> Option<OwnedSemaphorePermit> {
    let kib = u32::try_from(bytes.div_ceil(1024)).ok()?;
    tokio::time::timeout(WAIT, Arc::clone(from).acquire_many_owned(kib)).await.ok()?.ok()
}

/// Waits for one place.
pub async fn place(places: &Arc<Semaphore>) -> Option<OwnedSemaphorePermit> {
    tokio::time::timeout(WAIT, Arc::clone(places).acquire_owned()).await.ok()?.ok()
}
