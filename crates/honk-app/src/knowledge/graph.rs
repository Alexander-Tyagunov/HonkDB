//! The things of the graph, their links and their dots.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use honk_core::{Catalog, Note, Type};

use super::draw::Dot;
use super::place::{self, arrange, cloud, direction, home, settle};
use crate::data::Snapshot;
use crate::notes::Spot;
use crate::scene::Vec3;

/// The graph fits into a ball with this radius.
pub const SIZE: f64 = 1.45;
/// The notes of one read.
const PAGE: usize = 1_000;
const TIMEOUT: Duration = Duration::from_secs(30);
/// About this many dots are for the notes, and also for the links.
const DOTS: usize = 150_000;
const STARS: usize = 420;
/// The most links that have a line. More lines would cover each other, and need much memory.
const LINES: usize = 250_000;
/// The largest error of a place, in the unit of the clouds, where a note has a radius of 0.2.
const ERROR: f64 = 0.001;
const NOTE: f64 = 0.20;
const PINNED: f64 = 0.27;
const RECORD: f64 = 0.13;
/// Where the light comes from.
const SUN: [f64; 3] = [-0.55, 0.62, 0.56];

/// What a sphere of dots stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The notes about one collection, or about the complete database.
    Cloud,
    Note,
    Record,
}

/// What a link says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    /// The note names the other note.
    Link,
    /// The note is about this record.
    About,
    /// The record shows why the note is true.
    Cites,
}

pub struct Node {
    pub kind: Kind,
    /// For a cloud its collection, and for a record its place in the database.
    pub collection: Option<String>,
    /// The id of the note or of the record.
    pub id: u64,
    pub at: Vec3,
    pub radius: f32,
}

#[derive(Default)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub notes: Vec<Note>,
    /// The texts of each note in small letters, for the search.
    plain: Vec<String>,
    /// The first node that is a note. The notes are in the order of `notes`.
    pub first_note: usize,
    /// From the node that names the other one. They come after the nodes in the list of the parts.
    pub links: Vec<(u32, u32)>,
    /// What each link says, in the order of `links`.
    pub kinds: Vec<By>,
    /// The links of each node by their position in `links`.
    of_node: Vec<Vec<u32>>,
    pub dots: Arc<Vec<Dot>>,
}

impl Graph {
    /// Reads all notes that the person can get.
    pub fn load(snapshot: &Snapshot) -> Result<Self, String> {
        let Some(file) = snapshot.file() else { return Ok(Self::default()) };
        let notes = read_all(file).map_err(|error| error.to_string())?;
        Ok(Self::new(notes, snapshot.catalog()))
    }

    /// Copies of the notes of a database, with the links and records of each copy among its own notes.
    #[cfg(test)]
    pub fn with_copies(snapshot: &Snapshot, count: usize) -> Self {
        let some = Self::load(snapshot).expect("the notes of the test are good").notes;
        let step = some.last().map_or(1, |note| note.id + 1);
        let copy = |n: usize| {
            let (mut note, more) = (some[n % some.len()].clone(), (n / some.len()) as u64 * step);
            note.id += more;
            note.links.iter_mut().for_each(|id| *id += more);
            note.record = note.record.map(|id| id + more);
            note
        };
        Self::new((0..count).map(copy).collect(), snapshot.catalog())
    }

    pub fn new(notes: Vec<Note>, catalog: &Catalog) -> Self {
        // The first cloud has the notes about nothing. Notes of the same collection come in the order of
        // their ids, so a new one is the last one.
        let mut clouds: Vec<(Option<String>, usize)> = vec![(None, 0)];
        let mut cloud_of: HashMap<String, usize> = HashMap::new();
        let mut records: Vec<(usize, u64)> = Vec::new();
        let mut place_of: HashMap<(usize, u64), usize> = HashMap::new();
        // The notes and their records, each with its number in each of the two lists.
        let mut named: Vec<(usize, usize, By)> = Vec::new();
        let mut homes = Vec::with_capacity(notes.len());
        let mut cloud_for = |clouds: &mut Vec<(Option<String>, usize)>, name: &str| {
            *cloud_of.entry(name.to_owned()).or_insert_with(|| {
                clouds.push((Some(name.to_owned()), 0));
                clouds.len() - 1
            })
        };
        for (n, note) in notes.iter().enumerate() {
            let c = note.about.as_deref().map_or(0, |about| cloud_for(&mut clouds, about));
            homes.push((c, clouds[c].1));
            clouds[c].1 += 1;
            let first = named.len();
            let own =
                note.about.as_ref().zip(note.record).map(|(about, id)| (about, id, By::About));
            let cited = note.cites.iter().map(|it| (&it.collection, it.id, By::Cites));
            for (collection, id, by) in own.into_iter().chain(cited) {
                let c = cloud_for(&mut clouds, collection);
                let r = *place_of.entry((c, id)).or_insert_with(|| {
                    records.push((c, id));
                    records.len() - 1
                });
                // A note can cite the record that it is about. One line is enough.
                if named[first..].iter().all(|(_, named, _)| *named != r) {
                    named.push((n, r, by));
                }
            }
        }
        // The records are around the notes of their collection.
        let mut filled: Vec<usize> = clouds.iter().map(|(_, count)| *count).collect();
        let record_homes: Vec<(usize, usize)> = records
            .iter()
            .map(|(c, _)| {
                filled[*c] += 1;
                (*c, filled[*c] - 1)
            })
            .collect();
        let radii: Vec<f64> = filled.iter().map(|count| cloud(*count)).collect();
        let centers = arrange(&radii, &related(&clouds, catalog));
        let homes: Vec<_> = homes
            .iter()
            .chain(&record_homes)
            .map(|(c, k)| {
                let (center, at) = (centers[*c], home(*k));
                [0, 1, 2].map(|axis| center[axis] + at[axis])
            })
            .collect();

        let number_of: HashMap<u64, u32> =
            notes.iter().enumerate().map(|(n, note)| (note.id, n as u32)).collect();
        let to_notes = notes.iter().enumerate().flat_map(|(n, note)| {
            let others = note.links.iter().filter_map(|id| number_of.get(id));
            others.filter(move |other| **other != n as u32).map(move |other| (n as u32, *other))
        });
        let to_records = named.iter().map(|(n, r, _)| (*n as u32, (notes.len() + r) as u32));
        let mut links: Vec<(u32, u32)> = to_notes.collect();
        let mut kinds = vec![By::Link; links.len()];
        links.extend(to_records);
        kinds.extend(named.iter().map(|(_, _, by)| *by));
        let (places, _) = settle(&homes, &links, ERROR);

        let first_note = clouds.len();
        let sizes = notes.iter().map(|note| if note.pinned { PINNED } else { NOTE });
        let sizes: Vec<f64> =
            radii.iter().copied().chain(sizes).chain(records.iter().map(|_| RECORD)).collect();
        let all: Vec<_> = centers.into_iter().chain(places).collect();
        let (places, scale) = place::fit(&all, &sizes, SIZE);
        let clouds = clouds.iter().map(|(name, _)| (Kind::Cloud, name.clone(), 0));
        let own = notes.iter().map(|note| (Kind::Note, None, note.id));
        let names: Vec<Option<String>> = clouds.clone().map(|(_, name, _)| name).collect();
        let others = records.iter().map(|(c, id)| (Kind::Record, names[*c].clone(), *id));
        let nodes = clouds.chain(own).chain(others).zip(places).zip(&sizes);
        let nodes: Vec<Node> = nodes
            .map(|(((kind, collection, id), at), size)| {
                let radius = (size * scale) as f32;
                Node { kind, collection, id, at, radius }
            })
            .collect();
        let first = first_note as u32;
        let links: Vec<(u32, u32)> = links.iter().map(|(a, b)| (a + first, b + first)).collect();
        let mut of_node = vec![Vec::new(); nodes.len()];
        for (l, (a, b)) in links.iter().enumerate() {
            of_node[*a as usize].push(l as u32);
            of_node[*b as usize].push(l as u32);
        }
        let plain = notes.iter().map(plain).collect();
        let mut graph =
            Self { nodes, notes, plain, first_note, links, kinds, of_node, dots: Arc::default() };
        graph.dots = Arc::new(graph.make_dots(scale));
        graph
    }

    /// The note of a node.
    pub fn note(&self, node: usize) -> Option<&Note> {
        self.notes.get(node.checked_sub(self.first_note)?)
    }

    pub fn node_of_note(&self, id: u64) -> Option<usize> {
        let at = self.notes.binary_search_by_key(&id, |note| note.id).ok()?;
        Some(self.first_note + at)
    }

    /// The node here that stands for the same thing as a node of another graph.
    pub fn find(&self, other: &Node) -> Option<usize> {
        if other.kind == Kind::Note {
            return self.node_of_note(other.id);
        }
        let is_same = |node: &Node| {
            (node.kind, node.id, &node.collection) == (other.kind, other.id, &other.collection)
        };
        self.nodes.iter().position(is_same)
    }

    pub fn node_of_record(&self, collection: &str, id: u64) -> Option<usize> {
        let first = self.first_note + self.notes.len();
        let is_it = |node: &Node| node.id == id && node.collection.as_deref() == Some(collection);
        self.nodes.get(first..)?.iter().position(is_it).map(|at| first + at)
    }

    /// The node of a place that another view asks for.
    pub fn at_spot(&self, spot: &Spot) -> Option<usize> {
        let (kind, name, id) = match spot {
            Spot::Collection(name) => (Kind::Cloud, name, 0),
            Spot::Record(name, id) => return self.node_of_record(name, *id),
        };
        let is_it =
            |node: &Node| (node.kind, node.collection.as_ref(), node.id) == (kind, Some(name), id);
        self.nodes.iter().position(is_it)
    }

    /// The notes about the collection of a cloud, or about the whole database, as nodes.
    pub fn notes_of(&self, cloud: usize) -> impl Iterator<Item = usize> + '_ {
        let about = self.nodes.get(cloud).and_then(|node| node.collection.as_ref());
        let notes = self.notes.iter().enumerate();
        let notes = notes.filter(move |(_, note)| note.about.as_ref() == about);
        notes.map(|(at, _)| self.first_note + at)
    }

    /// Which notes have all the words, or `None` without a word.
    pub fn with_words(&self, text: &str) -> Option<Vec<bool>> {
        let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
        let has_all = |plain: &String| words.iter().all(|word| plain.contains(word.as_str()));
        (!words.is_empty()).then(|| self.plain.iter().map(has_all).collect())
    }

    /// The links of a node: the number of the link, and the node at its other end.
    pub fn around(&self, node: usize) -> impl Iterator<Item = (usize, usize)> + '_ {
        let links = self.of_node.get(node).into_iter().flatten();
        links.map(move |l| {
            let (a, b) = self.links[*l as usize];
            (*l as usize, if a as usize == node { b as usize } else { a as usize })
        })
    }

    /// The number of nodes and links. The first part with stars is the next one.
    pub fn parts(&self) -> usize {
        self.nodes.len() + self.links.len()
    }

    /// Each link with a position that this number divides has a line. It is 1 up to [`LINES`] links.
    pub fn line_step(&self) -> usize {
        self.links.len().div_ceil(LINES).max(1)
    }

    fn make_dots(&self, scale: f64) -> Vec<Dot> {
        let small = self.nodes.len() - self.first_note;
        let Share { for_cloud, for_note, for_record, for_link } =
            Share::new(self.first_note, small, self.links.len());
        // With few notes, the dots are finer.
        let unit = (0.0105 * (scale / 0.2).powf(0.35)).clamp(0.0016, 0.0105) as f32;
        let mut dots = Vec::new();
        let mut random = Random(0x9E37_79B9_7F4A_7C15);
        for (n, node) in self.nodes.iter().enumerate() {
            let (count, size) = match node.kind {
                Kind::Cloud => (
                    ((node.radius * 4_600.0) as usize).clamp(500, 7_000).min(for_cloud),
                    unit * 0.42,
                ),
                Kind::Note => (for_note, unit * 0.36),
                Kind::Record => (for_record, unit * 0.36),
            };
            // Few dots need more size for the same light.
            let size = size.max(node.radius * 0.42 / (count as f32).sqrt());
            for k in 0..count {
                let out = direction(k + n * 7);
                let far = if node.kind == Kind::Cloud { 1.0 } else { 0.72 + 0.28 * random.part() };
                let at =
                    [0, 1, 2].map(|axis| node.at[axis] + node.radius * (out[axis] * far) as f32);
                let sun: f64 = (0..3).map(|axis| out[axis] * SUN[axis]).sum();
                let light = match node.kind {
                    Kind::Cloud => 0.16 + 0.84 * sun.max(0.0).powf(1.4),
                    _ => 0.38 + 0.62 * sun.max(0.0),
                };
                // The bright color comes to a sphere at once.
                let size = size * (0.75 + 0.5 * random.part()) as f32;
                let part = random.part() as f32;
                dots.push([at[0], at[1], at[2], size, n as f32, light as f32, 0.0, part]);
            }
        }
        for (l, (a, b)) in self.links.iter().enumerate().step_by(self.line_step()) {
            let (a, b) = (&self.nodes[*a as usize], &self.nodes[*b as usize]);
            let curve = Curve::between(a, b);
            let count = ((curve.length / (unit * 1.5)) as usize).clamp(2, for_link);
            for k in 0..count {
                let t = (k as f32 + 0.5) / count as f32;
                let at = curve.at(t);
                let part = (self.nodes.len() + l) as f32;
                let light = 0.75 + 0.25 * random.part() as f32;
                let size = unit * 0.40;
                dots.push([at[0], at[1], at[2], size, part, light, t, random.part() as f32]);
            }
        }
        // Far away and without a meaning, so that the eye sees the turn of an empty space.
        for k in 0..STARS {
            let far = 4.5 + 3.0 * random.part();
            let at = direction(k).map(|part| (part * far) as f32);
            let light = (0.25 + 0.75 * random.part()) as f32;
            let star = [at[0], at[1], at[2], 0.0075, self.parts() as f32, light, 0.0, 0.0];
            dots.push(star);
        }
        dots
    }
}

/// The most dots of each thing. With `n` things, `n * max(DOTS / n, k) <= max(DOTS, n * k)`. A memory has at
/// most 100,000 notes with 8 links and 8 cited records, so all dots together are at most 2.5 million, with
/// 32 bytes each, and the stars.
struct Share {
    for_cloud: usize,
    for_note: usize,
    for_record: usize,
    for_link: usize,
}

impl Share {
    fn new(clouds: usize, small: usize, links: usize) -> Self {
        let for_note = (DOTS / small.max(1)).clamp(5, 220);
        // A memory has at most 100,000 notes, and all others are records.
        let for_record = if small > 2 * DOTS { 1 } else { (for_note / 2).max(4) };
        let for_link = (DOTS / links.clamp(1, LINES)).clamp(2, 260);
        Self { for_cloud: (3 * DOTS / clouds.max(1)).max(5), for_note, for_record, for_link }
    }
}

/// All notes that the person can get, in the order of their ids.
pub fn read_all(file: &honk_core::Snapshot) -> honk_core::Result<Vec<Note>> {
    let mut notes: Vec<Note> = Vec::new();
    loop {
        let after = notes.last().map(|note| note.id);
        let page = file.notes(after, PAGE, true, Some(TIMEOUT))?;
        if page.is_empty() {
            return Ok(notes);
        }
        notes.extend(page);
    }
}

fn plain(note: &Note) -> String {
    let also = note.also.as_deref().unwrap_or_default();
    let about = note.about.as_deref().unwrap_or_default();
    format!("{} {} {also} {about}", note.topic, note.text).to_lowercase()
}

/// The clouds of collections with a link field between them. The first cloud is related to all.
fn related(clouds: &[(Option<String>, usize)], catalog: &Catalog) -> Vec<(u32, u32)> {
    let position: HashMap<&str, u32> = clouds
        .iter()
        .enumerate()
        .filter_map(|(i, (name, _))| Some((name.as_deref()?, i as u32)))
        .collect();
    let mut links: Vec<(u32, u32)> = (1..clouds.len() as u32).map(|i| (0, i)).collect();
    for collection in &catalog.collections {
        let Some(from) = position.get(collection.name.as_str()) else { continue };
        for field in &collection.fields {
            if let Type::Link(target) = &field.ty
                && let Some(to) = position.get(target.as_str())
            {
                links.push((*from, *to));
            }
        }
    }
    links
}

/// The way of a link from the edge of one sphere to the other. It bends away from the middle of the
/// graph, so that links do not lie on each other.
pub struct Curve {
    ends: [Vec3; 3],
    pub length: f32,
}

impl Curve {
    pub fn between(a: &Node, b: &Node) -> Self {
        let to = |k: usize| b.at[k] - a.at[k];
        let length = (0..3).map(|k| to(k) * to(k)).sum::<f32>().sqrt().max(1e-6);
        let middle = [0, 1, 2].map(|k| (a.at[k] + b.at[k]) / 2.0);
        let far = middle.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-6);
        let bent = [0, 1, 2].map(|k| middle[k] + middle[k] / far * length * 0.22);
        let edge = |from: Vec3, radius: f32| {
            let way = [0, 1, 2].map(|k| bent[k] - from[k]);
            let far = way.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-6);
            [0, 1, 2].map(|k| from[k] + way[k] / far * radius.min(far))
        };
        Self { ends: [edge(a.at, a.radius), bent, edge(b.at, b.radius)], length }
    }

    pub fn at(&self, t: f32) -> Vec3 {
        let [a, b, c] = self.ends;
        let u = 1.0 - t;
        [0, 1, 2].map(|k| u * u * a[k] + 2.0 * u * t * b[k] + t * t * c[k])
    }
}

/// xorshift64*. The same graph has the same dots each time.
struct Random(u64);

impl Random {
    /// From 0 to 1.
    fn part(&mut self) -> f64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1_u64 << 53) as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dots_have_a_limit_for_each_memory() {
        let mut most = 0;
        for notes in [0, 1, 99, 3_000, 29_999, 30_001, 99_999, 100_000] {
            for records in [0, 1, notes, 2 * notes, 5 * notes, 9 * notes] {
                for links in [0, 1, notes, 249_999, 250_000, 250_001, 500_001, 17 * notes] {
                    for clouds in [1, 10, 1_000, notes.max(1)] {
                        let links = links.min(17 * notes);
                        let share = Share::new(clouds, notes + records, links);
                        let lines = links.div_ceil(links.div_ceil(LINES).max(1));
                        assert!(lines <= LINES);
                        let dots = clouds * share.for_cloud.min(7_000)
                            + notes * share.for_note
                            + records * share.for_record
                            + lines * share.for_link;
                        most = most.max(dots);
                    }
                }
            }
        }
        assert!(most <= 2_500_000, "{most}");
    }
}
