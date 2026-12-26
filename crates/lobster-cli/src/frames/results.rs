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
//! - A change of the role or of the schema during a query: the version after the last query is not the
//!   one from before the first, so there is no result. A change that is undone in between has the old
//!   version again. It changes no number, see [`super::kept`].
//! - Many frames without a result: two of them read at one time, and the others wait in a row.
//! - A reader who leaves during a query: the query goes on. Its result is for the next reader, and its
//!   failure starts a [`super::pause`] as each other one.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::anyhow;
use serde_json::json;
use tokio::sync::{OwnedMutexGuard, OwnedSemaphorePermit, Semaphore};

use super::clock::{Clock, Moment};
use super::definition::{Definition, Folder, Id};
use super::drawn::{Drawn, Finished, Wanted};
use super::pause::{Cost, Pause};
use super::reader::{Reader, Rights, Told};
use super::trouble::{Costly, Trouble};
use crate::log;
use crate::web::builds::{Builds, Reading};
use crate::web::identity::Server;
use crate::web::memory::Memory;
use crate::web::plot_data::Viewer;

/// The time between two checks of a token.
const CHECK: Duration = Duration::from_millis(if cfg!(test) { 100 } else { 30_000 });
/// Without a good check for this time, a result goes away.
const LOST: Duration = Duration::from_millis(if cfg!(test) { 1_000 } else { 60_000 });
/// The frames that read at one time. Each reading can need much work of the database server.
const READINGS: usize = 2;
/// The longest time for all requests and the work of one reading. Then its connection ends, and its
/// place is free.
pub(super) const LONGEST: Duration = Duration::from_secs(120);
/// A request waits for the query of another one and for a place. After this time, it gets "busy".
const TURN: Duration = Duration::from_secs(10);
/// A result of a role that reads only some records does not get older than this. The version of the
/// schema also changes with the condition of the role, and this limit does not depend on it.
const MOST_AGE: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 3_600 });
/// All stored results together.
const MOST_BYTES: usize = 512 << 20;

struct Stored {
    version: u64,
    /// No other result of this program has it.
    number: u64,
    /// The version of the schema that the role had.
    schema: String,
    drawn: Arc<Drawn>,
    made: Moment,
    /// The time until there are new numbers.
    lasts: Duration,
}

/// The numbers for a page.
pub struct Found {
    pub drawn: Arc<Drawn>,
    pub number: u64,
    /// The time until there are new numbers.
    pub next: Duration,
}

#[derive(Default)]
struct State {
    stored: Option<Stored>,
    /// The version and the start of the last good check of the token.
    checked: Option<(u64, Moment)>,
    /// The version that the last look at the token or the data refused.
    refused: Option<u64>,
    pause: Pause,
    /// The number of refusals.
    epoch: u64,
    is_checking: bool,
}

#[derive(Default)]
struct Slot {
    /// The one query of the frame that can run.
    turn: Arc<tokio::sync::Mutex<()>>,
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

    /// The result, when it is young enough.
    fn young(&self, version: u64, now: Moment) -> Option<Found> {
        let stored = self.stored.as_ref().filter(|own| own.version == version)?;
        let next = stored.lasts.checked_sub(now.since(stored.made))?;
        let drawn = Arc::clone(&stored.drawn);
        (!next.is_zero()).then_some(Found { drawn, number: stored.number, next })
    }

    fn refuse(&mut self, version: u64, cost: Cost, now: Moment) {
        self.stored = None;
        self.checked = None;
        self.refused = Some(version);
        self.pause.fail(version, Nothing::Refused, cost, now);
        self.epoch += 1;
    }

    /// The token is good. A result from before a change of the schema goes away, because the role can
    /// have lost the right to read it.
    fn accept(&mut self, version: u64, start: Moment, schema: &str) {
        self.checked = Some((version, start));
        self.refused = None;
        self.stored.take_if(|own| own.schema != schema);
    }
}

/// The time until a frame gets new numbers.
fn lasts(definition: &Definition, is_filtered: bool) -> Duration {
    let selected = Duration::from_secs(u64::from(definition.refresh_minutes) * 60);
    if is_filtered { selected.min(MOST_AGE) } else { selected }
}

/// Returns `true` when the numbers come earlier than the owner selected.
pub fn is_shorter(refresh_minutes: u32, is_filtered: bool) -> bool {
    is_filtered && u64::from(refresh_minutes) * 60 > MOST_AGE.as_secs()
}

/// Why a page gets no numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nothing {
    /// The page must show nothing now.
    Refused,
    /// The page can ask again.
    Later,
    /// The page shows other numbers than the stored ones, and needs new ones now.
    Old,
}

/// The numbers for a page, or why there are none.
type Answer = Result<Found, Nothing>;
/// The turn of a frame, and its place among all frames.
type Turn = (OwnedMutexGuard<()>, OwnedSemaphorePermit);

pub struct Results {
    folder: Folder,
    memory: Arc<Memory>,
    builds: Arc<Builds>,
    slots: Mutex<HashMap<Id, Arc<Slot>>>,
    /// The number of the last result.
    last: AtomicU64,
    /// The places for readings. Who waits longest gets the next one.
    pub(super) places: Arc<Semaphore>,
    pub(super) clock: Arc<Clock>,
}

impl Results {
    pub fn new(folder: Folder, memory: Arc<Memory>, builds: Arc<Builds>) -> Self {
        let (slots, last, clock) = (Mutex::default(), AtomicU64::new(0), Arc::default());
        let places = Arc::new(Semaphore::new(READINGS));
        Self { folder, memory, builds, slots, last, places, clock }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<Id, Arc<Slot>>> {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn slot(&self, id: &Id) -> Arc<Slot> {
        Arc::clone(self.lock().entry(id.clone()).or_default())
    }

    /// The numbers of a frame.
    pub async fn get(self: &Arc<Self>, id: &Id, definition: &Definition) -> Answer {
        let slot = self.slot(id);
        if let Some(found) = self.now(&slot, definition) {
            return found;
        }
        let turn = tokio::time::timeout(TURN, self.wait(&slot, definition)).await;
        let turn = match turn.map_err(|_| Nothing::Later)? {
            Ok(turn) => turn,
            Err(found) => return found,
        };
        let (own, id, definition) = (Arc::clone(self), id.clone(), definition.clone());
        // The request ends when its reader leaves. The reading must go on, or nobody sees its failure.
        let reading = tokio::spawn(async move {
            let _turn = turn;
            own.renew(&slot, &id, &definition).await
        });
        reading.await.unwrap_or(Err(Nothing::Later))
    }

    /// Waits until this frame can read. Returns the answer without a query when there is one before.
    ///
    /// Only one request of each frame waits for a place, so a frame with many readers does not get more
    /// places. A request that ends gives up its turn and its place in the row.
    async fn wait(&self, slot: &Slot, definition: &Definition) -> Result<Turn, Answer> {
        let turn = Arc::clone(&slot.turn).lock_owned().await;
        // The request before this one can have done the work.
        if let Some(found) = self.now(slot, definition) {
            return Err(found);
        }
        let Ok(place) = Arc::clone(&self.places).acquire_owned().await else {
            return Err(Err(Nothing::Later));
        };
        // A check of the token can end during the wait. Then the stored result is good again, or the
        // frame has a pause.
        match self.now(slot, definition) {
            Some(found) => Err(found),
            None => Ok((turn, place)),
        }
    }

    /// Reads new numbers and stores them. The caller has the turn of the frame and a place.
    async fn renew(&self, slot: &Slot, id: &Id, definition: &Definition) -> Answer {
        let (epoch, start) = (slot.lock().epoch, self.clock.now());
        let read = tokio::select! {
            // The time starts before the first request.
            biased;
            () = self.clock.wait(LONGEST) => {
                Err(Trouble::Later(Costly("the reading took too much time".to_owned()).into()))
            }
            read = self.read(id, definition) => read,
        };
        let is_current = self.is_current(id, definition);
        let stored = self.stored_bytes(id);
        let (mut state, now) = (slot.lock(), self.clock.now());
        if state.epoch != epoch || !is_current {
            return Err(Nothing::Refused);
        }
        match read {
            Ok((_, drawn, _)) if stored + drawn.size() > MOST_BYTES => {
                log::error("the results of all frames need too much memory");
                state.pause.fail(definition.version, Nothing::Later, Cost::Large, now);
                Err(Nothing::Later)
            }
            Ok((told, drawn, checked)) => {
                let (version, schema, drawn) = (definition.version, told.version, Arc::new(drawn));
                // Only its difference from the others counts, and not the order of other memory.
                let number = self.last.fetch_add(1, Ordering::Relaxed) + 1;
                let lasts = lasts(definition, told.is_filtered);
                let next = lasts.saturating_sub(now.since(start));
                let found = Found { drawn: Arc::clone(&drawn), number, next };
                // A long reading has a check of the token at its end, so its result can stay.
                state.accept(version, checked, &schema);
                state.pause.end();
                state.stored = Some(Stored { version, number, schema, drawn, made: start, lasts });
                Ok(found)
            }
            Err(ref trouble @ Trouble::Later(_)) => {
                state.pause.fail(definition.version, Nothing::Later, trouble.cost(), now);
                Err(Nothing::Later)
            }
            Err(ref trouble @ Trouble::Refused(_)) => {
                state.refuse(definition.version, trouble.cost(), now);
                drop(state);
                log_refusal(id);
                Err(Nothing::Refused)
            }
        }
    }

    /// The answer without a query, or `None` when only a query can give one.
    fn now(&self, slot: &Slot, definition: &Definition) -> Option<Answer> {
        let (state, now, version) = (slot.lock(), self.clock.now(), definition.version);
        let found = state.young(version, now).filter(|_| state.is_checked(version, now));
        found.map(Ok).or_else(|| state.pause.now(version, now).map(Err))
    }

    /// Checks the token, and then reads the data. Returns also the start of the last check, which
    /// comes after the last query.
    async fn read(
        &self,
        id: &Id,
        definition: &Definition,
    ) -> Result<(Told, Drawn, Moment), Trouble> {
        let reader = self.reader(id, definition)?;
        let told = check(&reader, definition).await?;
        let Definition { title, shows, kept, is_rounded, .. } = definition;
        let (is_rounded, viewer) = (*is_rounded, Viewer::Others);
        let wanted = Wanted { title, shows, kept: Some(kept), is_rounded, viewer };
        let (finished, _, checked) = Finished::read(&reader, &told, &wanted).await?;
        // The memory for the work stays taken until it ends.
        let work = move |_held| finished.store();
        let drawn = reader.place().await?.work(work).await;
        let drawn =
            drawn.map_err(|_| Trouble::Later(anyhow!("the work on a result stopped")))??;
        Ok((told, drawn, checked))
    }

    /// Nothing goes to the server for a frame that stopped or changed in the meantime.
    fn reader(&self, id: &Id, definition: &Definition) -> Result<Reader, Trouble> {
        let token = self.folder.token(id).map_err(Trouble::Refused)?;
        let (folder, own, version) = (self.folder.clone(), id.clone(), definition.version);
        let may_go = Box::new(move || is_version(&folder, &own, version));
        let reading = Reading::new(&self.builds, &self.memory);
        let clock = Arc::clone(&self.clock);
        let server = Server::socket(definition.socket.clone()).map_err(Trouble::Refused)?;
        Ok(Reader::new(server, token, reading, may_go, clock))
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

    /// Says if a page may still show the result with this number. It asks nobody.
    pub fn allows(&self, id: &Id, definition: &Definition, number: u64) -> Result<(), Nothing> {
        let slot = self.lock().get(id).cloned().ok_or(Nothing::Later)?;
        let state = slot.lock();
        if state.refused == Some(definition.version) {
            return Err(Nothing::Refused);
        }
        if !state.is_checked(definition.version, self.clock.now()) {
            return Err(Nothing::Later);
        }
        let is_same = state.stored.as_ref().is_some_and(|own| own.number == number);
        is_same.then_some(()).ok_or(Nothing::Old)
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
        let start = self.clock.now();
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
            Ok(told) => state.accept(definition.version, start, &told.version),
            Err(Trouble::Later(_)) => {}
            Err(ref trouble @ Trouble::Refused(_)) => {
                state.refuse(definition.version, trouble.cost(), self.clock.now());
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
            slot.lock().refuse(0, Cost::Small, self.clock.now());
        }
    }

    pub fn end_all(&self) {
        let ids: Vec<Id> = self.lock().keys().cloned().collect();
        ids.iter().for_each(|id| self.end(id));
    }

    /// Removes all results that nobody may see any more. Returns the frames whose token needs a check.
    pub fn sweep(&self) -> Vec<(Id, Definition)> {
        let slots: Vec<(Id, Arc<Slot>)> =
            self.lock().iter().map(|(id, slot)| (id.clone(), Arc::clone(slot))).collect();
        let mut due = Vec::new();
        for (id, slot) in slots {
            let Ok(Some(definition)) = self.folder.live(&id) else {
                self.end(&id);
                continue;
            };
            let (mut state, now) = (slot.lock(), self.clock.now());
            let version = definition.version;
            if state.young(version, now).is_none() || !state.is_checked(version, now) {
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

/// The token and the computed fields must still be the ones that the owner saw at publishing.
async fn check(reader: &Reader, definition: &Definition) -> Result<Told, Trouble> {
    let told = reader.rights().await?;
    let Rights { database_role, last_day } = &told.rights;
    if *database_role != definition.database_role || *last_day != definition.last_day {
        return Err(Trouble::Refused(anyhow!("the role or the last day of the token changed")));
    }
    definition.kept.check(&definition.shows, &told).map_err(Trouble::Refused)?;
    Ok(told)
}

/// The reason can have values of the database, so it is not in the log.
fn log_refusal(id: &Id) {
    let message = "the frame shows nothing now. To see the reason, run lobster frames test ID";
    log::line(&json!({ "event": "refused", "frame": id.to_string(), "message": message }));
}
