//! The memory and the places that requests share.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::available_parallelism;
use std::time::Duration;

use lobster_core::MAX_FILE;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::mcp;
use crate::pool::Pool;

const MIB: u64 = 1 << 20;
const MAX_CONNECTIONS: usize = 512;
/// One address cannot take all places. It gets many, because a proxy is also one address.
const MAX_FROM_ONE_ADDRESS: usize = MAX_CONNECTIONS / 2;
/// Writers mostly wait for the disk, and many of them share one commit.
const MAX_WRITES: usize = 128;
/// Writes, one backup, the look at the disk, and short tasks. Queries have their own threads.
pub const THREADS: usize = MAX_WRITES + 8;
/// A request waits for a place. After this time, it gets "503 Service Unavailable".
const WAIT: Duration = Duration::from_secs(10);
pub const MAX_REQUEST: usize = 4 << 20;
pub const MAX_RESPONSE: usize = 16 << 20;
/// The request, the content for the hash and the pages of the commit are in the memory at one time.
const FILE_MEMORY: u64 = 3 * MAX_FILE as u64;
/// Answers up to this size need no reservation. With all connections, they are 8 MiB.
const SMALL_RESPONSE: usize = 16 << 10;

pub struct Limits {
    connections: Arc<Semaphore>,
    addresses: Arc<Mutex<HashMap<IpAddr, usize>>>,
    pub queries: Arc<Semaphore>,
    /// It has one thread for each place in `queries`.
    pub pool: Pool,
    pub writes: Arc<Semaphore>,
    pub backups: Arc<Semaphore>,
    /// Each one has [`FILE_MEMORY`].
    pub files: Arc<Semaphore>,
    file_places: usize,
    /// In KiB.
    requests: Arc<Semaphore>,
    /// In KiB.
    responses: Arc<Semaphore>,
    /// The memory for the rows and groups of one query.
    pub query_memory: usize,
    pub query_time: Duration,
    /// The free bytes that the server keeps for deletes, when it is not the usual number.
    pub disk_reserve: Option<u64>,
    /// The bytes for the page cache.
    pub cache: usize,
}

impl Limits {
    /// Divides `memory`: a half for queries, a quarter for requests, an eighth for responses and a
    /// sixteenth for the page cache. JSON can need 16 times its size when it is open, so the
    /// requests can have a sixteenth of their quarter. Files get the last sixteenth. When that is
    /// not enough for one file, the queries have less.
    pub fn new(memory: u64) -> Self {
        let processors = available_parallelism().map_or(2, usize::from).clamp(2, 16);
        let for_queries = memory / 2;
        let query_places = processors.min((for_queries / (64 * MIB)).max(1) as usize);
        let file_places = (memory / 16 / FILE_MEMORY).clamp(1, 8);
        let missing = (file_places * FILE_MEMORY).saturating_sub(memory / 16);
        let for_queries = for_queries.saturating_sub(missing);
        let query_memory = (for_queries / query_places as u64).min(256 * MIB) as usize;
        let kib = |bytes: u64, least: usize| {
            let count = (bytes / 1024).max(least as u64 / 1024).min(1 << 22);
            Arc::new(Semaphore::new(count as usize))
        };
        let count = |n| Arc::new(Semaphore::new(n));
        Self {
            connections: count(MAX_CONNECTIONS),
            addresses: Arc::default(),
            queries: count(query_places),
            writes: count(MAX_WRITES),
            backups: count(1),
            files: count(file_places as usize),
            file_places: file_places as usize,
            requests: kib(memory / 64, MAX_REQUEST),
            responses: kib(memory / 8, MAX_RESPONSE),
            query_memory,
            query_time: mcp::TIMEOUT,
            disk_reserve: None,
            cache: (memory / 16).min(1024 * MIB) as usize,
            pool: Pool::new(query_places),
        }
    }

    /// Returns a place for a connection, or `None` when there are too many.
    pub fn connection(&self, from: IpAddr) -> Option<Connection> {
        let from = network(from);
        let place = Arc::clone(&self.connections).try_acquire_owned().ok()?;
        let mut addresses = self.addresses.lock().unwrap_or_else(PoisonError::into_inner);
        let count = addresses.entry(from).or_default();
        if *count == MAX_FROM_ONE_ADDRESS {
            return None;
        }
        *count += 1;
        Some(Connection { from, addresses: Arc::clone(&self.addresses), _place: place })
    }

    /// The most bytes that the files of the running requests can add to the disk.
    pub fn new_file_bytes(&self) -> usize {
        (self.file_places - self.files.available_permits()) * MAX_FILE
    }

    pub async fn request(&self, bytes: usize) -> Option<OwnedSemaphorePermit> {
        reserve(&self.requests, bytes).await
    }

    pub async fn response(&self, bytes: usize) -> Option<OwnedSemaphorePermit> {
        reserve(&self.responses, if bytes <= SMALL_RESPONSE { 0 } else { bytes }).await
    }
}

/// Holds the place of one connection.
pub struct Connection {
    from: IpAddr,
    addresses: Arc<Mutex<HashMap<IpAddr, usize>>>,
    _place: OwnedSemaphorePermit,
}

impl Drop for Connection {
    fn drop(&mut self) {
        let mut addresses = self.addresses.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = addresses.get_mut(&self.from) {
            *count -= 1;
            if *count == 0 {
                addresses.remove(&self.from);
            }
        }
    }
}

/// One customer of an IPv6 network usually has 2^64 addresses. They count as one.
fn network(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V6(v6) => IpAddr::V6(((v6.to_bits() >> 64) << 64).into()),
        v4 @ IpAddr::V4(_) => v4,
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

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    #[test]
    fn one_address_cannot_take_all_connections() {
        let limits = Limits::new(256 * MIB);
        let from = |text: &str| limits.connection(text.parse().unwrap());
        let mut held: Vec<_> =
            (0..MAX_FROM_ONE_ADDRESS).map(|i| from(&format!("2001:db8::{i:x}")).unwrap()).collect();
        assert!(from("2001:db8::ffff:1").is_none());
        let other = from("192.0.2.1").unwrap();
        held.pop();
        assert!(from("2001:db8::1").is_some());
        drop((held, other));
        assert!(limits.addresses.lock().unwrap().is_empty());
    }
}
