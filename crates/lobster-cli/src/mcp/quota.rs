//! How often and how much at the same time one client can call.
//!
//! A query that nobody waits for any more still runs until its time ends. Without a quota, a client
//! that asks and goes away again and again could use all threads.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

/// The calls that a client can make at once, after a pause.
const BURST: f64 = 60.0;
/// The calls for each second after that.
const RATE: f64 = 10.0;
/// More names than this are only possible with that many tokens.
const MAX_CLIENTS: usize = 1024;

struct Client {
    calls: f64,
    at: Instant,
    running: usize,
}

/// A clone counts the same calls.
#[derive(Clone)]
pub struct Quota {
    clients: Arc<Mutex<HashMap<String, Client>>>,
    most: usize,
}

/// One call that runs. It counts until this is gone.
pub struct Call {
    quota: Quota,
    name: String,
}

impl Quota {
    /// Permits `most` calls of one client at the same time.
    pub fn new(most: usize) -> Self {
        Self { clients: Arc::default(), most: most.max(1) }
    }

    /// Counts a call, or tells the client why it must wait.
    pub fn start(&self, name: &str) -> Result<Call, String> {
        self.start_at(name, Instant::now())
    }

    fn start_at(&self, name: &str, now: Instant) -> Result<Call, String> {
        let mut clients = self.clients.lock().unwrap_or_else(PoisonError::into_inner);
        if clients.len() >= MAX_CLIENTS && !clients.contains_key(name) {
            let full = |client: &Client| client.calls + rest(client.at, now) >= BURST;
            clients.retain(|_, client| client.running > 0 || !full(client));
        }
        let new = Client { calls: BURST, at: now, running: 0 };
        let client = clients.entry(name.to_owned()).or_insert(new);
        client.calls = (client.calls + rest(client.at, now)).min(BURST);
        client.at = now;
        if client.running >= self.most {
            let most = self.most;
            return Err(format!(
                "this client has {most} running calls, which is the limit: wait for an answer"
            ));
        }
        if client.calls < 1.0 {
            return Err(format!("too many calls: at most {RATE} in a second. Wait one second"));
        }
        client.calls -= 1.0;
        client.running += 1;
        Ok(Call { quota: self.clone(), name: name.to_owned() })
    }
}

fn rest(from: Instant, to: Instant) -> f64 {
    to.saturating_duration_since(from).as_secs_f64() * RATE
}

impl Drop for Call {
    fn drop(&mut self) {
        let mut clients = self.quota.clients.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(client) = clients.get_mut(&self.name) {
            client.running = client.running.saturating_sub(1);
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use std::time::Duration;

    use super::*;

    #[test]
    fn one_client_cannot_take_the_calls_of_another() {
        let quota = Quota::new(2);
        let now = Instant::now();
        let held = [quota.start_at("a", now).unwrap(), quota.start_at("a", now).unwrap()];
        assert!(quota.start_at("a", now).err().unwrap().contains("2 running calls"));
        assert!(quota.start_at("b", now).is_ok());
        drop(held);
        for _ in 2..60 {
            drop(quota.start_at("a", now).unwrap());
        }
        assert!(quota.start_at("a", now).err().unwrap().contains("too many calls"));
        assert!(quota.start_at("b", now).is_ok());
        let later = now + Duration::from_millis(110);
        assert!(quota.start_at("a", later).is_ok());
        assert!(quota.start_at("a", later).is_err());
    }

    #[test]
    fn the_list_of_clients_has_a_limit() {
        let quota = Quota::new(1);
        let now = Instant::now();
        let held = quota.start_at("held", now).unwrap();
        for i in 0..MAX_CLIENTS * 2 {
            let later = now + Duration::from_secs(i as u64);
            drop(quota.start_at(&i.to_string(), later).unwrap());
        }
        assert!(quota.clients.lock().unwrap().len() <= MAX_CLIENTS);
        assert!(quota.start_at("held", now).is_err());
        drop(held);
    }
}
