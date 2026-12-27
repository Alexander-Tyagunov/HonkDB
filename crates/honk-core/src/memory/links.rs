//! Links between notes: a recall also finds a note without a word of the question, when it is linked
//! to a note that fits.
//!
//! With the score `s` of the words, from 0 to 1, the score of a note `d` is
//!
//! ```text
//! f(d) = max(s(d), 0.3 * s(d) + 0.7 * f(n) for each note n that pulls d)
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

use crate::database::damaged_schema;
use crate::{Result, Timestamp};

/// The most links of a note.
pub(super) const MAX_LINKS: usize = 8;
/// How much of the score of a note comes to a linked one. `docs/memory.md` has the measurement.
const PULL: f32 = 0.7;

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

/// The place of a note among equal ones: a pinned one first, then the newest.
pub(super) type Newest = (bool, Timestamp, Reverse<u64>);

/// A note with its score for the question. The largest one is the best.
#[derive(Clone, Copy, Debug)]
pub(super) struct Fitting {
    pub(super) score: f32,
    pub(super) place: Newest,
}

impl Fitting {
    pub(super) fn id(&self) -> u64 {
        self.place.2.0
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
) -> Vec<u64> {
    let largest = best.first().map_or(0.0, |note| note.score);
    if largest <= 0.0 {
        return best.iter().map(Fitting::id).collect();
    }
    // The score of a note on the way. Among equal ones, the one with the better words is first.
    let mut open: BinaryHeap<(Fitting, Fitting)> = best.iter().map(|note| (*note, *note)).collect();
    let (mut taken, mut found) = (HashSet::new(), Vec::new());
    while found.len() < most
        && let Some((now, own)) = open.pop()
    {
        if !taken.insert(own.id()) {
            continue;
        }
        found.push(own.id());
        // A vector that is far away gives a score below 0. Such a note is no reason to show another.
        if now.score <= 0.0 {
            continue;
        }
        for next in pulled_by(own.id()) {
            if !taken.contains(&next.id()) {
                let score = next.score + PULL * (now.score - next.score).max(0.0);
                open.push((Fitting { score, ..next }, next));
            }
        }
    }
    found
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
                let place = (false, Timestamp::from_micros(0).unwrap(), Reverse(id));
                Fitting { score: scores[id as usize], place }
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
            for (id, best) in found.iter().zip(&best) {
                assert!((exact[*id as usize] - best).abs() < 1e-5, "round {round}");
            }
            let different: HashSet<_> = found.iter().collect();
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
