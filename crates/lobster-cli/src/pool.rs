//! A fixed number of threads for queries.
//!
//! The allocator of Linux keeps freed memory for each thread. With the large pool of the runtime,
//! each query can run on another thread, and the server kept more than two times its limit.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use tokio::sync::oneshot;

type Job = Box<dyn FnOnce() + Send>;

/// A clone uses the same threads. They end when the last clone is gone.
#[derive(Clone)]
pub struct Pool(Sender<Job>);

/// An expression has a limit for its levels and needs a small part of this. The rest is a reserve.
const STACK: usize = 8 << 20;

impl Pool {
    pub fn new(threads: usize) -> Self {
        let (sender, jobs) = channel();
        let jobs = Arc::new(Mutex::new(jobs));
        for _ in 0..threads {
            let jobs = Arc::clone(&jobs);
            let thread = thread::Builder::new().name("query".into()).stack_size(STACK);
            thread.spawn(move || work(&jobs)).expect("the system has no more threads");
        }
        Self(sender)
    }

    /// Runs `job`, also when nobody waits for it any more. Returns `None` when it panics.
    pub async fn run<T: Send + 'static>(
        &self,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> Option<T> {
        let (sender, result) = oneshot::channel();
        self.0.send(Box::new(move || drop(sender.send(job())))).ok()?;
        result.await.ok()
    }
}

fn work(jobs: &Mutex<Receiver<Job>>) {
    loop {
        let job = jobs.lock().unwrap_or_else(PoisonError::into_inner).recv();
        let Ok(job) = job else { return };
        // The panic is on the standard error already. This thread continues with the next job, and
        // the job owned all that it changed, except for locks that ignore a panic.
        let _ = catch_unwind(AssertUnwindSafe(job));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_panic_does_not_use_up_a_thread() {
        let pool = Pool::new(1);
        assert_eq!(pool.run(|| 1).await, Some(1));
        assert_eq!(pool.run(|| assert_eq!(1, 2, "a panic for the test")).await, None);
        assert_eq!(pool.run(|| 3).await, Some(3));
    }
}
