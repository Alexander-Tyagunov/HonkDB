//! A copy of all notes in memory, in a form that a recall can compare fast.
//!
//! To read a note from the file costs more than to compare it: its pages must be there, and each word
//! must be found again. So the second recall of a program makes this copy, and the next ones use it.
//! A commit only writes down which notes it changed, and the next recall reads these again.
//!
//! The copy has the notes of everybody. It is no answer: a recall looks at each note in it with the same
//! rules as at a record, and all numbers for the rank come from the notes that the client can get.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ops::Bound;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use lobster_store::{Direction, Tree};

use super::about;
use super::head::{Content, Head};
use super::rank::{Counted, MIN_START, Question, fit, words};
use super::vector::Numbers;
use crate::database::damaged_schema;
use crate::{Result, Timestamp, keys};

/// The most changed notes that wait for a recall. With more, the next one reads all notes again. It is
/// also the most that other recalls wait for.
const MAX_CHANGES: usize = 1_024;
/// The bytes that a small part needs beside its content.
const PLACE: usize = 64;

/// The copy of the last recall, and the changes since then.
#[derive(Default)]
pub(crate) struct Notes {
    /// The most bytes of the copy. Without a place for all notes, there is none.
    most: usize,
    /// A recall locks it, and a writer only after a purge. So a save does not wait for a new copy.
    copy: Mutex<Option<Kept>>,
    changes: Mutex<Changes>,
}

/// A copy, the number of its collection, and the commit that it belongs to.
struct Kept {
    collection: u32,
    commit: u64,
    all: All,
}

enum All {
    Here(Arc<Copy>),
    /// To make the copy costs more than one recall, so a program with only one does not make it.
    NotYet,
    /// One recall makes the copy now.
    Reading,
    /// There was no place for this number of notes.
    TooLarge(u64),
}

/// The notes that each commit changed.
#[derive(Default)]
struct Changes {
    /// All changes after this commit are here.
    after: u64,
    commits: VecDeque<(u64, BTreeSet<u64>)>,
    count: usize,
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Notes {
    pub(crate) fn new(most: usize) -> Self {
        Self { most, ..Self::default() }
    }

    /// Writes down which notes a commit changes. The writer does it before its commit, so a recall can
    /// read a note again without a need, but it can never miss a change.
    pub(crate) fn add(&self, commit: u64, ids: BTreeSet<u64>) {
        let mut changes = lock(&self.changes);
        changes.count += ids.len();
        // An empty set is a change that nobody counted.
        if ids.is_empty() || changes.count > MAX_CHANGES {
            *changes = Changes { after: commit, ..Changes::default() };
        } else {
            changes.commits.push_back((commit, ids));
        }
    }

    /// Removes the copy, after a purge or a change of the history.
    pub(crate) fn clear(&self) {
        *lock(&self.copy) = None;
    }

    /// The notes that changed after one commit, until another one. `None` when nobody knows.
    fn changed(&self, after: u64, until: u64) -> Option<BTreeSet<u64>> {
        let changes = lock(&self.changes);
        let is_in = |commit: u64| after < commit && commit <= until;
        let commits = changes.commits.iter().filter(|(commit, _)| is_in(*commit));
        (after >= changes.after).then(|| commits.flat_map(|(_, ids)| ids).copied().collect())
    }

    /// Forgets the changes that the copy has.
    fn drop_until(&self, commit: u64) {
        let mut changes = lock(&self.changes);
        while changes.commits.front().is_some_and(|(first, _)| *first <= commit) {
            let ids = changes.commits.pop_front().map_or(0, |(_, ids)| ids.len());
            changes.count -= ids;
            changes.after = changes.after.max(commit);
        }
    }

    /// The copy for the commit of a snapshot. `records` are the notes there. It is `None` when the notes
    /// have no place, while another recall makes the copy, and for a snapshot from before it.
    pub(super) fn at(
        &self,
        collection: u32,
        commit: u64,
        records: &Tree<'_>,
    ) -> Result<Option<Arc<Copy>>> {
        // A view from before a purge must not bring the words back.
        if commit < lock(&self.changes).after {
            return Ok(None);
        }
        let mut place = lock(&self.copy);
        if place.as_ref().is_some_and(|kept| {
            kept.commit > commit
                || (kept.collection == collection && matches!(kept.all, All::Reading))
        }) {
            return Ok(None);
        }
        // After an error there is no copy, so nobody gets a half of the changes.
        let kept = place.take().filter(|kept| kept.collection == collection);
        let all = match kept {
            None => All::NotYet,
            // A new try costs much, so it waits until some notes are gone.
            Some(Kept { all: All::TooLarge(count), .. }) if records.len() > count / 4 * 3 => {
                All::TooLarge(count)
            }
            Some(Kept { commit: before, all: All::Here(mut copy), .. })
                if !copy.has_many_old_words() =>
            {
                match self.changed(before, commit) {
                    Some(changed) => {
                        if !changed.is_empty() {
                            Arc::make_mut(&mut copy).read_again(&changed, records)?;
                        }
                        self.fitting(copy, records)
                    }
                    None => All::Reading,
                }
            }
            Some(_) => All::Reading,
        };
        let is_reading = matches!(all, All::Reading);
        let copy = all.copy();
        *place = Some(Kept { collection, commit, all });
        drop(place);
        if is_reading {
            return self.read(collection, commit, records);
        }
        self.drop_until(commit);
        Ok(copy)
    }

    /// Makes a new copy. It can take long, so the other recalls do not wait and use the records.
    fn read(&self, collection: u32, commit: u64, records: &Tree<'_>) -> Result<Option<Arc<Copy>>> {
        let copy = Copy::read(records, self.most);
        let mut place = lock(&self.copy);
        // After a purge in the meantime, the copy can have a word that must go away.
        let is_mine = place.as_ref().is_some_and(|kept| {
            kept.commit == commit
                && kept.collection == collection
                && matches!(kept.all, All::Reading)
        });
        if !is_mine {
            return Ok(None);
        }
        *place = None;
        let all = self.fitting(Arc::new(copy?), records);
        let copy = all.copy();
        *place = Some(Kept { collection, commit, all });
        self.drop_until(commit);
        Ok(copy)
    }

    fn fitting(&self, copy: Arc<Copy>, records: &Tree<'_>) -> All {
        if copy.size() > self.most { All::TooLarge(records.len()) } else { All::Here(copy) }
    }
}

impl All {
    fn copy(&self) -> Option<Arc<Copy>> {
        if let Self::Here(copy) = self { Some(Arc::clone(copy)) } else { None }
    }
}

/// All notes, in the order of their ids.
#[derive(Clone, Default)]
pub(super) struct Copy {
    rows: BTreeMap<u64, Arc<Row>>,
    /// The number of each word. A word stays here when its last note goes away.
    words: Names,
    models: Names,
    /// The bytes of the rows.
    size: usize,
    /// The words in the notes, and in the ones that went away.
    used: usize,
    old: usize,
}

/// One note.
pub(super) struct Row {
    topic: Box<str>,
    about: Option<u32>,
    space: Option<Box<str>>,
    pinned: bool,
    until: Option<Timestamp>,
    role: Box<str>,
    updated: Timestamp,
    links: Box<[u64]>,
    record: Option<u64>,
    cites: Box<[about::Kept]>,
    /// The number of each different word, and its weight in the note.
    words: Box<[(u32, u32)]>,
    length: u32,
    /// The number of the model, and the numbers of the vector.
    vector: Option<(u32, Numbers)>,
}

/// The words and the model of a question, as the copy has them.
pub(super) struct Fits {
    /// For each word of the copy: 0, or one more than its position in `words`.
    places: Vec<u32>,
    /// The words that fit, with the positions in the question and how well.
    words: Vec<Vec<(usize, u32)>>,
    model: Option<u32>,
}

/// Gives a number to each word, from 0.
#[derive(Clone, Default)]
struct Names {
    numbers: BTreeMap<Box<[u8]>, u32>,
    size: usize,
}

impl Names {
    fn get(&self, name: &str) -> Option<u32> {
        self.numbers.get(name.as_bytes()).copied()
    }

    /// The number of a name. A new one gets the next number.
    fn add(&mut self, name: &str) -> u32 {
        if let Some(number) = self.get(name) {
            return number;
        }
        // The memory has no place for so many.
        let number = u32::try_from(self.numbers.len()).unwrap_or(u32::MAX);
        self.numbers.insert(name.as_bytes().into(), number);
        self.size += name.len() + PLACE;
        number
    }

    /// The names with the same first bytes, as far as a different word must have them to fit.
    fn with_start_of(&self, name: &[u8]) -> impl Iterator<Item = (&[u8], u32)> {
        let start = name[..name.len().min(MIN_START)].to_vec();
        let from = (Bound::Included(&start[..]), Bound::Unbounded);
        let names = self.numbers.range::<[u8], _>(from);
        let names = names.map(|(name, number)| (&**name, *number));
        names.take_while(move |(name, _)| name.starts_with(&start))
    }
}

impl Copy {
    /// Reads all notes, or as many as have a place.
    fn read(records: &Tree<'_>, most: usize) -> Result<Self> {
        let mut copy = Self::default();
        let mut range = records.range(&[], None, Direction::Forward)?;
        while copy.size() <= most
            && let Some(entry) = range.next_entry()?
        {
            let id = keys::id_of(entry.key()).ok_or_else(damaged_schema)?;
            copy.add(id, &entry.value()?)?;
        }
        Ok(copy)
    }

    fn read_again(&mut self, ids: &BTreeSet<u64>, records: &Tree<'_>) -> Result<()> {
        for id in ids {
            if let Some(row) = self.rows.remove(id) {
                self.size -= row.size();
                self.used -= row.words.len();
                self.old += row.words.len();
            }
            if let Some(bytes) = records.get(&keys::record(*id))? {
                self.add(*id, &bytes)?;
            }
        }
        Ok(())
    }

    /// The bytes in memory, nearly.
    fn size(&self) -> usize {
        self.size + self.words.size + self.models.size
    }

    fn has_many_old_words(&self) -> bool {
        self.old > self.used + MAX_CHANGES
    }

    fn add(&mut self, id: u64, bytes: &[u8]) -> Result<()> {
        let head = Head::read(bytes)?;
        let Content::Record(texts) = &head.content else { return Err(damaged_schema()) };
        let (mut found, mut length) = (Vec::new(), 0);
        for (text, weight) in texts.parts() {
            words(text, |word| {
                found.push((self.words.add(word), weight));
                length += weight;
            });
        }
        found.sort_unstable();
        found.dedup_by(|next, first| {
            let is_same = next.0 == first.0;
            first.1 += if is_same { next.1 } else { 0 };
            is_same
        });
        let vector = texts.vector()?.map(|(model, numbers)| (self.models.add(model), numbers));
        let row = Row {
            topic: head.topic.into(),
            about: head.about,
            space: head.space.map(Box::from),
            pinned: head.pinned,
            until: head.until,
            role: head.role.into(),
            updated: head.updated,
            links: head.links.into(),
            record: head.record,
            cites: head.cites.into(),
            words: found.into(),
            length,
            vector,
        };
        self.size += row.size();
        self.used += row.words.len();
        self.rows.insert(id, Arc::new(row));
        Ok(())
    }

    /// The notes in the order of their ids.
    pub(super) fn rows(&self) -> impl Iterator<Item = (u64, Head<'_>)> {
        self.rows.iter().map(|(id, row)| (*id, row.head()))
    }

    /// Finds the words of the copy that fit a word of the question.
    pub(super) fn fits(&self, question: &Question, model: Option<&str>) -> Fits {
        let mut fits: BTreeMap<u32, Vec<(usize, u32)>> = BTreeMap::new();
        for (i, asked) in question.words().iter().enumerate() {
            let asked = asked.as_bytes();
            // Nothing else fits a short word.
            let is_short = asked.len() < MIN_START;
            for (word, number) in self.words.with_start_of(asked) {
                let how = fit(asked, word);
                if how > 0 {
                    fits.entry(number).or_default().push((i, how));
                }
                if is_short {
                    break;
                }
            }
        }
        let mut places = vec![0; self.words.numbers.len()];
        for (place, number) in (1..).zip(fits.keys()) {
            places[*number as usize] = place;
        }
        let model = model.and_then(|model| self.models.get(model));
        Fits { places, words: fits.into_values().collect(), model }
    }
}

impl Row {
    fn head(&self) -> Head<'_> {
        Head {
            topic: &self.topic,
            about: self.about,
            space: self.space.as_deref(),
            pinned: self.pinned,
            until: self.until,
            role: &self.role,
            updated: self.updated,
            links: Cow::Borrowed(&self.links),
            record: self.record,
            cites: Cow::Borrowed(&self.cites),
            content: Content::Kept(self),
        }
    }

    /// Looks for the words of a question, with the same result as [`Question::count`].
    pub(super) fn count(&self, fits: &Fits) -> Counted {
        let mut counted = Counted { length: self.length, ..Counted::default() };
        for (number, weight) in &self.words {
            let place = fits.places[*number as usize];
            if place > 0 {
                for (i, how) in &fits.words[place as usize - 1] {
                    counted.counts[*i] += weight * how;
                }
            }
        }
        counted
    }

    /// How near the vector is to the one of the question, when both are of the same model.
    pub(super) fn near(&self, fits: &Fits, asked: Option<&(String, Numbers)>) -> Option<f32> {
        let (model, numbers) = self.vector.as_ref()?;
        let (_, asked) = asked.filter(|_| fits.model == Some(*model))?;
        asked.cosine(numbers)
    }

    /// The bytes in memory, nearly.
    fn size(&self) -> usize {
        let texts = self.topic.len() + self.space.as_ref().map_or(0, |space| space.len());
        let vector = self.vector.as_ref().map_or(0, |(_, numbers)| numbers.size());
        let records = size_of_val(&*self.cites);
        let lists = size_of_val(&*self.links) + records + size_of_val(&*self.words);
        size_of::<Self>() + PLACE + texts + self.role.len() + lists + vector
    }
}

#[cfg(test)]
mod tests;
