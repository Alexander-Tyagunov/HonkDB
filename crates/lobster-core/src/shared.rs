//! Shared commits: changes from many threads become durable with one commit.
//!
//! Each caller adds its change to a queue. The first one becomes the leader. It takes all changes
//! in the queue, runs them in one transaction and gives each caller its result. While it waits for
//! the disk, the queue fills again, and then the first caller in the queue is the next leader.

use std::collections::VecDeque;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use lobster_store::Error as StoreError;

use crate::{Database, Error, Result, Writer};

/// A commit with more changes would make the first callers wait too long.
const MAX_CHANGES: usize = 256;
/// The time in which changes run again after another one failed. It is about the time of a commit:
/// before that, to run them again costs less than one more commit.
const REPEAT_TIME: Duration = Duration::from_millis(10);

#[derive(Default)]
pub(crate) struct Queue(Mutex<Waiting>);

#[derive(Default)]
struct Waiting {
    changes: VecDeque<Box<dyn Change>>,
    has_leader: bool,
}

/// What a caller waits for.
enum Message<T> {
    Lead,
    Done(Result<T>),
}

/// One change with the place for its result.
trait Change: Send {
    /// Runs in a transaction that can be discarded, so it can run again.
    fn run(&mut self, writer: &mut Writer<'_>) -> Result<()>;
    /// Makes its caller the leader.
    fn lead(&self);
    fn finish(self: Box<Self>, result: Result<()>);
}

struct Request<F, T> {
    change: F,
    value: Option<T>,
    caller: SyncSender<Message<T>>,
}

impl<F, T> Change for Request<F, T>
where
    F: FnMut(&mut Writer<'_>) -> Result<T> + Send,
    T: Send,
{
    fn run(&mut self, writer: &mut Writer<'_>) -> Result<()> {
        self.value = Some((self.change)(writer)?);
        // A later change in the same commit must not repair or break this one, and an error at the
        // commit would fail all changes.
        writer.end_change()
    }

    // The caller waits until it has its result, so the messages below always arrive.
    fn lead(&self) {
        let _ = self.caller.send(Message::Lead);
    }

    fn finish(self: Box<Self>, result: Result<()>) {
        let Request { value, caller, .. } = *self;
        let value = result.and_then(|()| value.ok_or_else(stopped));
        let _ = caller.send(Message::Done(value));
    }
}

/// The right to commit. Drop gives it to the next caller, also after a panic.
struct Leader<'q>(&'q Queue);

impl Leader<'_> {
    fn take(&self) -> Vec<Box<dyn Change>> {
        let mut waiting = self.0.lock();
        let count = waiting.changes.len().min(MAX_CHANGES);
        waiting.changes.drain(..count).collect()
    }
}

impl Drop for Leader<'_> {
    fn drop(&mut self) {
        let mut waiting = self.0.lock();
        match waiting.changes.front() {
            Some(next) => next.lead(),
            None => waiting.has_leader = false,
        }
    }
}

impl Queue {
    fn lock(&self) -> MutexGuard<'_, Waiting> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds a change. Returns `true` when there is no leader, and the caller must become it.
    fn add(&self, change: Box<dyn Change>) -> bool {
        let mut waiting = self.lock();
        waiting.changes.push_back(change);
        !std::mem::replace(&mut waiting.has_leader, true)
    }
}

impl Database {
    /// Makes one change and returns when it is durable. Changes from other threads can share the
    /// commit, which is much faster than one commit for each.
    ///
    /// All of `change` is saved, or nothing when it returns an error. An error in another change
    /// has no effect on this one. `change` can run more than one time, and only the last run is
    /// saved, so it must have no effect outside the writer.
    pub fn change<T: Send + 'static>(
        &self,
        change: impl FnMut(&mut Writer<'_>) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        // There is room for both messages, so a leader never waits for a caller.
        let (caller, messages) = sync_channel(2);
        let mut must_lead = self.queue.add(Box::new(Request { change, value: None, caller }));
        loop {
            if must_lead {
                let leader = Leader(&self.queue);
                self.commit_all(leader.take());
            }
            match messages.recv() {
                Ok(Message::Done(result)) => return result,
                Ok(Message::Lead) => must_lead = true,
                Err(_) => return Err(stopped()),
            }
        }
    }

    /// Makes one change in a commit of its own, and returns when it is durable. It is for a change
    /// that can be slow, such as one of the schema or an undo: it runs exactly one time, because no
    /// other change can fail in its commit.
    pub fn change_alone<T>(&self, change: impl FnOnce(&mut Writer<'_>) -> Result<T>) -> Result<T> {
        let mut writer = self.write()?;
        let value = change(&mut writer)?;
        writer.commit()?;
        Ok(value)
    }

    fn commit_all(&self, mut changes: Vec<Box<dyn Change>>) {
        // A change that fails halfway leaves its first part in the transaction. The others then
        // run again in a new one, without it. After some time, only those before it do that, and
        // the rest gets its own commit. So many failures cannot repeat a slow change many times.
        let mut start = Instant::now();
        let mut later = Vec::new();
        // These failed after other changes in the same transaction. Their error can be about a value
        // that is not saved yet, so their callers get it only after the commit. The number is the
        // position: how many of `changes` ran before it in its transaction.
        let mut refused: Vec<(usize, Box<dyn Change>, Error)> = Vec::new();
        loop {
            if changes.is_empty() {
                if later.is_empty() {
                    return;
                }
                changes = std::mem::take(&mut later);
                start = Instant::now();
            }
            match self.try_all(&mut changes).map_err(|failure| *failure) {
                Ok(()) => {
                    changes.drain(..).for_each(|change| change.finish(Ok(())));
                    refused.drain(..).for_each(|(_, change, error)| change.finish(Err(error)));
                }
                Err((Some(failed), error)) => {
                    let change = changes.remove(failed);
                    // A change refused after this one saw a state that is no longer coming, so it
                    // runs again. After the time below, it waits for a later commit like the rest,
                    // and each commit is the end of at least one change, so this ends.
                    let again = refused.extract_if(.., |(position, ..)| *position > failed);
                    changes.extend(again.map(|(_, change, _)| change));
                    if start.elapsed() > REPEAT_TIME {
                        let mut rest = changes.split_off(failed);
                        rest.append(&mut later);
                        later = rest;
                    }
                    if failed == 0 {
                        change.finish(Err(error));
                    } else {
                        refused.push((failed, change, error));
                    }
                }
                Err((None, error)) => {
                    let refused = refused.drain(..).map(|(_, change, _)| change);
                    let all = changes.drain(..).chain(refused);
                    all.for_each(|change| change.finish(Err(copy(&error))));
                }
            }
        }
    }

    /// An error has the position of the change that failed, or `None` when the commit failed.
    fn try_all(
        &self,
        changes: &mut [Box<dyn Change>],
    ) -> std::result::Result<(), Box<(Option<usize>, Error)>> {
        let mut writer = self.write().map_err(|error| Box::new((None, error)))?;
        for (i, change) in changes.iter_mut().enumerate() {
            change.run(&mut writer).map_err(|error| Box::new((Some(i), error)))?;
        }
        writer.commit().map_err(|error| Box::new((None, error)))
    }
}

/// Another change in the same transaction panicked, so nothing was saved.
fn stopped() -> Error {
    StoreError::TransactionFailed.into()
}

/// All callers of a commit get its error.
fn copy(error: &Error) -> Error {
    match error {
        Error::Store(error) => error.copy().into(),
        Error::Input(error) => error.clone().into(),
    }
}
