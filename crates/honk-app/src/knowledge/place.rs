//! Where each thing of the graph stands. A place has a meaning, and there is exactly one answer.
//!
//! **Notes.** Each note has a home in the cloud of its collection. It stands halfway between its home
//! and the middle of the notes that are linked to it. With the homes `h`, and `P` for the mean over the
//! linked notes, the places `x` are the solution of
//!
//! ```text
//! x = (h + P x) / 2
//! ```
//!
//! A note without links stays at home. What follows from this:
//!
//! - **One solution.** Each row of `P` has no negative number and the sum 1, so one step brings two
//!   different `x` nearer to each other by the factor 2 in the largest distance of a note. By the fixed
//!   point theorem of Banach there is exactly one solution, and the steps go to it from each start.
//! - **A known error.** For the factor 1/2, the same theorem says that after a step the error is not
//!   larger than the length of that step. So [`settle`] stops with a proof and not with a guess. Without
//!   the rounding of the numbers, the error halves at each step, for each number of notes and links.
//! - **It is a walk.** `x = sum of (1/2)^(k+1) P^k h`. This is the mean of the homes where a walk along the links ends that
//!   stops at each note with the chance 1/2, as in the `PageRank` of Page and Brin with a restart. So no
//!   note stands outside of the homes that its links reach.
//! - **It is calm.** A change of one note moves a note that is `k` links away by at most `2^-k` of the
//!   size of the graph.
//! - **The cost** is one look at each note and link for each step: `O((n + m) log(1 / error))`.
//!
//! It does not say that two notes cannot come very near to each other.
//!
//! **Homes.** The `k`-th note has the distance `cbrt(k + 1/2)` from the center, so each note has the same
//! volume, and a new note does not move the homes of the others.
//!
//! **Collections.** [`arrange`] puts related collections near each other. It lowers the stress, the
//! square of the relative error of all distances, with the steps of Gansner, Koren and North (2004). No
//! step makes it larger, so it settles. It can settle in a place that is good and not the best of all.
//! Then the smallest common factor moves the clouds apart, so that two of them never overlap.

use crate::scene::Vec3;

type Place = [f64; 3];

/// More collections than this are too many for a comparison of all pairs in each step.
const MANY: usize = 500;
const MAX_ROUNDS: usize = 200;
/// The room between two clouds.
const GAP: f64 = 2.0;

fn minus(a: Place, b: Place) -> Place {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn length(a: Place) -> f64 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}

/// Direction number `k` of an endless row that covers the sphere evenly: the sequence R2 of Roberts,
/// which is an additive recurrence, on the map of Archimedes that keeps areas.
pub fn direction(k: usize) -> Place {
    // The powers of the plastic number, the real solution of x^3 = x + 1.
    const A: f64 = 0.754_877_666_246_692_7;
    const B: f64 = 0.569_840_290_998_053_2;
    let k = k as f64 + 0.5;
    let up = 1.0 - 2.0 * (k * A).fract();
    let (sin, cos) = ((k * B).fract() * std::f64::consts::TAU).sin_cos();
    let flat = (1.0 - up * up).max(0.0).sqrt();
    [flat * cos, up, flat * sin]
}

/// The home of note number `k` of a cloud, from its center.
pub fn home(k: usize) -> Place {
    let far = (k as f64 + 0.5).cbrt();
    direction(k).map(|part| part * far)
}

/// The radius of a cloud with so many notes.
pub fn cloud(count: usize) -> f64 {
    (count as f64).cbrt() + 0.6
}

/// The linked notes of each note, one after the other.
struct Linked {
    starts: Vec<usize>,
    others: Vec<u32>,
}

impl Linked {
    fn new(count: usize, links: &[(u32, u32)]) -> Self {
        let mut both: Vec<(u32, u32)> =
            links.iter().filter(|(a, b)| a != b).flat_map(|(a, b)| [(*a, *b), (*b, *a)]).collect();
        // Two notes that name each other are one pair.
        both.sort_unstable();
        both.dedup();
        let mut starts = vec![0; count + 1];
        for (a, _) in &both {
            starts[*a as usize + 1] += 1;
        }
        for i in 0..count {
            starts[i + 1] += starts[i];
        }
        Self { starts, others: both.into_iter().map(|(_, b)| b).collect() }
    }

    fn of(&self, i: usize) -> &[u32] {
        &self.others[self.starts[i]..self.starts[i + 1]]
    }
}

/// The places of all notes, and an upper limit for the distance of each one from the exact solution.
pub fn settle(homes: &[Place], links: &[(u32, u32)], error: f64) -> (Vec<Place>, f64) {
    let linked = Linked::new(homes.len(), links);
    let mut now = homes.to_vec();
    let mut next = now.clone();
    let mut last = f64::MAX;
    loop {
        let mut step = 0.0_f64;
        for (i, place) in next.iter_mut().enumerate() {
            let others = linked.of(i);
            if others.is_empty() {
                continue;
            }
            let mut sum = [0.0; 3];
            for other in others {
                let at = now[*other as usize];
                sum = [sum[0] + at[0], sum[1] + at[1], sum[2] + at[2]];
            }
            let share = 0.5 / others.len() as f64;
            *place = [0, 1, 2].map(|axis| 0.5 * homes[i][axis] + share * sum[axis]);
            step = step.max(length(minus(*place, now[i])));
        }
        std::mem::swap(&mut now, &mut next);
        // Rounding can stop the steps from getting smaller, but only far below each useful error.
        if step <= error || step >= last {
            return (now, step);
        }
        last = step;
    }
}

/// How many links are between two collections, on the shortest way. `None` is no way.
fn hops(count: usize, links: &[(u32, u32)]) -> Vec<Vec<Option<u32>>> {
    let linked = Linked::new(count, links);
    let from = |start: usize| {
        let mut found = vec![None; count];
        found[start] = Some(0);
        let mut row = vec![start];
        let mut at = 0;
        while let Some(i) = row.get(at).copied() {
            at += 1;
            for other in linked.of(i) {
                let other = *other as usize;
                if found[other].is_none() {
                    found[other] = found[i].map(|hops: u32| hops + 1);
                    row.push(other);
                }
            }
        }
        found
    };
    (0..count).map(from).collect()
}

/// The centers of clouds with these radii. `links` are between related clouds.
pub fn arrange(radii: &[f64], links: &[(u32, u32)]) -> Vec<Place> {
    let count = radii.len();
    let largest = radii.iter().copied().fold(0.0, f64::max);
    // The first one is in the middle.
    let start = |i: usize| {
        let far = (i as f64).cbrt() * (2.0 * largest + GAP);
        direction(i).map(|part| part * far)
    };
    let mut places: Vec<Place> = (0..count).map(start).collect();
    if count <= MANY {
        let hops = hops(count, links);
        let most = hops.iter().flatten().flatten().max().map_or(1, |most| most + 1);
        let wanted =
            |a: usize, b: usize| radii[a] + radii[b] + GAP * f64::from(hops[a][b].unwrap_or(most));
        let mut before = stress(&places, wanted);
        for _ in 0..MAX_ROUNDS {
            for i in 0..count {
                places[i] = best_place(&places, i, wanted);
            }
            let now = stress(&places, wanted);
            if before - now <= before * 1e-5 {
                break;
            }
            before = now;
        }
    }
    let mut factor = 1.0_f64;
    for a in 0..count {
        for b in 0..a {
            let far = length(minus(places[a], places[b]));
            factor = factor.max((radii[a] + radii[b] + GAP / 2.0) / far.max(1e-6));
        }
    }
    places.into_iter().map(|place| place.map(|part| part * factor)).collect()
}

/// The sum of the squares of the relative errors of all distances.
fn stress(places: &[Place], wanted: impl Fn(usize, usize) -> f64) -> f64 {
    let pairs = (0..places.len()).flat_map(|a| (0..a).map(move |b| (a, b)));
    let part = |(a, b): (usize, usize)| {
        let error = length(minus(places[a], places[b])) / wanted(a, b) - 1.0;
        error * error
    };
    pairs.map(part).sum()
}

/// The lowest point of a curve that touches the stress at the place of cloud `i`, and is nowhere below
/// it. So the stress there is not higher than before.
fn best_place(places: &[Place], i: usize, wanted: impl Fn(usize, usize) -> f64) -> Place {
    let (mut sum, mut weights) = ([0.0; 3], 0.0);
    for (j, other) in places.iter().enumerate() {
        if i == j {
            continue;
        }
        let wanted = wanted(i, j);
        let weight = 1.0 / (wanted * wanted);
        let from = minus(places[i], *other);
        let far = length(from);
        // Two clouds at one place can part in each direction.
        let from = if far > 1e-9 { from.map(|part| part / far) } else { direction(i) };
        for axis in 0..3 {
            sum[axis] += weight * (other[axis] + wanted * from[axis]);
        }
        weights += weight;
    }
    if weights > 0.0 { sum.map(|part| part / weights) } else { places[i] }
}

/// Moves and scales all places so that everything is in a ball with this radius around the origin.
pub fn fit(places: &[Place], radii: &[f64], radius: f64) -> (Vec<Vec3>, f64) {
    let bound = |side: f64| {
        [0, 1, 2].map(|axis| {
            let ends = places.iter().zip(radii).map(|(at, r)| side * at[axis] + r);
            side * ends.fold(f64::MIN, f64::max)
        })
    };
    if places.is_empty() {
        return (Vec::new(), 1.0);
    }
    let (low, high) = (bound(-1.0), bound(1.0));
    let middle = [0, 1, 2].map(|axis| (low[axis] + high[axis]) / 2.0);
    let far = places.iter().zip(radii).map(|(at, r)| length(minus(*at, middle)) + r);
    let scale = radius / far.fold(1e-9, f64::max);
    let place = |at: &Place| minus(*at, middle).map(|part| (part * scale) as f32);
    (places.iter().map(place).collect(), scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Random(u64);

    impl Random {
        fn below(&mut self, limit: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) as usize % limit
        }

        fn links(&mut self, count: usize, links: usize) -> Vec<(u32, u32)> {
            (0..links).map(|_| (self.below(count) as u32, self.below(count) as u32)).collect()
        }
    }

    /// The exact solution of `(2 I - P) x = h`, with the elimination of Gauss.
    fn exact(homes: &[Place], links: &[(u32, u32)]) -> Vec<Place> {
        let count = homes.len();
        let linked = Linked::new(count, links);
        let mut rows: Vec<Vec<f64>> = (0..count)
            .map(|i| {
                let mut row = vec![0.0; count + 3];
                let others = linked.of(i);
                row[i] = if others.is_empty() { 1.0 } else { 2.0 };
                others.iter().for_each(|o| row[*o as usize] -= 1.0 / others.len() as f64);
                row[count..].copy_from_slice(&homes[i]);
                row
            })
            .collect();
        for i in 0..count {
            // The matrix is diagonally dominant, so no exchange of rows is necessary.
            let pivot = rows[i].clone();
            for (j, row) in rows.iter_mut().enumerate().filter(|(j, _)| *j != i) {
                let part = row[i] / pivot[i];
                assert!(part.is_finite(), "row {j}");
                row.iter_mut().zip(&pivot).skip(i).for_each(|(a, b)| *a -= part * b);
            }
        }
        (0..count).map(|i| [0, 1, 2].map(|axis| rows[i][count + axis] / rows[i][i])).collect()
    }

    fn farthest(a: &[Place], b: &[Place]) -> f64 {
        a.iter().zip(b).map(|(a, b)| length(minus(*a, *b))).fold(0.0, f64::max)
    }

    #[test]
    fn the_places_are_the_exact_solution_within_the_error_that_they_name() {
        let mut random = Random(5);
        for round in 0..60 {
            let count = 1 + random.below(120);
            let links = 1 + random.below(300);
            let links = random.links(count, links);
            let homes: Vec<Place> = (0..count).map(home).collect();
            let exact = exact(&homes, &links);
            for error in [0.3, 1e-3, 1e-9] {
                let (places, limit) = settle(&homes, &links, error);
                assert!(limit <= error, "round {round}");
                let real = farthest(&places, &exact);
                assert!(real <= limit + 1e-12, "round {round}: {real} is more than {limit}");
            }
        }
    }

    #[test]
    fn a_change_moves_a_far_note_only_a_little() {
        let count = 40;
        let homes: Vec<Place> = (0..count).map(home).collect();
        let row: Vec<(u32, u32)> = (1..count as u32).map(|i| (i - 1, i)).collect();
        let (before, _) = settle(&homes, &row, 1e-12);
        let mut moved = homes.clone();
        moved[0] = [100.0, 0.0, 0.0];
        let (after, _) = settle(&moved, &row, 1e-12);
        let change = length(minus(moved[0], homes[0]));
        for (far, (a, b)) in before.iter().zip(&after).enumerate() {
            let limit = change * 0.5_f64.powi(far as i32);
            assert!(length(minus(*a, *b)) <= limit + 1e-9, "{far} links away");
        }
    }

    #[test]
    fn a_new_note_keeps_the_homes_and_each_note_has_its_room() {
        let homes: Vec<Place> = (0..3_000).map(home).collect();
        assert!(homes.iter().all(|at| length(*at) < cloud(3_000)));
        let mut nearest = f64::MAX;
        for a in 0..homes.len() {
            for b in 0..a {
                nearest = nearest.min(length(minus(homes[a], homes[b])));
            }
        }
        // Measured, and not proven.
        assert!(nearest > 0.35, "{nearest}");
    }

    #[test]
    fn the_stress_never_grows_and_no_two_clouds_overlap() {
        let mut random = Random(11);
        for round in 0..40 {
            let count = 2 + random.below(24);
            let links = random.links(count, count);
            let radii: Vec<f64> = (0..count).map(|_| cloud(random.below(900))).collect();
            let hops = hops(count, &links);
            let wanted =
                |a: usize, b: usize| radii[a] + radii[b] + GAP * f64::from(hops[a][b].unwrap_or(9));
            let mut places: Vec<Place> = (0..count).map(|i| home(i).map(|v| v * 9.0)).collect();
            let mut before = stress(&places, wanted);
            for _ in 0..30 {
                for i in 0..count {
                    places[i] = best_place(&places, i, wanted);
                    let now = stress(&places, wanted);
                    assert!(
                        now <= before * (1.0 + 1e-12) + 1e-12,
                        "round {round}: {before} to {now}"
                    );
                    before = now;
                }
            }
            let places = arrange(&radii, &links);
            for a in 0..count {
                for b in 0..a {
                    let far = length(minus(places[a], places[b]));
                    assert!(far >= radii[a] + radii[b], "round {round}: {a} and {b}");
                }
            }
        }
    }

    #[test]
    #[ignore = "it measures, and it needs --release"]
    fn measure_places() {
        for count in [1_000, 10_000, 100_000] {
            let links = Random(3).links(count, count * 3);
            let homes: Vec<Place> = (0..count).map(home).collect();
            let start = std::time::Instant::now();
            let (_, error) = settle(&homes, &links, 1e-4);
            println!(
                "{count} notes, {} links: {:?}, error {error:e}",
                links.len(),
                start.elapsed()
            );
        }
    }
}
