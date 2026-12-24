//! Saved answers: a client that got no answer to a write can send it again, and it runs only once.
//!
//! The client gives each write a random key. The file keeps the key and a short answer in the commit
//! of the write, so there is never one without the other. An answer has no values of records.

use std::time::Duration;

use lobster_store::{Direction, Error as StoreError, Feature, Tree};
use serde::{Deserialize, Serialize};

use crate::error::InputError;
use crate::{Database, Result, Snapshot, Timestamp, Writer, keys};

/// The client, the key: the time, the hash of the request and the answer.
const ANSWERS_TREE: &str = "saved_answers";
/// The client, the time, the key.
const TIMES_TREE: &str = "saved_answer_times";
/// The bytes before the answer in a value.
const HEAD: usize = 40;
/// The time in which a repeated write gets its first answer.
const LIFE: Duration = Duration::from_secs(60 * 60);
/// The file keeps an answer longer, because the clock of the computer can jump.
const KEPT: Duration = Duration::from_secs(70 * 60);
/// The most answers of one client.
const MAX_ANSWERS: u64 = if cfg!(test) { 20 } else { 200_000 };
/// Each new answer removes at most this many old ones. It must be more than one.
const MAX_REMOVED: usize = 8;
/// The most new ids in one answer. A longer list in a file is damage.
const MAX_IDS: u64 = 1 << 20;

/// A write that a client can repeat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequestKey {
    /// A hash of the secret of the client.
    pub client: [u8; 16],
    /// A hash of the random key that the client chose for this write.
    pub key: [u8; 16],
    /// A hash of the complete request.
    pub request: [u8; 32],
}

/// New records with ids in a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "(u32, u64, u64)", into = "(u32, u64, u64)")]
struct Ids {
    /// The number of the collection.
    of: u32,
    /// The first id, or 0 when somebody removed the records for ever.
    first: u64,
    count: u64,
}

impl From<(u32, u64, u64)> for Ids {
    fn from((of, first, count): (u32, u64, u64)) -> Self {
        Self { of, first, count }
    }
}

impl From<Ids> for (u32, u64, u64) {
    fn from(ids: Ids) -> Self {
        (ids.of, ids.first, ids.count)
    }
}

/// What the file keeps of the answer to a write.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedAnswer {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    ids: Vec<Ids>,
    /// How many records the client added, changed and deleted.
    pub inserted: u64,
    /// See [`Self::inserted`].
    pub updated: u64,
    /// See [`Self::inserted`].
    pub deleted: u64,
    /// The number of the change in the history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<u64>,
    /// The first answer had values that the writer added. The file does not keep them.
    pub had_defaults: bool,
}

/// What the file knows about a [`RequestKey`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Known {
    /// Nothing, so the write can run.
    New,
    /// The client used the key for another request.
    OtherRequest,
    /// The write is saved, and this is its answer.
    Saved(SavedAnswer),
}

impl SavedAnswer {
    /// The ids of the new records, in the order of the request. An id is 0 when somebody removed the
    /// record for ever with [`Writer::purge`].
    pub fn ids(&self) -> Vec<u64> {
        let one = |ids: &Ids| {
            let (first, step) = (ids.first, u64::from(ids.first > 0));
            (0..ids.count).map(move |i| first + i * step)
        };
        self.ids.iter().flat_map(one).collect()
    }

    fn add(&mut self, of: u32, id: u64) {
        match self.ids.last_mut() {
            Some(last) if last.of == of && last.first + last.count == id => last.count += 1,
            _ => self.ids.push(Ids { of, first: id, count: 1 }),
        }
    }

    /// Puts a 0 in the place of an id. The other ids must keep their places.
    fn forget(&mut self, of: u32, id: u64) -> bool {
        let has_it = |ids: &Ids| {
            ids.of == of && ids.first > 0 && (ids.first..ids.first + ids.count).contains(&id)
        };
        let Some(i) = self.ids.iter().position(has_it) else { return false };
        let Ids { first, count, .. } = self.ids[i];
        let parts = [(first, id - first), (0, 1), (id + 1, first + count - id - 1)];
        let parts = parts.into_iter().filter(|(_, count)| *count > 0);
        self.ids.splice(i..=i, parts.map(|(first, count)| Ids { of, first, count }));
        true
    }

    fn is_valid(&self) -> bool {
        let mut left = MAX_IDS;
        self.ids.iter().all(|ids| {
            let fits = left.checked_sub(ids.count);
            left = fits.unwrap_or(0);
            fits.is_some() && ids.count > 0 && ids.first.checked_add(ids.count).is_some()
        })
    }
}

/// An entry of [`ANSWERS_TREE`].
struct Entry {
    at: u64,
    request: [u8; 32],
    answer: SavedAnswer,
}

impl Entry {
    fn read(bytes: &[u8]) -> Result<Self> {
        let (at, rest) = bytes.split_first_chunk().ok_or_else(damaged)?;
        let (request, answer) = rest.split_first_chunk().ok_or_else(damaged)?;
        let answer: SavedAnswer = serde_json::from_slice(answer).map_err(|_| damaged())?;
        if !answer.is_valid() {
            return Err(damaged());
        }
        Ok(Self { at: u64::from_be_bytes(*at), request: *request, answer })
    }

    fn write(&self) -> Result<Vec<u8>> {
        let mut bytes = Vec::with_capacity(HEAD + 100);
        bytes.extend_from_slice(&self.at.to_be_bytes());
        bytes.extend_from_slice(&self.request);
        serde_json::to_writer(&mut bytes, &self.answer).map_err(|_| damaged())?;
        Ok(bytes)
    }
}

fn damaged() -> crate::Error {
    StoreError::Corrupt("a saved answer is not valid".into()).into()
}

fn micros(at: Timestamp) -> u64 {
    u64::try_from(at.micros()).unwrap_or(0)
}

/// Older answers than this do not count any more.
fn oldest(now: Timestamp) -> u64 {
    micros(now).saturating_sub(KEPT.as_micros() as u64)
}

impl RequestKey {
    fn place(&self) -> Vec<u8> {
        [self.client, self.key].concat()
    }

    fn time(&self, at: u64) -> Vec<u8> {
        [&self.client[..], &at.to_be_bytes(), &self.key].concat()
    }

    fn find(&self, answers: &Tree<'_>, now: Timestamp) -> Result<Known> {
        let Some(bytes) = answers.get(&self.place())? else { return Ok(Known::New) };
        let entry = Entry::read(&bytes)?;
        Ok(if entry.at < oldest(now) {
            Known::New
        } else if entry.request == self.request {
            Known::Saved(entry.answer)
        } else {
            Known::OtherRequest
        })
    }
}

impl Database {
    /// The time in which a client can repeat a write, see [`Writer::keep_answer`]. `None` when the
    /// file has the first format, which has no place for answers.
    pub fn answer_life(&self) -> Option<Duration> {
        (!self.is_old_format()).then_some(LIFE)
    }
}

impl Snapshot {
    /// Finds the answer to a write. Another writer can add it at this moment, so look again in the
    /// transaction of the write.
    pub fn known(&self, key: &RequestKey, now: Timestamp) -> Result<Known> {
        key.find(&self.tree(ANSWERS_TREE)?, now)
    }
}

impl Writer<'_> {
    /// Finds the answer to a write. Look at the rights of the client before it gets the answer.
    pub fn known(&self, key: &RequestKey, now: Timestamp) -> Result<Known> {
        key.find(&self.txn.tree(ANSWERS_TREE)?, now)
    }

    /// Returns `false` when the client has too many answers in the file. None of them can go away
    /// early, so the client must wait.
    pub fn has_place_for_answer(&self, key: &RequestKey, now: Timestamp) -> Result<bool> {
        let start = [&key.client[..], &oldest(now).to_be_bytes()].concat();
        let end = keys::successor(key.client.to_vec());
        Ok(self.txn.tree(TIMES_TREE)?.count(&start, end.as_deref())? < MAX_ANSWERS)
    }

    /// Adds the id of a new record to an answer.
    pub fn add_to_answer(&self, answer: &mut SavedAnswer, collection: &str, id: u64) -> Result<()> {
        let c = self.catalog.position(collection)?;
        answer.add(self.catalog.collections[c].number, id);
        Ok(())
    }

    /// Keeps the answer to this write in the same commit. Call [`Self::known`] and
    /// [`Self::has_place_for_answer`] before the first change.
    pub fn keep_answer(
        &mut self,
        key: &RequestKey,
        now: Timestamp,
        answer: SavedAnswer,
    ) -> Result<()> {
        if !answer.is_valid() {
            return Err(InputError::new("a write with a key has too many new records").into());
        }
        // An older program would not keep its promise to run each write once.
        self.txn.use_feature(Feature::SavedAnswers)?;
        self.remove_old_answers(&key.client, oldest(now))?;
        // The same key can have an old answer.
        self.remove_answer(&key.place())?;
        let entry = Entry { at: micros(now), request: key.request, answer };
        self.txn.put(ANSWERS_TREE, &key.place(), &entry.write()?)?;
        self.txn.put(TIMES_TREE, &key.time(entry.at), &[])?;
        Ok(())
    }

    fn remove_answer(&mut self, place: &[u8]) -> Result<()> {
        let Some(bytes) = self.txn.tree(ANSWERS_TREE)?.get(place)? else { return Ok(()) };
        let at = bytes.first_chunk::<8>().ok_or_else(damaged)?;
        let (client, key) = place.split_at_checked(16).ok_or_else(damaged)?;
        let time = [client, at, key].concat();
        self.txn.delete(TIMES_TREE, &time)?;
        self.txn.delete(ANSWERS_TREE, place)?;
        Ok(())
    }

    /// Removes some old answers: first those of this client, then those of clients that do not come
    /// back.
    fn remove_old_answers(&mut self, client: &[u8; 16], oldest: u64) -> Result<()> {
        let times = self.txn.tree(TIMES_TREE)?;
        let mut old = Vec::new();
        find_old(&times, client, oldest, &mut old)?;
        let mut from = Some(Vec::new());
        while let Some(start) = from.filter(|_| old.len() < MAX_REMOVED) {
            let mut range = times.range(&start, None, Direction::Forward)?;
            let Some(entry) = range.next_entry()? else { break };
            let other = *entry.key().first_chunk::<16>().ok_or_else(damaged)?;
            if other != *client {
                find_old(&times, &other, oldest, &mut old)?;
            }
            from = keys::successor(other.to_vec());
        }
        old.iter().try_for_each(|place| self.remove_answer(place))
    }

    /// Removes the id of a record from all answers.
    pub(crate) fn forget_in_answers(&mut self, c: usize, id: u64) -> Result<()> {
        let number = self.catalog.collections[c].number;
        let mut changed = Vec::new();
        let answers = self.txn.tree(ANSWERS_TREE)?;
        let mut range = answers.range(&[], None, Direction::Forward)?;
        while let Some(found) = range.next_entry()? {
            let mut entry = Entry::read(&found.value()?)?;
            if entry.answer.forget(number, id) {
                changed.push((found.key().to_vec(), entry.write()?));
            }
        }
        for (place, bytes) in changed {
            self.txn.put(ANSWERS_TREE, &place, &bytes)?;
        }
        Ok(())
    }
}

/// Adds the places of old answers of one client, until there are [`MAX_REMOVED`].
fn find_old(
    times: &Tree<'_>,
    client: &[u8; 16],
    oldest: u64,
    old: &mut Vec<Vec<u8>>,
) -> Result<()> {
    let end = [&client[..], &oldest.to_be_bytes()].concat();
    let mut range = times.range(client, Some(&end), Direction::Forward)?;
    while old.len() < MAX_REMOVED
        && let Some(entry) = range.next_entry()?
    {
        let key = entry.key().get(24..).ok_or_else(damaged)?;
        old.push([client, key].concat());
    }
    Ok(())
}

/// Reads all answers, and looks for the time of each one.
pub(crate) fn check_answers(snapshot: &Snapshot) -> Result<()> {
    let (answers, times) = (snapshot.tree(ANSWERS_TREE)?, snapshot.tree(TIMES_TREE)?);
    if answers.len() != times.len() {
        return Err(damaged());
    }
    let mut range = answers.range(&[], None, Direction::Forward)?;
    while let Some(found) = range.next_entry()? {
        let entry = Entry::read(&found.value()?)?;
        let (client, key) = found.key().split_at_checked(16).ok_or_else(damaged)?;
        let time = [client, &entry.at.to_be_bytes(), key].concat();
        if key.len() != 16 || times.get(&time)?.is_none() {
            return Err(damaged());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
