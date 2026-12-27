//! A copy of all notes in memory, in a form that a recall can compare fast.
//!
//! To read a note from the file costs more than to compare it: its pages must be there, and each word
//! must be found again. So the second recall of a program makes this copy, and the next ones use it.
//! A commit only writes down which notes it changed, and the next recall reads these again.
//!
//! The copy has the notes of everybody. It is no answer: a recall looks at each note in it with the same
//! rules as at a record, and all numbers for the rank come from the notes that the client can get.

use std::collections::{BTreeSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use lobster_store::Tree;

use super::copy::Copy;
use crate::Result;

/// The most changed notes that wait for a recall. With more, the next one reads all notes again. It is
/// also the most that other recalls wait for.
const MAX_CHANGES: usize = 1_024;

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
                if !copy.has_many_old_words(MAX_CHANGES) =>
            {
                match self.changed(before, commit) {
                    Some(changed) => {
                        let has_all = changed.is_empty()
                            || Arc::make_mut(&mut copy).read_again(&changed, records)?;
                        if has_all { self.fitting(copy, records) } else { All::Reading }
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

#[cfg(test)]
mod tests;
