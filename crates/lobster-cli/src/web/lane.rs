//! The places for checks of passwords, which need much time and memory.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Semaphore;

use super::api::broken;
use super::route::{Reply, Step};
use super::throttle::{Throttle, Who};

/// The most checks of a password at the same time. Each one uses a processor for some time.
pub const CHECKS: usize = 2;
/// The most requests that wait for a check, in the order in which they came. More of them get "busy"
/// at once.
pub const WAITING: usize = 64;
const CHECK_TIME: Duration = Duration::from_secs(20);

/// The places for password checks.
pub struct Lane {
    waiting: Arc<Semaphore>,
    running: Arc<Semaphore>,
}

impl Lane {
    pub fn new() -> Self {
        Self {
            waiting: Arc::new(Semaphore::new(WAITING)),
            running: Arc::new(Semaphore::new(CHECKS)),
        }
    }

    /// Runs the check of a password for `who`. A try that comes too early, or that finds no place, does
    /// not reach `work`. The caller tells the throttle when the password was correct.
    pub async fn check<T: Send + 'static>(
        &self,
        throttle: &Throttle,
        who: &Who,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Step<T> {
        throttle
            .enter(who)
            .map_err(|wait| Reply::wait(wait.as_secs() as u32 + 1, "There were too many tries."))?;
        // Without a place, nobody looked at the password.
        self.run(work).await.inspect_err(|_| throttle.cancel(who))
    }

    /// Uses a thread that can wait. The place stays taken until the check ends, also when the client
    /// goes away.
    async fn run<T: Send + 'static>(&self, work: impl FnOnce() -> T + Send + 'static) -> Step<T> {
        let waits = Arc::clone(&self.waiting).try_acquire_owned().map_err(|_| Reply::busy())?;
        let place = tokio::time::timeout(CHECK_TIME, Arc::clone(&self.running).acquire_owned());
        let place = place.await.ok().and_then(Result::ok).ok_or_else(Reply::busy)?;
        drop(waits);
        let task = tokio::task::spawn_blocking(move || {
            let _place = place;
            work()
        });
        task.await.map_err(|_| broken("a password check stopped"))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use hyper::StatusCode;

    use super::*;

    /// WEB-03
    #[tokio::test(flavor = "multi_thread")]
    async fn a_lane_has_a_limited_number_of_checks_and_of_waiting_requests() {
        let lane = Arc::new(Lane::new());
        let (now, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let mut all = tokio::task::JoinSet::new();
        for _ in 0..500 {
            let (lane, now, most) = (Arc::clone(&lane), Arc::clone(&now), Arc::clone(&most));
            all.spawn(async move {
                let check = lane.run(move || {
                    most.fetch_max(now.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(10));
                    now.fetch_sub(1, Ordering::SeqCst);
                });
                check.await.map_err(|reply| reply.status)
            });
        }
        let all = all.join_all().await;
        assert_eq!(most.load(Ordering::SeqCst), CHECKS);
        let done = all.iter().filter(|result| result.is_ok()).count();
        assert!((WAITING..200).contains(&done), "{done}");
        let is_busy = |result: &Result<(), StatusCode>| {
            result.is_ok() || *result == Err(StatusCode::SERVICE_UNAVAILABLE)
        };
        assert!(all.iter().all(is_busy));
        assert!(lane.run(|| ()).await.is_ok(), "the places are free again");
    }

    /// WEB-05
    #[tokio::test]
    async fn a_busy_server_does_not_count_as_a_wrong_password() {
        let (throttle, lane, who) = (Throttle::default(), Lane::new(), Who::Name("anna".into()));
        let all = Arc::clone(&lane.waiting).acquire_many_owned(WAITING as u32);
        let all = all.await.unwrap();
        for _ in 0..50 {
            let reply = lane.check(&throttle, &who, || ()).await.err().unwrap();
            assert_eq!(reply.status, StatusCode::SERVICE_UNAVAILABLE);
        }
        drop(all);
        for _ in 0..5 {
            assert!(lane.check(&throttle, &who, || ()).await.is_ok());
        }
        let reply = lane.check(&throttle, &who, || ()).await.err().unwrap();
        assert_eq!(reply.status, StatusCode::TOO_MANY_REQUESTS);
    }
}
