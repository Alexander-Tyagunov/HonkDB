//! Saved answers: a client that got no answer to a write can send it again, and it runs only once.
//!
//! The client gives each write a random key. The file keeps the key and a short answer in the commit
//! of the write, so there is never one without the other. An answer has no values of records.

use std::collections::BTreeSet;
use std::time::Duration;

use lobster_store::{Direction, Error as StoreError, Feature, Tree};
use serde::{Deserialize, Serialize};

use crate::ages::Ages;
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
/// The file keeps an answer longer. It goes away when it is older than this by the clock of the computer
/// and also by the one of [`Ages`], which cannot jump.
const KEPT: Duration = Duration::from_secs(70 * 60);
/// An answer from before the start of the program also goes away when it is older than this by the clock of
/// the computer. A program that never runs for [`KEPT`] would remove none without this.
const MAX_KEPT: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// The most answers of one client.
const MAX_ANSWERS: u64 = if cfg!(test) { 20 } else { 200_000 };
/// Each new answer removes at most this many old ones. It must be more than one.
const MAX_REMOVED: usize = 8;
/// The most new ids in one answer. A longer list in a file is damage.
const MAX_IDS: u64 = 1 << 20;

/// The bytes of the answers that [`Writer::forget_purged`] changes at a time.
const MAX_PART: usize = if cfg!(test) { 200 } else { 4 << 20 };

/// The keys and the values of some answers, and the start of the next part.
type Part = (Vec<(Vec<u8>, Vec<u8>)>, Option<Vec<u8>>);

/// A write that a client can repeat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequestKey {
    /// A hash of the secret of the client.
    pub client: [u8; 16],
    /// A hash of the random key that the client chose for this write.
    pub key: [u8; 16],
    /// A hash of the complete request that also needs the random key. With a plain hash, somebody with
    /// the file could test guesses of a short request.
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
    /// The numbers of the collections whose records the client changed, in their order. It is there
    /// only in a file with [`Feature::ChangedSchema`]: before the first rename, the names in the
    /// request say the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    collections: Option<Vec<u32>>,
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
        push(&mut self.ids, Ids { of, first: id, count: 1 });
    }

    /// Puts a 0 in the place of each id that `keep` refuses. The other ids keep their places.
    fn keep_only(&mut self, mut keep: impl FnMut(u32, u64) -> Result<bool>) -> Result<()> {
        let mut kept = Vec::with_capacity(self.ids.len());
        for ids in &self.ids {
            if ids.first == 0 {
                push(&mut kept, *ids);
                continue;
            }
            for id in ids.first..ids.first + ids.count {
                let first = if keep(ids.of, id)? { id } else { 0 };
                push(&mut kept, Ids { of: ids.of, first, count: 1 });
            }
        }
        self.ids = kept;
        Ok(())
    }

    /// Returns `true` when the answer has one of these records.
    fn has_one_of(&self, records: &BTreeSet<(u32, u64)>) -> bool {
        self.ids.iter().filter(|ids| ids.first > 0).any(|ids| {
            let run = (ids.of, ids.first)..(ids.of, ids.first + ids.count);
            records.range(run).next().is_some()
        })
    }

    fn is_valid(&self) -> bool {
        let mut left = MAX_IDS;
        let numbers = self.collections.as_deref().unwrap_or_default();
        numbers.is_sorted_by(|a, b| a < b)
            && self.ids.iter().all(|ids| {
                let fits = left.checked_sub(ids.count);
                left = fits.unwrap_or(0);
                fits.is_some() && ids.count > 0 && ids.first.checked_add(ids.count).is_some()
            })
    }
}

/// Adds a run, or makes the last one longer.
fn push(all: &mut Vec<Ids>, new: Ids) {
    let joins = |last: &Ids| {
        let next = if last.first == 0 { 0 } else { last.first + last.count };
        last.of == new.of && next == new.first
    };
    match all.last_mut() {
        Some(last) if joins(last) => last.count += new.count,
        _ => all.push(new),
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
fn oldest(now: Timestamp, ages: &Ages) -> u64 {
    let before = |age: Duration| micros(now).saturating_sub(age.as_micros() as u64);
    before(KEPT).min(ages.lowest(KEPT, before(MAX_KEPT)))
}

impl RequestKey {
    fn place(&self) -> Vec<u8> {
        [self.client, self.key].concat()
    }

    fn time(&self, at: u64) -> Vec<u8> {
        [&self.client[..], &at.to_be_bytes(), &self.key].concat()
    }

    fn find(&self, answers: &Tree<'_>, oldest: u64) -> Result<Known> {
        let Some(bytes) = answers.get(&self.place())? else { return Ok(Known::New) };
        let entry = Entry::read(&bytes)?;
        Ok(if entry.at < oldest {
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
        key.find(&self.tree(ANSWERS_TREE)?, oldest(now, &self.ages))
    }
}

impl Writer<'_> {
    /// Finds the answer to a write. Look at [`Self::can_have_answer`] before the client gets it.
    pub fn known(&self, key: &RequestKey, now: Timestamp) -> Result<Known> {
        key.find(&self.txn.tree(ANSWERS_TREE)?, oldest(now, &self.ages))
    }

    /// Returns `false` when the client has too many answers in the file. None of them can go away
    /// early, so the client must wait.
    pub fn has_place_for_answer(&self, key: &RequestKey, now: Timestamp) -> Result<bool> {
        let start = [&key.client[..], &oldest(now, &self.ages).to_be_bytes()].concat();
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
        mut answer: SavedAnswer,
    ) -> Result<()> {
        // The word of the feature is in this commit at the latest, so an older program never sees them.
        let has_numbers = self.catalog.check_retired(true).is_ok();
        answer.collections =
            has_numbers.then(|| self.change.touched.iter().copied().collect());
        if !answer.is_valid() {
            return Err(InputError::new("a write with a key has too many new records").into());
        }
        // An older program would not keep its promise to run each write once.
        self.txn.use_feature(Feature::SavedAnswers)?;
        self.remove_old_answers(&key.client, oldest(now, &self.ages))?;
        // When this change fails, the note only keeps other answers longer.
        self.ages.add(micros(now));
        // The same key can have an old answer.
        if let Some(bytes) = self.txn.tree(ANSWERS_TREE)?.get(&key.place())? {
            let at = u64::from_be_bytes(*bytes.first_chunk().ok_or_else(damaged)?);
            self.remove_answer(&key.time(at))?;
        }
        let entry = Entry { at: micros(now), request: key.request, answer };
        self.txn.put(ANSWERS_TREE, &key.place(), &entry.write()?)?;
        self.txn.put(TIMES_TREE, &key.time(entry.at), &[])?;
        Ok(())
    }

    /// Removes a key of [`TIMES_TREE`] and its answer. The time goes away in any case, so an entry of
    /// a damaged file cannot stop the next ones.
    fn remove_answer(&mut self, time: &[u8]) -> Result<()> {
        self.txn.delete(TIMES_TREE, time)?;
        let (client, rest) = time.split_at_checked(16).ok_or_else(damaged)?;
        let (at, key) = rest.split_at_checked(8).ok_or_else(damaged)?;
        let place = [client, key].concat();
        let answer = self.txn.tree(ANSWERS_TREE)?.get(&place)?;
        if answer.is_some_and(|bytes| bytes.starts_with(at)) {
            self.txn.delete(ANSWERS_TREE, &place)?;
        }
        Ok(())
    }

    /// Notes a collection whose records the client changes itself, not through a trigger.
    pub(crate) fn note_touched(&mut self, c: usize) {
        if !self.change.triggers.is_running() {
            self.change.touched.insert(self.catalog.collections[c].number);
        }
    }

    /// Returns `true` when the client can still write to all collections of a saved answer. An answer
    /// from before the first rename has only the numbers of new records. Then this gives `None`, and
    /// [`Self::can_repeat`] looks at the names in the request.
    pub fn can_have_answer(&self, answer: &SavedAnswer) -> Option<bool> {
        let Some(limits) = &self.change.limits else { return Some(true) };
        let can_write = |number: u32| limits.can_write_number(number);
        if !answer.ids.iter().all(|ids| can_write(ids.of)) {
            return Some(false);
        }
        let numbers = answer.collections.as_ref()?;
        Some(numbers.iter().all(|number| can_write(*number)))
    }

    /// Returns `true` when the client can still write to the collection that had this name before the
    /// first rename in the file. When a second collection had the name too, nobody can tell which one
    /// it was, so the result is `false`.
    pub fn can_repeat(&self, name: &str) -> bool {
        let Some(limits) = &self.change.limits else { return true };
        let old = self.catalog.old_names().iter().find(|old| old.name == name);
        let Some(now) = old.map_or(Some(name), |old| old.to.as_deref()) else { return false };
        self.catalog.collection(now).is_ok_and(|c| limits.can_write_number(c.number))
    }

    /// The answer for a client that perhaps has other rights now. It has a 0 in the place of each
    /// record that a client with a role cannot read, also when the record is gone.
    pub fn answer_for_client(&self, mut answer: SavedAnswer) -> Result<SavedAnswer> {
        if self.change.limits.is_some() {
            answer.keep_only(|of, id| {
                let c = self.catalog.collections.iter().position(|c| c.number == of);
                c.map_or(Ok(false), |c| Ok(!self.is_hidden(c, id)?))
            })?;
        }
        Ok(answer)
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
        old.iter().try_for_each(|time| self.remove_answer(time))
    }

    /// Removes the ids of the purged records from all answers. It reads each answer, so it runs one
    /// time at the end of a change. Then it also finds the answer to this change.
    pub(crate) fn forget_purged(&mut self) -> Result<()> {
        let purged = std::mem::take(&mut self.change.purged);
        if purged.is_empty() {
            return Ok(());
        }
        let mut next = Some(Vec::new());
        while let Some(start) = next {
            let (changed, rest) = self.without_ids(&purged, &start)?;
            for (place, bytes) in changed {
                self.txn.put(ANSWERS_TREE, &place, &bytes)?;
                self.check_memory()?;
            }
            next = rest;
        }
        Ok(())
    }

    /// Reads the answers from the key `start` on, and removes these records from them. Returns the
    /// answers that are different now, and the start of the next part. A part has a fixed size, so the
    /// answers are never all in the memory.
    fn without_ids(&self, purged: &BTreeSet<(u32, u64)>, start: &[u8]) -> Result<Part> {
        let answers = self.txn.tree(ANSWERS_TREE)?;
        let mut range = answers.range(start, None, Direction::Forward)?;
        let (mut changed, mut used) = (Vec::new(), 0);
        let most = self.change.work.part(MAX_PART);
        while let Some(found) = range.next_entry()? {
            self.change.work.tick()?;
            let mut entry = Entry::read(&found.value()?)?;
            if !entry.answer.has_one_of(purged) {
                continue;
            }
            entry.answer.keep_only(|of, id| Ok(!purged.contains(&(of, id))))?;
            let (place, bytes) = (found.key().to_vec(), entry.write()?);
            used += place.len() + bytes.len();
            // The first key after this one.
            let next = [&place[..], &[0]].concat();
            changed.push((place, bytes));
            if used >= most {
                return Ok((changed, Some(next)));
            }
        }
        Ok((changed, None))
    }
}

/// Adds the keys of [`TIMES_TREE`] of old answers of one client, until there are [`MAX_REMOVED`].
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
        old.push(entry.key().to_vec());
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
        if entry.answer.collections.is_some() && snapshot.catalog().check_retired(true).is_err() {
            return Err(damaged());
        }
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
