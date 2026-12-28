//! The places and the traffic of the port, and the part of each network in both.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::serve::limits::network;

/// All connections. Each one has at most one page and the buffer of a request in the memory.
const MOST: usize = 256;
/// One network gets one of so many parts, so that one reader cannot take all.
const PARTS: u32 = 4;
const MOST_OF_ONE: usize = MOST / PARTS as usize;
/// A request waits this long for the traffic of its network and then for all traffic, or gets "busy".
const LONGEST: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 5 });
/// The part of this time is free at the start, because a website can show many pages at once.
const LEAD: Duration = Duration::from_secs(2);

pub struct Shares {
    places: Arc<Semaphore>,
    bytes_per_second: f64,
    used: Mutex<Used>,
}

struct Used {
    all: Line,
    /// The answers without a page.
    missing: Line,
    networks: HashMap<IpAddr, Own>,
}

struct Own {
    connections: usize,
    line: Line,
}

/// The time when the traffic of all earlier pages is over.
#[derive(Clone, Copy)]
struct Line(Instant);

impl Line {
    fn ahead(self, now: Instant) -> Duration {
        self.0.saturating_duration_since(now)
    }

    fn add(&mut self, now: Instant, time: Duration) {
        self.0 = now + self.ahead(now) + time;
    }

    /// Adds a page that needs this time. Returns its wait, or `None` when too many are before it.
    fn enter(&mut self, now: Instant, lead: Duration, time: Duration) -> Option<Duration> {
        let wait = self.ahead(now).saturating_sub(lead);
        if wait > LONGEST {
            return None;
        }
        self.add(now, time);
        Some(wait)
    }
}

impl Shares {
    pub fn new(kib_per_second: u32) -> Self {
        let free = Line(Instant::now());
        Self {
            places: Arc::new(Semaphore::new(MOST)),
            bytes_per_second: f64::from(kib_per_second) * 1024.0,
            used: Mutex::new(Used { all: free, missing: free, networks: HashMap::new() }),
        }
    }

    fn time(&self, bytes: usize) -> Duration {
        Duration::from_secs_f64(bytes as f64 / self.bytes_per_second)
    }

    /// Says if an answer without a page can go out now. All of them together get one part. They never
    /// wait, because a stranger needs no name of a page to keep a place with them.
    pub fn has_room_for_missing(&self, bytes: usize) -> bool {
        let (now, time) = (Instant::now(), self.time(bytes));
        let mut used = self.used();
        if used.missing.ahead(now) > LEAD {
            return false;
        }
        used.missing.add(now, time * PARTS);
        used.all.add(now, time);
        true
    }

    fn used(&self) -> MutexGuard<'_, Used> {
        self.used.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Gives a place, or `None` when there is none for this network. A proxy on this computer brings
    /// the readers of all networks, so it has no limit of its own.
    pub fn enter(self: &Arc<Self>, from: IpAddr) -> Option<Place> {
        let permit = Arc::clone(&self.places).try_acquire_owned().ok()?;
        let network = (!from.to_canonical().is_loopback()).then(|| network(from));
        if let Some(network) = network {
            let now = Instant::now();
            let networks = &mut self.used().networks;
            // A network that comes again at once finds its earlier traffic.
            networks.retain(|_, own| own.connections > 0 || !own.line.ahead(now).is_zero());
            let own = networks.entry(network).or_insert(Own { connections: 0, line: Line(now) });
            if own.connections >= MOST_OF_ONE {
                return None;
            }
            own.connections += 1;
        }
        Some(Place { shares: Arc::clone(self), network, _permit: permit })
    }
}

/// The place of one connection. It is free again at its end.
pub struct Place {
    shares: Arc<Shares>,
    network: Option<IpAddr>,
    _permit: OwnedSemaphorePermit,
}

impl Place {
    /// Waits until the earlier pages had their time, first those of the same network. Returns `false`
    /// when too many are before this one.
    pub async fn wait_for_traffic(&self, bytes: usize) -> bool {
        let time = self.shares.time(bytes);
        let Some(wait) = self.enter_own_line(time) else { return false };
        // Only then it enters the line of all, so a network that waits keeps nobody else back.
        tokio::time::sleep(wait).await;
        let wait = self.shares.used().all.enter(Instant::now(), Duration::ZERO, time);
        let Some(wait) = wait else { return false };
        tokio::time::sleep(wait).await;
        true
    }

    fn enter_own_line(&self, time: Duration) -> Option<Duration> {
        let now = Instant::now();
        let mut used = self.shares.used();
        // A page that nobody gets must not count for its network.
        if used.all.ahead(now) > LONGEST {
            return None;
        }
        match self.network.and_then(|network| used.networks.get_mut(&network)) {
            Some(own) => own.line.enter(now, LEAD, time * PARTS),
            None => Some(Duration::ZERO),
        }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let Some(network) = self.network else { return };
        if let Some(own) = self.shares.used().networks.get_mut(&network) {
            own.connections -= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use tokio::task::JoinSet;

    use super::*;

    #[tokio::test]
    async fn one_network_leaves_places_and_traffic_for_the_others() {
        let shares = Arc::new(Shares::new(1024));
        let enter = |from: &str| shares.enter(from.parse().unwrap());
        let mut pages = JoinSet::new();
        for i in 0..MOST_OF_ONE {
            let place = enter(&format!("2001:db8::{i:x}")).unwrap();
            pages.spawn(async move { place.wait_for_traffic(128 << 10).await });
        }
        assert!(enter("2001:db8::ffff").is_none());
        tokio::time::sleep(Duration::from_millis(50)).await;
        let other = enter("192.0.2.1").unwrap();
        assert!(other.wait_for_traffic(128 << 10).await, "one network has all the traffic");
        let shown = pages.join_all().await.into_iter().filter(|is_shown| *is_shown).count();
        assert!((1..MOST_OF_ONE).contains(&shown), "{shown} pages");
    }

    #[tokio::test]
    async fn a_new_connection_does_not_clear_the_traffic_of_its_network() {
        let shares = Arc::new(Shares::new(1024));
        let get = async |from: &str, bytes| {
            shares.enter(from.parse().unwrap()).unwrap().wait_for_traffic(bytes).await
        };
        assert!(get("192.0.2.1", 1 << 20).await);
        assert!(!get("192.0.2.1", 1).await);
        assert!(get("192.0.2.2", 1).await && get("127.0.0.1", 1).await);
    }
}
