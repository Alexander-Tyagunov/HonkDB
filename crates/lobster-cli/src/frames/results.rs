//! The results of the frames, only in the memory.
//!
//! A result is stored under the name and the version of its frame, and never under its query. Two
//! frames thus never share one, also when they have equal queries and different roles.
//!
//! What can overlap, and why it is safe:
//!
//! - A refusal during a query: the refusal raises `epoch`, and a query stores its result only when the
//!   epoch is still the one of its start.
//! - A check that started before a refusal and ends after it: the same rule stops it.
//! - A stop or a change during a query: the definition is read again before the result is stored.
//! - Two requests without a result: `turn` lets one query run, and the other one finds its result.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::anyhow;
use serde_json::json;

use super::clock::Moment;
use super::definition::{Definition, Folder, Id};
use super::drawn::{Drawn, Finished};
use super::passes::Passes;
use super::reader::{Reader, Rights, Trouble};
use crate::log;
use crate::web::files::Schema;
use crate::web::memory::Memory;

/// The time between two checks of a token.
const CHECK: Duration = Duration::from_millis(if cfg!(test) { 100 } else { 30_000 });
/// Without a good check for this time, a result goes away.
const LOST: Duration = Duration::from_millis(if cfg!(test) { 1_000 } else { 60_000 });
/// The time until the next try after a refusal.
const AGAIN: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 5_000 });
/// A request waits for the query of another one. After this time, it gets "busy".
const TURN: Duration = Duration::from_secs(10);
/// All finished 3D views together.
const MOST_BYTES: usize = 512 << 20;

struct Stored {
    version: u64,
    drawn: Arc<Drawn>,
    made: Moment,
}

#[derive(Default)]
struct State {
    stored: Option<Stored>,
    /// The version and the start of the last good check of the token.
    checked: Option<(u64, Moment)>,
    refused: Option<(u64, Moment)>,
    /// The number of refusals.
    epoch: u64,
    is_checking: bool,
}

#[derive(Default)]
struct Slot {
    /// The one query of the frame that can run.
    turn: tokio::sync::Mutex<()>,
    state: Mutex<State>,
}

impl Slot {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl State {
    fn is_checked(&self, version: u64, now: Moment) -> bool {
        self.checked.is_some_and(|(own, at)| own == version && now.since(at) < LOST)
    }

    /// The result, when it is young enough, and the time until there are new numbers.
    fn young(&self, definition: &Definition, now: Moment) -> Option<(Arc<Drawn>, Duration)> {
        let stored = self.stored.as_ref().filter(|own| own.version == definition.version)?;
        let left = refresh(definition).checked_sub(now.since(stored.made))?;
        (!left.is_zero()).then(|| (Arc::clone(&stored.drawn), left))
    }

    fn refuse(&mut self, version: u64) {
        self.stored = None;
        self.checked = None;
        self.refused = Some((version, Moment::now()));
        self.epoch += 1;
    }

    fn accept(&mut self, version: u64, start: Moment) {
        self.checked = Some((version, start));
        self.refused = None;
    }
}

fn refresh(definition: &Definition) -> Duration {
    Duration::from_secs(u64::from(definition.refresh_minutes) * 60)
}

/// Why a page gets no numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nothing {
    /// The page must show nothing now.
    Refused,
    /// The page can ask again.
    Later,
}

pub struct Results {
    folder: Folder,
    memory: Arc<Memory>,
    slots: Mutex<HashMap<Id, Arc<Slot>>>,
}

impl Results {
    pub fn new(folder: Folder, memory: Arc<Memory>) -> Self {
        Self { folder, memory, slots: Mutex::default() }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<Id, Arc<Slot>>> {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn slot(&self, id: &Id) -> Arc<Slot> {
        Arc::clone(self.lock().entry(id.clone()).or_default())
    }

    /// The numbers of a frame, and the time until there are new ones.
    pub async fn get(
        &self,
        id: &Id,
        definition: &Definition,
    ) -> Result<(Arc<Drawn>, Duration), Nothing> {
        let slot = self.slot(id);
        if let Some(found) = Self::now(&slot, definition) {
            return found;
        }
        let turn = tokio::time::timeout(TURN, slot.turn.lock()).await;
        let _turn = turn.map_err(|_| Nothing::Later)?;
        // The request before this one can have done the work.
        if let Some(found) = Self::now(&slot, definition) {
            return found;
        }
        let (epoch, start) = (slot.lock().epoch, Moment::now());
        let read = self.read(id, definition).await;
        let is_current = self.is_current(id, definition);
        let stored = self.stored_bytes(id);
        let mut state = slot.lock();
        if state.epoch != epoch || !is_current {
            return Err(Nothing::Refused);
        }
        match read {
            Ok(drawn) if stored + drawn.size() > MOST_BYTES => {
                log::error("the results of all frames need too much memory");
                Err(Nothing::Later)
            }
            Ok(drawn) => {
                let (version, drawn) = (definition.version, Arc::new(drawn));
                let result = Arc::clone(&drawn);
                state.accept(version, start);
                state.stored = Some(Stored { version, drawn, made: start });
                Ok((result, refresh(definition).saturating_sub(Moment::now().since(start))))
            }
            Err(Trouble::Later(_)) => Err(Nothing::Later),
            Err(Trouble::Refused(_)) => {
                state.refuse(definition.version);
                drop(state);
                log_refusal(id);
                Err(Nothing::Refused)
            }
        }
    }

    /// The answer without a query, or `None` when only a query can give one.
    fn now(
        slot: &Slot,
        definition: &Definition,
    ) -> Option<Result<(Arc<Drawn>, Duration), Nothing>> {
        let (state, now) = (slot.lock(), Moment::now());
        // Each page asks again after a refusal, and the server must not get all of these requests.
        let is_refused =
            |(own, at): (u64, Moment)| own == definition.version && now.since(at) < AGAIN;
        if state.refused.is_some_and(is_refused) {
            return Some(Err(Nothing::Refused));
        }
        let found = state.young(definition, now)?;
        state.is_checked(definition.version, now).then_some(Ok(found))
    }

    /// Checks the token, and then reads the data.
    async fn read(&self, id: &Id, definition: &Definition) -> Result<Drawn, Trouble> {
        let reader = self.reader(id, definition)?;
        let schema = check(&reader, definition).await?;
        let Definition { title, shows, is_rounded, .. } = definition;
        let finished = Finished::read(&reader, &schema, title, shows, *is_rounded).await?;
        Ok(finished.store())
    }

    /// Nothing goes to the server for a frame that stopped or changed in the meantime.
    fn reader(&self, id: &Id, definition: &Definition) -> Result<Reader, Trouble> {
        let token = self.folder.token(id).map_err(Trouble::Refused)?;
        let (folder, own, version) = (self.folder.clone(), id.clone(), definition.version);
        let may_go = Box::new(move || is_version(&folder, &own, version));
        Reader::new(&definition.socket, token, Arc::clone(&self.memory), may_go)
            .map_err(Trouble::Refused)
    }

    fn is_current(&self, id: &Id, definition: &Definition) -> bool {
        is_version(&self.folder, id, definition.version)
    }

    fn stored_bytes(&self, except: &Id) -> usize {
        let slots: Vec<_> = self
            .lock()
            .iter()
            .filter(|(id, _)| *id != except)
            .map(|(_, s)| Arc::clone(s))
            .collect();
        let size = |slot: &Arc<Slot>| slot.lock().stored.as_ref().map_or(0, |own| own.drawn.size());
        slots.iter().map(size).sum()
    }

    /// Says if a page may still show what it has. It asks nobody.
    pub fn allows(&self, id: &Id, definition: &Definition) -> Result<(), Nothing> {
        let slot = self.lock().get(id).cloned().ok_or(Nothing::Later)?;
        let state = slot.lock();
        if state.refused.is_some_and(|(own, _)| own == definition.version) {
            return Err(Nothing::Refused);
        }
        let has_result = state.stored.as_ref().is_some_and(|own| own.version == definition.version);
        let is_good = has_result && state.is_checked(definition.version, Moment::now());
        is_good.then_some(()).ok_or(Nothing::Later)
    }

    /// Asks the server if the token of a stored result is still good.
    pub async fn check(&self, id: &Id, definition: &Definition) {
        let slot = self.slot(id);
        let epoch = {
            let mut state = slot.lock();
            if std::mem::replace(&mut state.is_checking, true) {
                return;
            }
            state.epoch
        };
        let start = Moment::now();
        let result = match self.reader(id, definition) {
            Ok(reader) => check(&reader, definition).await,
            Err(trouble) => Err(trouble),
        };
        let mut state = slot.lock();
        state.is_checking = false;
        if state.epoch != epoch {
            return;
        }
        match result {
            Ok(_) => state.accept(definition.version, start),
            Err(Trouble::Later(_)) => {}
            Err(Trouble::Refused(_)) => {
                state.refuse(definition.version);
                drop(state);
                log_refusal(id);
            }
        }
    }

    /// Removes the result of a frame that is not there any more.
    pub fn end(&self, id: &Id) {
        let slot = self.lock().remove(id);
        if let Some(slot) = slot {
            // A query that runs now must not store its result.
            slot.lock().refuse(0);
        }
    }

    pub fn end_all(&self) {
        let ids: Vec<Id> = self.lock().keys().cloned().collect();
        ids.iter().for_each(|id| self.end(id));
    }

    /// Removes all results that nobody may see any more. Returns the frames whose token needs a check.
    pub fn sweep(&self, passes: &Passes) -> Vec<(Id, Definition)> {
        let slots: Vec<(Id, Arc<Slot>)> =
            self.lock().iter().map(|(id, slot)| (id.clone(), Arc::clone(slot))).collect();
        let mut due = Vec::new();
        for (id, slot) in slots {
            let Ok(Some(definition)) = self.folder.live(&id) else {
                self.end(&id);
                continue;
            };
            let (mut state, now) = (slot.lock(), Moment::now());
            let version = definition.version;
            let is_old = state.stored.as_ref().is_some_and(|own| {
                own.version != version
                    || !state.is_checked(version, now)
                    || (state.young(&definition, now).is_none() && !passes.has_sessions(&id))
            });
            if is_old {
                state.stored = None;
            }
            let needs_check = state.checked.is_none_or(|(_, at)| now.since(at) >= CHECK);
            if state.stored.is_some() && needs_check && !state.is_checking {
                due.push((id, definition));
            }
        }
        due
    }
}

fn is_version(folder: &Folder, id: &Id, version: u64) -> bool {
    folder.live(id).is_ok_and(|own| own.is_some_and(|own| own.version == version))
}

/// The token must still be the one that the owner saw at publishing.
async fn check(reader: &Reader, definition: &Definition) -> Result<Schema, Trouble> {
    let (rights, schema) = reader.rights().await?;
    let Rights { database_role, last_day } = rights;
    if database_role != definition.database_role || last_day != definition.last_day {
        return Err(Trouble::Refused(anyhow!("the role or the last day of the token changed")));
    }
    Ok(schema)
}

/// The reason can have values of the database, so it is not in the log.
fn log_refusal(id: &Id) {
    let message = "the frame shows nothing now. To see the reason, run lobster frames test ID";
    log::line(&json!({ "event": "refused", "frame": id.to_string(), "message": message }));
}
