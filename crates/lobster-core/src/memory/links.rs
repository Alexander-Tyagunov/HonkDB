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
//! reached only from another start is not better than these `k`.

use std::cmp::{Ordering, Reverse};
use std::collections::{BinaryHeap, HashMap, HashSet};

use crate::Result;
use crate::database::damaged_schema;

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

/// A note on the way: its score, and its place among equal ones.
#[derive(PartialEq)]
struct Reached {
    score: f32,
    order: Reverse<(usize, u64)>,
}

impl Eq for Reached {}

impl PartialOrd for Reached {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Reached {
    fn cmp(&self, other: &Self) -> Ordering {
        self.score.total_cmp(&other.score).then_with(|| self.order.cmp(&other.order))
    }
}

/// Sorts the notes that fit, together with the ones that their links reach.
///
/// `ranked` has the notes with a word of the question, the best one first. In `pulls`, the first note of
/// a pair pulls the second one. It has only notes that the client can get, so that no hidden note
/// changes the result. The first `most` notes are exact, and
/// the others that fit follow in the order of their words.
pub(super) fn follow(ranked: &[(f32, u64)], pulls: &[(u64, u64)], most: usize) -> Vec<u64> {
    let best = ranked.first().map_or(0.0, |(score, _)| *score);
    if pulls.is_empty() || best <= 0.0 {
        return ranked.iter().map(|(_, id)| *id).collect();
    }
    let mut pulled: HashMap<u64, Vec<u64>> = HashMap::new();
    for (from, to) in pulls {
        pulled.entry(*from).or_default().push(*to);
    }
    // The place and the score of the words. A note without a word comes after all others.
    let words: HashMap<u64, (usize, f32)> =
        ranked.iter().enumerate().map(|(i, (score, id))| (*id, (i, score / best))).collect();
    let of = |id: u64| words.get(&id).copied().unwrap_or((ranked.len(), 0.0));
    let reached = |id: u64, score: f32| Reached { score, order: Reverse((of(id).0, id)) };
    let mut open: BinaryHeap<Reached> =
        ranked.iter().take(most).map(|(_, id)| reached(*id, of(*id).1)).collect();
    let (mut taken, mut found) = (HashSet::new(), Vec::new());
    while found.len() < most
        && let Some(Reached { score, order: Reverse((_, id)) }) = open.pop()
    {
        if !taken.insert(id) {
            continue;
        }
        found.push(id);
        for next in pulled.get(&id).into_iter().flatten().filter(|next| !taken.contains(next)) {
            let own = of(*next).1;
            open.push(reached(*next, own + PULL * (score - own).max(0.0)));
        }
    }
    found.extend(ranked.iter().map(|(_, id)| *id).filter(|id| !taken.contains(id)));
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
            let mut ranked: Vec<_> =
                (0..count).map(|id| (scores[id as usize], id)).filter(|(s, _)| *s > 0.0).collect();
            ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
            let exact = slow(&scores, &pulls);
            let most = 1 + random(6) as usize;
            let found = follow(&ranked, &pulls, most);
            let mut best: Vec<f32> = exact.iter().copied().filter(|score| *score > 0.0).collect();
            best.sort_by(|a, b| b.total_cmp(a));
            for (id, best) in found.iter().zip(&best).take(most) {
                assert!((exact[*id as usize] - best).abs() < 1e-5, "round {round}");
            }
            let different: HashSet<_> = found.iter().collect();
            assert_eq!(different.len(), found.len());
            assert!(ranked.iter().all(|(_, id)| different.contains(id)));
            assert!(pulls.is_empty() || found[0] == ranked[0].1 || exact[found[0] as usize] >= 1.0);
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
