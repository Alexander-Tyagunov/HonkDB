//! All notes in memory, in the form that a recall needs.
//!
//! The small parts of the notes are beside each other, so a look at all of them is fast. Each word has a
//! list of the notes that have it, and each note a list of the ones with a link to it. So a recall reads
//! the words and the links only of the notes that fit.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Bound;
use std::sync::{Arc, Mutex, PoisonError};

use lobster_store::{Direction, Tree};

use super::about::Kept;
use super::head::{Content, Head};
use super::rank::{MIN_START, Question, fit, words};
use super::vector::Numbers;
use crate::database::damaged_schema;
use crate::{Collection, Result, Snapshot, Timestamp, keys};

/// The bytes that a small part needs beside its content.
const PLACE: usize = 64;
/// The bytes that a word needs beside its letters: in the tree of the words, and for its list.
const WORD: usize = 180;

/// All notes, in the order of their ids. A clone shares the large parts.
#[derive(Clone, Default)]
pub(super) struct Copy {
    /// A note that went away keeps its place, so that the numbers of the others stay.
    slots: Vec<(u64, Option<Row>)>,
    /// The number of each word. A word stays here when its last note goes away.
    words: Names,
    /// For each word: the slots of its notes in their order, and its weight in each of them.
    lists: Vec<Arc<Vec<(u32, u32)>>>,
    models: Names,
    /// The few different roles.
    roles: Vec<Arc<str>>,
    /// For each note: the ones that have a link to it.
    linked: HashMap<u64, Arc<Vec<u64>>>,
    /// The records that notes are about, also of the notes that went away.
    records: Vec<Kept>,
    known: HashSet<Kept>,
    /// The collections of these records.
    collections: BTreeSet<u32>,
    gone: Arc<Mutex<BTreeMap<u32, Gone>>>,
    /// The bytes of the rows.
    size: usize,
    /// The words in the notes, and in the ones that went away.
    used: usize,
    old: usize,
}

/// The records of a collection that notes are about and that do not exist.
struct Gone {
    /// It is the same as long as the collection is the same.
    version: u64,
    /// How many of [`Copy::records`] it looked at.
    count: usize,
    ids: Arc<HashSet<u64>>,
}

/// One note. The parts that nearly each recall reads are here, and the others behind `rest`.
#[derive(Clone)]
pub(super) struct Row {
    topic: Arc<str>,
    about: Option<u32>,
    record: Option<u64>,
    space: Option<Arc<str>>,
    pinned: bool,
    until: Option<Timestamp>,
    role: Arc<str>,
    updated: Timestamp,
    length: u32,
    rest: Arc<Rest>,
}

struct Rest {
    links: Box<[u64]>,
    cites: Box<[Kept]>,
    /// The number of each different word.
    words: Box<[u32]>,
    /// The number of the model, and the numbers of the vector.
    vector: Option<(u32, Numbers)>,
}

/// How often the notes have the words of a question.
pub(super) struct Fits {
    /// For each slot: 0, or one more than its position in `counts`.
    places: Vec<u32>,
    /// The counts for all words of the question, one note after the other.
    counts: Vec<u32>,
    words: usize,
    model: Option<u32>,
}

/// Gives a number to each word, from 0.
#[derive(Clone, Default)]
struct Names {
    numbers: Arc<BTreeMap<Box<[u8]>, u32>>,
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
        Arc::make_mut(&mut self.numbers).insert(name.as_bytes().into(), number);
        self.size += name.len() + WORD;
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
    pub(super) fn read(records: &Tree<'_>, most: usize) -> Result<Self> {
        let mut copy = Self::default();
        let mut range = records.range(&[], None, Direction::Forward)?;
        while copy.size() <= most
            && let Some(entry) = range.next_entry()?
        {
            let id = keys::id_of(entry.key()).ok_or_else(damaged_schema)?;
            copy.slots.push((id, None));
            copy.add(copy.slots.len() - 1, &entry.value()?)?;
        }
        Ok(copy)
    }

    /// Reads some notes again. The result is `false` when a note has no place in the order, so that
    /// all notes must be read again.
    pub(super) fn read_again(&mut self, ids: &BTreeSet<u64>, records: &Tree<'_>) -> Result<bool> {
        for id in ids {
            let bytes = records.get(&keys::record(*id))?;
            let slot = match self.slot(*id) {
                Ok(slot) => {
                    self.remove(slot);
                    slot
                }
                Err(_) if bytes.is_none() => continue,
                Err(slot) if slot == self.slots.len() => {
                    self.slots.push((*id, None));
                    slot
                }
                Err(_) => return Ok(false),
            };
            if let Some(bytes) = bytes {
                self.add(slot, &bytes)?;
            }
        }
        Ok(true)
    }

    fn slot(&self, id: u64) -> std::result::Result<usize, usize> {
        self.slots.binary_search_by_key(&id, |(id, _)| *id)
    }

    /// The bytes in memory, nearly.
    pub(super) fn size(&self) -> usize {
        let records = self.records.len() * PLACE;
        self.size
            + self.slots.len() * size_of::<(u64, Option<Row>)>()
            + self.words.size
            + self.models.size
            + records
    }

    pub(super) fn has_many_old_words(&self, most: usize) -> bool {
        self.old > self.used + most
    }

    fn add(&mut self, slot: usize, bytes: &[u8]) -> Result<()> {
        let head = Head::read(bytes)?;
        let Content::Record(texts) = &head.content else { return Err(damaged_schema()) };
        let mut length = 0;
        let mut found: BTreeMap<u32, u32> = BTreeMap::new();
        for (text, weight) in texts.parts() {
            words(text, |word| {
                *found.entry(self.words.add(word)).or_default() += weight;
                length += weight;
            });
        }
        self.lists.resize_with(self.words.numbers.len(), Arc::default);
        // The memory has no place for so many notes.
        let number = u32::try_from(slot).unwrap_or(u32::MAX);
        for (word, weight) in &found {
            let list = Arc::make_mut(&mut self.lists[*word as usize]);
            let at = list.partition_point(|(other, _)| *other < number);
            list.insert(at, (number, *weight));
        }
        let vector = texts.vector()?.map(|(model, numbers)| (self.models.add(model), numbers));
        let rest = Rest {
            links: head.links().into(),
            cites: head.cites().into(),
            words: found.keys().copied().collect(),
            vector,
        };
        let id = self.slots[slot].0;
        for to in &rest.links {
            Arc::make_mut(self.linked.entry(*to).or_default()).push(id);
        }
        if let Some(record) = head.about.zip(head.record)
            && self.known.insert(record)
        {
            self.records.push(record);
            self.collections.insert(record.0);
        }
        let role = self.roles.iter().find(|role| ***role == *head.role).cloned();
        let role = role.unwrap_or_else(|| {
            self.roles.push(head.role.into());
            head.role.into()
        });
        self.size += rest.size();
        self.used += rest.words.len();
        self.slots[slot].1 = Some(Row {
            topic: head.topic.into(),
            about: head.about,
            record: head.record,
            space: head.space.map(Arc::from),
            pinned: head.pinned,
            until: head.until,
            role,
            updated: head.updated,
            length,
            rest: Arc::new(rest),
        });
        Ok(())
    }

    fn remove(&mut self, slot: usize) {
        let id = self.slots[slot].0;
        let Some(Row { rest, .. }) = self.slots[slot].1.take() else { return };
        for word in &rest.words {
            let list = Arc::make_mut(&mut self.lists[*word as usize]);
            if let Ok(at) = list.binary_search_by_key(&slot, |(slot, _)| *slot as usize) {
                list.remove(at);
            }
        }
        for to in &rest.links {
            if let Some(from) = self.linked.get_mut(to) {
                Arc::make_mut(from).retain(|other| *other != id);
            }
        }
        self.size -= rest.size();
        self.used -= rest.words.len();
        self.old += rest.words.len();
    }

    /// The notes in the order of their ids.
    pub(super) fn rows(&self) -> impl Iterator<Item = (u64, Head<'_>)> {
        let rows = self.slots.iter().enumerate();
        rows.filter_map(|(slot, (id, row))| Some((*id, row.as_ref()?.head(slot))))
    }

    pub(super) fn row(&self, id: u64) -> Option<Head<'_>> {
        let slot = self.slot(id).ok()?;
        self.slots[slot].1.as_ref().map(|row| row.head(slot))
    }

    /// The collections of the records that notes are about.
    pub(super) fn collections(&self) -> impl Iterator<Item = u32> {
        self.collections.iter().copied()
    }

    /// The notes with a link to this one.
    pub(super) fn linked_to(&self, id: u64) -> &[u64] {
        self.linked.get(&id).map_or(&[], |from| from)
    }

    /// Counts the words of a question in all notes, with the same result as [`Question::count`].
    pub(super) fn fits(&self, question: &Question, model: Option<&str>) -> Fits {
        let words = question.words().len();
        let mut fits = Fits {
            places: vec![0; self.slots.len()],
            counts: Vec::new(),
            words,
            model: model.and_then(|model| self.models.get(model)),
        };
        for (i, asked) in question.words().iter().enumerate() {
            let asked = asked.as_bytes();
            // Nothing else fits a short word.
            let is_short = asked.len() < MIN_START;
            for (word, number) in self.words.with_start_of(asked) {
                let how = fit(asked, word);
                let list = &self.lists[number as usize][..];
                for (slot, weight) in if how > 0 { list } else { &[] } {
                    let place = &mut fits.places[*slot as usize];
                    if *place == 0 {
                        fits.counts.resize(fits.counts.len() + words, 0);
                        *place = (fits.counts.len() / words) as u32;
                    }
                    fits.counts[(*place as usize - 1) * words + i] += weight * how;
                }
                if is_short {
                    break;
                }
            }
        }
        fits
    }

    /// The records of a collection that notes are about and that do not exist. It looks at the records
    /// again only after a change of the collection.
    pub(super) fn gone(&self, view: &Snapshot, of: &Collection) -> Result<Arc<HashSet<u64>>> {
        let version = view.last_change_of(of.number);
        let mut all = self.gone.lock().unwrap_or_else(PoisonError::into_inner);
        let known = all.get(&of.number).filter(|gone| gone.version == version);
        let (from, mut ids) =
            known.map_or_else(Default::default, |gone| (gone.count, Arc::clone(&gone.ids)));
        let tree = view.records(of)?;
        for (number, id) in self.records.get(from..).unwrap_or_default() {
            if *number == of.number && tree.value_len(&keys::record(*id))?.is_none() {
                Arc::make_mut(&mut ids).insert(*id);
            }
        }
        let count = from.max(self.records.len());
        all.insert(of.number, Gone { version, count, ids: Arc::clone(&ids) });
        Ok(ids)
    }

    #[cfg(test)]
    pub(super) fn has_word(&self, word: &str) -> bool {
        self.words.get(word).is_some()
    }
}

impl Fits {
    /// How often a note has each word of the question, in tenths.
    fn counts(&self, slot: usize) -> &[u32] {
        let place = self.places[slot] as usize;
        if place == 0 { &[] } else { &self.counts[(place - 1) * self.words..][..self.words] }
    }
}

impl Row {
    fn head(&self, slot: usize) -> Head<'_> {
        Head {
            topic: &self.topic,
            about: self.about,
            record: self.record,
            space: self.space.as_deref(),
            pinned: self.pinned,
            until: self.until,
            role: &self.role,
            updated: self.updated,
            content: Content::Kept(self, slot),
        }
    }

    pub(super) fn links(&self) -> &[u64] {
        &self.rest.links
    }

    pub(super) fn cites(&self) -> &[Kept] {
        &self.rest.cites
    }

    /// How often the note has each word of the question, and the number of its words.
    pub(super) fn count<'a>(&self, slot: usize, fits: &'a Fits) -> (&'a [u32], u32) {
        (fits.counts(slot), self.length)
    }

    /// How near the vector is to the one of the question, when both are of the same model.
    pub(super) fn near(&self, fits: &Fits, asked: Option<&(String, Numbers)>) -> Option<f32> {
        let (_, asked) = asked.filter(|_| fits.model.is_some())?;
        let (model, numbers) = self.rest.vector.as_ref()?;
        if fits.model == Some(*model) { asked.cosine(numbers) } else { None }
    }
}

impl Rest {
    /// The bytes in memory, nearly.
    fn size(&self) -> usize {
        let vector = self.vector.as_ref().map_or(0, |(_, numbers)| numbers.size());
        // Each word and each link is in two lists, and a list can have twice the place that it needs.
        let lists =
            self.words.len() * 20 + self.links.len() * (16 + PLACE) + size_of_val(&*self.cites);
        // The topic and the space are short.
        size_of::<Self>() + 3 * PLACE + lists + vector
    }
}
