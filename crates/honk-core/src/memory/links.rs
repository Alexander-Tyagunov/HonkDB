//! Links between notes: a recall also finds a note without a word of the question, when it is linked
//! to a note that fits.
//!
//! With the score `s` of the words and the meaning, the score of a note `d` is
//!
//! ```text
//! f(d) = max(s(d), 0.4 * s(d) + 0.6 * f(n) for each note n that pulls d)
//! ```
//!
//! A note pulls the ones that it links to. It pulls a note that links to it only when the writer of
//! that note has the same rights or more. If not, a client with fewer rights could put its own notes
//! beside each note of the owner.
//!
//! A pulled score is never higher than the score of the note that pulled it. So the notes can be taken
//! with the best one first, as in the algorithm of Dijkstra, and a taken note never changes. The best
//! `k` notes come from at most `k` steps that start at the `k` best notes of the words: a note that is
//! reached only from another start is not better than these `k`. So a recall looks at the links of at
//! most `k` notes.

use std::cmp::{Ordering, Reverse};
use std::collections::{BinaryHeap, HashSet};

use super::compare;
use super::copy::Copy;
use super::head::Head;
use crate::database::damaged_schema;
use crate::{Result, Timestamp};

/// The most links of a note.
pub(super) const MAX_LINKS: usize = 8;
/// How much of the score of a note comes to a linked one. `docs/memory.md` has the measurement.
const PULL: f32 = 0.6;

/// The links as the record keeps them.
pub(super) fn to_text(links: &[u64]) -> Option<String> {
    let ids: Vec<String> = links.iter().map(u64::to_string).collect();
    (!ids.is_empty()).then(|| ids.join(" "))
}

/// Reads what [`to_text`] made.
pub(super) fn from_text(text: Option<&str>) -> Result<Vec<u64>> {
    let ids = text.into_iter().flat_map(|text| text.split(' '));
    ids.map(|id| id.parse().map_err(|_| damaged_schema())).collect()
}

/// The place of a note among equal ones: the group that is the nearest to the record of the question
/// first, then a pinned one, then the newest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Place {
    pub(super) group: Reverse<u8>,
    pub(super) pinned: bool,
    pub(super) updated: Timestamp,
    pub(super) id: Reverse<u64>,
}

/// A note with its score for the question. The largest one is the best.
#[derive(Clone, Copy, Debug)]
pub(super) struct Fitting {
    pub(super) score: f32,
    /// The meaning gives more of the score than the words.
    pub(super) is_meaning: bool,
    pub(super) place: Place,
}

/// A note that [`follow`] found.
#[derive(Clone, Copy, Debug)]
pub(super) struct Taken {
    pub(super) id: u64,
    pub(super) score: f32,
    /// The position of the note that pulled it, or `None` for a note with its own score.
    pub(super) from: Option<usize>,
    pub(super) is_meaning: bool,
}

impl Fitting {
    pub(super) fn id(&self) -> u64 {
        self.place.id.0
    }
}

impl PartialEq for Fitting {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Fitting {}

impl PartialOrd for Fitting {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Fitting {
    fn cmp(&self, other: &Self) -> Ordering {
        self.score.total_cmp(&other.score).then_with(|| self.place.cmp(&other.place))
    }
}

/// Finds the best `most` notes, also the ones that links reach, with the best one first.
///
/// `best` has the best `most` notes for the question, in order. `pulled_by` gives the notes that a note
/// pulls, with their own score. It must have only notes that the client can get, so that no hidden note
/// changes the result.
pub(super) fn follow(
    best: &[Fitting],
    pulled_by: impl Fn(u64) -> Vec<Fitting>,
    most: usize,
) -> Vec<Taken> {
    // The score of a note on the way. Among equal ones, the one with the better words is first.
    let mut open: BinaryHeap<(Fitting, Fitting, Option<usize>)> =
        best.iter().map(|note| (*note, *note, None)).collect();
    let (mut taken, mut found) = (HashSet::new(), Vec::new());
    while found.len() < most
        && let Some((now, own, from)) = open.pop()
    {
        if !taken.insert(own.id()) {
            continue;
        }
        let (id, score, is_meaning) = (own.id(), now.score, own.is_meaning);
        found.push(Taken { id, score, from, is_meaning });
        // A vector that is far away gives a score below 0. Such a note is no reason to show another.
        if now.score <= 0.0 {
            continue;
        }
        for next in pulled_by(own.id()) {
            if !taken.contains(&next.id()) {
                let score = next.score + PULL * (now.score - next.score).max(0.0);
                open.push((Fitting { score, ..next }, next, Some(found.len() - 1)));
            }
        }
    }
    found
}

/// Finds a note in a list in the order of the ids.
pub(super) fn of_id(notes: &[Fitting], id: u64) -> Option<&Fitting> {
    notes.binary_search_by_key(&id, Fitting::id).ok().map(|i| &notes[i])
}

/// The notes that the client can get, and the links between them.
pub(super) struct Graph<'a> {
    /// The place of each note and the position of its role, in the order of the ids.
    notes: Vec<(Place, usize)>,
    /// The few different roles.
    roles: Vec<String>,
    /// A note, and another one to which it has a link. The copy in memory has lists for it.
    links: Vec<(u64, u64)>,
    copy: Option<&'a Copy>,
}

impl<'a> Graph<'a> {
    pub(super) fn new(copy: Option<&'a Copy>) -> Self {
        Self { notes: Vec::new(), roles: Vec::new(), links: Vec::new(), copy }
    }

    pub(super) fn add(&mut self, place: Place, head: &Head<'_>) {
        let role = self.roles.iter().position(|role| role == head.role).unwrap_or_else(|| {
            self.roles.push(head.role.to_owned());
            self.roles.len() - 1
        });
        self.notes.push((place, role));
        if self.copy.is_none() {
            self.links.extend(head.links().iter().map(|other| (place.id.0, *other)));
        }
    }

    fn note(&self, id: u64) -> Option<&(Place, usize)> {
        self.notes.binary_search_by_key(&id, |(place, _)| place.id.0).ok().map(|i| &self.notes[i])
    }

    /// The notes that a note pulls: the ones that it has a link to, and the ones with a link to it from
    /// a writer with the same rights or more.
    pub(super) fn pulled_by(&self, id: u64, fitting: &[Fitting]) -> Vec<Fitting> {
        let Some((_, role)) = self.note(id) else { return Vec::new() };
        let (to, from): (Vec<u64>, Vec<u64>) = match self.copy {
            Some(copy) => {
                let to = copy.row(id).map(|head| head.links().to_vec());
                (to.unwrap_or_default(), copy.linked_to(id).to_vec())
            }
            // To read the notes takes longer than to look at all links for each note of an answer.
            None => (
                self.links.iter().filter(|link| link.0 == id).map(|link| link.1).collect(),
                self.links.iter().filter(|link| link.1 == id).map(|link| link.0).collect(),
            ),
        };
        let from = from.iter().filter_map(|from| {
            let other = self.note(*from)?;
            let rights = compare(&self.roles[other.1], &self.roles[*role]);
            rights.is_some_and(Ordering::is_ge).then_some(other)
        });
        let linked = to.iter().filter_map(|to| self.note(*to)).chain(from);
        // A note without a word of the question has no score of its own.
        let with_score = |place: Place| {
            let own = of_id(fitting, place.id.0).copied();
            own.unwrap_or(Fitting { score: 0.0, is_meaning: false, place })
        };
        linked.map(|(place, _)| with_score(*place)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The definition: change all scores until nothing changes.
    fn slow(scores: &[f32], pulls: &[(u64, u64)]) -> Vec<f32> {
        let mut now = scores.to_vec();
        for _ in 0..=scores.len() {
            for (from, to) in pulls {
                let own = scores[*to as usize];
                let pulled = own + PULL * (now[*from as usize] - own).max(0.0);
                now[*to as usize] = now[*to as usize].max(pulled);
            }
        }
        now
    }

    #[test]
    fn the_first_notes_are_the_best_of_all() {
        let mut state = 7_u64;
        let mut random = |below: u64| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) % below
        };
        for round in 0..500 {
            let count = 2 + random(30);
            let mut scores: Vec<f32> = (0..count).map(|_| random(8) as f32 / 7.0).collect();
            scores[random(count) as usize] = 1.0;
            let pulls: Vec<_> = (0..random(80)).map(|_| (random(count), random(count))).collect();
            let fitting = |id: u64| {
                let updated = Timestamp::from_micros(0).unwrap();
                let place = Place { group: Reverse(0), pinned: false, updated, id: Reverse(id) };
                Fitting { score: scores[id as usize], is_meaning: false, place }
            };
            let mut ranked: Vec<_> = (0..count).map(fitting).filter(|n| n.score > 0.0).collect();
            ranked.sort_by(|a, b| b.cmp(a));
            let exact = slow(&scores, &pulls);
            let most = 1 + random(6) as usize;
            ranked.truncate(most);
            let pulled_by = |id| {
                let of_note = pulls.iter().filter(|(from, _)| *from == id);
                of_note.map(|(_, to)| fitting(*to)).collect()
            };
            let found = follow(&ranked, pulled_by, most);
            let mut best: Vec<f32> = exact.iter().copied().filter(|score| *score > 0.0).collect();
            best.sort_by(|a, b| b.total_cmp(a));
            assert_eq!(found.len(), most.min(best.len()), "round {round}");
            for (found, best) in found.iter().zip(&best) {
                assert!((exact[found.id as usize] - best).abs() < 1e-5, "round {round}");
                assert!((exact[found.id as usize] - found.score).abs() < 1e-5, "round {round}");
            }
            for note in &found {
                let Some(from) = note.from else { continue };
                assert!(pulls.contains(&(found[from].id, note.id)), "round {round}");
            }
            let different: HashSet<_> = found.iter().map(|note| note.id).collect();
            assert_eq!(different.len(), found.len());
        }
    }

    #[test]
    fn the_text_of_links_is_read_back() {
        for links in [vec![], vec![3], vec![3, 17, u64::MAX]] {
            assert_eq!(from_text(to_text(&links).as_deref()).unwrap(), links);
        }
        assert!(from_text(Some("3  4")).is_err() && from_text(Some("x")).is_err());
    }
}
