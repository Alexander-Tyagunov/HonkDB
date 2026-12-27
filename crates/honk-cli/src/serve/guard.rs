//! Who may talk to the server: the names of the host, and clients that try many tokens.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use hyper::HeaderMap;
use hyper::header;
use hyper::http::uri::Authority;
use hyper::{Uri, header::HeaderValue};

use super::socket;
use super::tls::Tls;

/// The wrong tokens that one network can send at once, and in each second after that.
const TRIES: f64 = 20.0;
const TRIES_PER_SECOND: f64 = 1.0;
/// The longest time that a network must wait.
const MAX_WAIT: Duration = Duration::from_secs(60);
/// After this time without a wrong token, a network starts again.
const FORGET: Duration = Duration::from_secs(300);
/// The networks that the server remembers. More of them share one count.
const MAX_NETWORKS: usize = 4096;

/// The names that a client can use for the server. A page in a browser can make its own name point
/// to this computer, and then its requests have that name here.
#[derive(Default)]
pub struct Hosts {
    names: Vec<String>,
    /// The port of a server that listens on this computer itself. Then `localhost` with this port
    /// is a name for it.
    pub local_port: Option<u16>,
    /// The names in the certificate are names of the server.
    pub tls: Option<Arc<Tls>>,
}

impl Hosts {
    pub fn new(names: impl IntoIterator<Item = String>) -> Self {
        let names = names.into_iter().map(|name| plain(&name)).collect();
        Self { names, ..Self::default() }
    }

    /// `local` is the address of this side of the connection.
    pub fn allow(
        &self,
        uri: &Uri,
        headers: &HeaderMap<HeaderValue>,
        local: Option<IpAddr>,
    ) -> bool {
        let mut names = headers.get_all(header::HOST).iter();
        let (Some(name), None) = (names.next(), names.next()) else { return false };
        let name = name.to_str().ok().and_then(|name| name.parse::<Authority>().ok());
        let is_ours = |name: &Authority| !name.as_str().contains('@') && self.knows(name, local);
        name.as_ref().is_some_and(is_ours) && uri.authority().is_none_or(is_ours)
    }

    fn knows(&self, name: &Authority, local: Option<IpAddr>) -> bool {
        if name.host().eq_ignore_ascii_case("localhost")
            && self.local_port.is_some()
            && name.port_u16() == self.local_port
        {
            return true;
        }
        // Only a name can end with a dot, and what follows the name must be the number of a port.
        let has_dot = name.host().ends_with('.');
        let has_wrong_port = name.as_str() != name.host() && name.port_u16().is_none();
        let name = plain(name.host());
        let bare = name.trim_start_matches('[').trim_end_matches(']');
        let is_address = bare.parse::<IpAddr>().is_ok_and(|address| {
            let address = address.to_canonical();
            address.is_loopback() || local.is_some_and(|local| local.to_canonical() == address)
        });
        if has_wrong_port || has_dot && bare.parse::<IpAddr>().is_ok() {
            return false;
        }
        is_address
            || self.names.contains(&name)
            || self.tls.as_ref().is_some_and(|tls| tls.has_name(bare))
    }
}

/// Over the Unix socket, the server has exactly one name.
pub fn is_socket_host(uri: &Uri, headers: &HeaderMap<HeaderValue>) -> bool {
    let mut names = headers.get_all(header::HOST).iter();
    let (Some(name), None) = (names.next(), names.next()) else { return false };
    let is_ours = |name: &[u8]| name.eq_ignore_ascii_case(socket::HOST.as_bytes());
    is_ours(name.as_bytes()) && uri.authority().is_none_or(|name| is_ours(name.as_str().as_bytes()))
}

fn plain(name: &str) -> String {
    name.strip_suffix('.').unwrap_or(name).to_ascii_lowercase()
}

/// A number of requests that comes back with time.
#[derive(Debug)]
pub struct Bucket {
    left: f64,
    at: Instant,
}

impl Bucket {
    pub fn new(size: f64, now: Instant) -> Self {
        Self { left: size, at: now }
    }

    /// Takes one, or returns the time until there is one again.
    pub fn take(&mut self, size: f64, per_second: f64, now: Instant) -> Result<(), Duration> {
        let passed = now.saturating_duration_since(self.at).as_secs_f64();
        self.left = passed.mul_add(per_second, self.left).min(size);
        self.at = now;
        if self.left < 1.0 {
            return Err(Duration::from_secs_f64((1.0 - self.left) / per_second));
        }
        self.left -= 1.0;
        Ok(())
    }
}

struct Tries {
    bucket: Bucket,
    /// Until this time, each wrong token is refused without a look.
    blocked: Option<Instant>,
    wait: Duration,
    last: Instant,
    /// The refused tries that are not in the log yet.
    silent: u64,
}

/// Wrong tokens for each network. A valid token always works, so a client that tries tokens cannot
/// lock out the others behind the same proxy.
#[derive(Default)]
pub struct Logins(Mutex<HashMap<Option<IpAddr>, Tries>>);

impl Logins {
    fn lock(&self) -> MutexGuard<'_, HashMap<Option<IpAddr>, Tries>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Counts a wrong token. Returns the time to wait when there were too many.
    pub fn failed(&self, network: IpAddr, now: Instant) -> Option<Duration> {
        let mut all = self.lock();
        let is_known = all.contains_key(&Some(network));
        if !is_known && all.len() >= MAX_NETWORKS {
            all.retain(|_, tries| tries.silent > 0 || now - tries.last < FORGET);
        }
        let is_full = !is_known && all.len() >= MAX_NETWORKS;
        let key = (!is_full).then_some(network);
        let new = || Tries {
            bucket: Bucket::new(TRIES, now),
            blocked: None,
            wait: Duration::from_secs(1),
            last: now,
            silent: 0,
        };
        let tries = all.entry(key).or_insert_with(new);
        if now - tries.last > FORGET {
            *tries = Tries { silent: tries.silent, ..new() };
        }
        tries.last = now;
        if let Some(until) = tries.blocked.filter(|until| now < *until) {
            tries.silent += 1;
            return Some(until - now);
        }
        if tries.bucket.take(TRIES, TRIES_PER_SECOND, now).is_ok() {
            return None;
        }
        let wait = tries.wait;
        tries.blocked = Some(now + wait);
        tries.wait = (wait * 2).min(MAX_WAIT);
        tries.silent += 1;
        Some(wait)
    }

    /// The networks with refused tries since the last call, for one line in the log for each.
    pub fn report(&self) -> Vec<(Option<IpAddr>, u64)> {
        let mut all = self.lock();
        let refused = all.iter_mut().filter(|(_, tries)| tries.silent > 0);
        refused.map(|(network, tries)| (*network, std::mem::take(&mut tries.silent))).collect()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    #[test]
    fn only_a_known_name_is_a_host() {
        let mut hosts = Hosts::new(["DB.example".into(), "10.0.0.7".into()]);
        hosts.local_port = Some(7600);
        let local = Some("192.0.2.1".parse().unwrap());
        let allow = |uri: &str, names: &[&str]| {
            let mut headers = HeaderMap::new();
            for name in names {
                headers.append(header::HOST, HeaderValue::from_str(name).unwrap());
            }
            hosts.allow(&uri.parse().unwrap(), &headers, local)
        };
        for name in [
            "127.0.0.1:1",
            "127.9.9.9",
            "[::1]:7600",
            "[::ffff:127.0.0.1]",
            "db.example",
            "db.example.:443",
            "10.0.0.7",
            "192.0.2.1:80",
            "localhost:7600",
            "LocalHost:7600",
        ] {
            assert!(allow("/", &[name]), "{name}");
        }
        for name in [
            "",
            "a",
            "a.example",
            "localhost",
            "localhost:",
            "localhost:7601",
            "localhost.:7600",
            "a.localhost:7600",
            "x@localhost:7600",
            "localhost.a.example",
            "127.0.0.1.",
            "127.0.0.1.:7600",
            "127.0.0.1:x",
            "127.0.0.1:99999",
            "127.0.0.1.a.example",
            "db.example.org",
            "10.0.0.8",
            "x@127.0.0.1",
            "127.0.0.1:7600@a.example",
            "127.0.0.1/a",
            "2130706433",
            "[::2]",
            "local host",
        ] {
            assert!(!allow("/", &[name]), "{name}");
        }
        assert!(!allow("/", &[]) && !allow("/", &["127.0.0.1", "127.0.0.1"]));
        assert!(allow("http://127.0.0.1/a", &["127.0.0.1"]));
        assert!(!allow("http://a.example/a", &["127.0.0.1"]));
        // A server for other computers has no such name.
        let mut headers = HeaderMap::new();
        headers.append(header::HOST, HeaderValue::from_static("localhost:7600"));
        assert!(!Hosts::default().allow(&"/".parse().unwrap(), &headers, local));
    }

    #[test]
    fn many_wrong_tokens_must_wait_longer_each_time() {
        let logins = Logins::default();
        let (one, other) = ("192.0.2.1".parse().unwrap(), "192.0.2.2".parse().unwrap());
        let mut now = Instant::now();
        assert_eq!((0..100).filter(|_| logins.failed(one, now).is_some()).count(), 80);
        assert_eq!(logins.failed(other, now), None);
        assert_eq!(logins.report(), [(Some(one), 80)]);
        assert!(logins.report().is_empty());
        let mut waits = Vec::new();
        for _ in 0..8 {
            let wait = (0..100).find_map(|_| logins.failed(one, now)).unwrap();
            waits.push(wait.as_secs());
            now += wait;
        }
        assert_eq!(waits, [1, 2, 4, 8, 16, 32, 60, 60]);
        now += FORGET * 2;
        assert_eq!(logins.failed(one, now), None);
        // Many networks need no more memory.
        for i in 0..10_000_u32 {
            logins.failed(std::net::Ipv4Addr::from(i).into(), now);
        }
        assert!(logins.lock().len() <= MAX_NETWORKS + 1);
    }
}
