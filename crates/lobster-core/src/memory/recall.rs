//! Reads notes: the ones that fit a question, or the newest ones.

use std::cmp::{Ordering, Reverse};
use std::sync::Arc;
use std::time::Duration;

use lobster_store::Direction;

use super::about::Reading;
use super::check::{MAX_SPACE, check_text, topic_of};
use super::head::{Content, Head};
use super::kept::Copy;
use super::links::{Fitting, Newest, follow};
use super::rank::{Question, Rank};
use super::vector::{Numbers, Vector};
use super::{Note, OWNER, compare};
use crate::database::damaged_schema;
use crate::error::{ErrorCode, InputError};
use crate::query::Deadline;
use crate::writer::no_record;
use crate::{Collection, Result, Snapshot, keys};

/// How many notes a client gets when it gives no number. Studies of agents found that more texts
/// make an answer worse, and that they give an attacker more places.
const DEFAULT_NOTES: usize = 5;
const MAX_NOTES: usize = 50;
/// The bytes of all notes of an answer, which are about 2,000 tokens.
const DEFAULT_BYTES: usize = 8_000;
const MAX_BYTES: usize = 32_000;
/// The most bytes of a question.
const MAX_QUESTION: usize = 4_000;

/// Which notes a client wants.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Recall {
    /// The words to look for. Without them, the pinned notes come first, and then the newest ones.
    pub text: Option<String>,
    /// The meaning of the question. It is compared with the notes that have a vector of the same model,
    /// and each of them fits.
    pub vector: Option<Vector>,
    /// Only the note with this topic.
    pub topic: Option<String>,
    /// Only notes about this collection.
    pub about: Option<String>,
    /// Only notes about this record of the collection in `about`.
    pub record: Option<u64>,
    /// Also the notes of this space. Without it, only notes without a space.
    pub space: Option<String>,
    /// Only pinned notes.
    pub pinned: bool,
    /// Also notes of clients with a role of the database. A client with such a role never gets the
    /// notes of another one, and not their number.
    pub from_others: bool,
    /// Only what the description of a schema shows: the notes of the owner that are not about one record.
    /// [`Recalled::more`] also counts the other ones.
    pub for_schema: bool,
    /// The most notes, 5 without a number and at most 50.
    pub limit: Option<usize>,
    /// The most bytes of all notes together, 8,000 without a number and at most 32,000.
    pub max_bytes: Option<usize>,
    /// The most time. A role can have a pattern for the notes, and a long text can need much time for
    /// it. Without a value, there is no limit.
    pub timeout: Option<Duration>,
}

/// The result of [`Snapshot::recall`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Recalled {
    /// The best one first.
    pub notes: Vec<Note>,
    /// How many more notes fit, but have no place in the answer.
    pub more: usize,
    /// How many notes of clients with a role of the database fit. [`Recall::from_others`] shows them.
    pub from_others: usize,
}

impl Snapshot {
    /// The memory, when the client can read it.
    pub fn memory(&self) -> Option<&Collection> {
        match &self.limits {
            Some(limits) => limits.memory.as_ref(),
            None => self.catalog().memory(),
        }
    }

    /// Returns `true` when the client can save notes.
    pub fn can_remember(&self) -> bool {
        match &self.limits {
            Some(limits) => limits.can_write_notes().is_ok(),
            None => self.catalog().memory().is_some(),
        }
    }

    /// Finds notes. A client with a role of the database gets only what the role shows, and no note
    /// about a collection that the role hides.
    ///
    /// For a client without a role of the database, the notes of clients with one are not in the result,
    /// only their number: an agent with many rights must not follow a text that anybody could write.
    /// The owner gets the notes of the clients that can write all data.
    pub fn recall(&self, wanted: &Recall) -> Result<Recalled> {
        let Some(memory) = self.memory() else { return Ok(Recalled::default()) };
        if wanted.text.as_ref().is_some_and(|text| text.len() > MAX_QUESTION) {
            let error = format!("the text to look for has at most {MAX_QUESTION} bytes");
            return Err(InputError::new(error).code(ErrorCode::InvalidValue).into());
        }
        let about =
            wanted.about.as_ref().map(|name| self.catalog().collection(name)).transpose()?;
        let question = Question::new(wanted.text.as_deref().unwrap_or_default());
        let asked = wanted.vector.as_ref().map(|asked| {
            Ok::<_, crate::Error>((asked.model.clone(), Numbers::read(&asked.to_text()?)?))
        });
        let asked = asked.transpose()?;
        let has_question =
            asked.is_some() || wanted.text.as_ref().is_some_and(|text| !text.trim().is_empty());
        let topic = wanted.topic.as_deref().map(topic_of);
        // A note has its space without the blanks around it.
        let space = wanted.space.as_deref().map(str::trim);
        let end = Deadline::within(wanted.timeout);
        space.map(|space| check_text("space", space, MAX_SPACE)).transpose()?;
        let reading = Reading::new(self, memory, end);
        let ids = match (wanted.record, about) {
            (None, _) => None,
            (Some(_), None) => {
                let error = InputError::new("a record needs its collection in about");
                return Err(error.code(ErrorCode::InvalidValue).into());
            }
            (Some(id), Some(about)) => {
                if self.stored_until(about, id, end)?.is_none() {
                    return Err(no_record(&about.name, id).into());
                }
                Some(reading.ids_about((about.number, id))?)
            }
        };
        // The notes of one record come from the index.
        let copy = if ids.is_none() { self.copy_of_notes(memory)? } else { None };
        let model = asked.as_ref().map(|(model, _)| model.as_str());
        let fits = copy.as_ref().map(|copy| copy.fits(&question, model));
        let mut graph = Graph::default();
        let (mut own, mut others) = (Rank::new(&question), Rank::new(&question));
        let (mut listed, mut listed_others, mut not_shown) = (Vec::new(), 0, 0);
        self.each_note(memory, end, ids.as_deref(), copy.as_deref(), |id, head| {
            let is_wanted = topic.as_ref().is_none_or(|topic| *topic == head.topic)
                && about.is_none_or(|about| Some(about.number) == head.about)
                && (head.pinned || !wanted.pinned)
                && (head.space.is_none() || head.space == space);
            if !is_wanted || !reading.is_open(&head)? {
                return Ok(());
            }
            let is_trusted = wanted.from_others || reading.is_trusted(&head);
            let is_in_schema = head.role == OWNER && head.record.is_none();
            if wanted.for_schema && is_trusted && !is_in_schema {
                not_shown += 1;
                return Ok(());
            }
            let place = (head.pinned, head.updated, Reverse(id));
            if has_question {
                let (counted, near) = match (&head.content, &fits) {
                    (Content::Kept(row), Some(fits)) => {
                        (row.count(fits), row.near(fits, asked.as_ref()))
                    }
                    (Content::Record(texts), _) => {
                        (question.count(&texts.parts()), texts.near(asked.as_ref())?)
                    }
                    (Content::Kept(_), None) => return Err(damaged_schema()),
                };
                if is_trusted {
                    graph.add(place, &head);
                }
                let to = if is_trusted { &mut own } else { &mut others };
                to.add(&counted, near, place);
            } else if is_trusted {
                listed.push((place, id));
            } else {
                listed_others += 1;
            }
            Ok(())
        })?;
        let (found, fitting, from_others) = if has_question {
            let fitting: Vec<_> =
                own.scores().into_iter().map(|(score, place)| Fitting { score, place }).collect();
            let found = follow(&best(&fitting), |id| graph.pulled_by(id, &fitting), MAX_NOTES);
            // The notes that only a link found.
            let more = found.iter().filter(|id| of_id(&fitting, **id).is_none()).count();
            (found, fitting.len() + more, others.len())
        } else {
            listed.sort_unstable_by(|a, b| b.cmp(a));
            let ids: Vec<u64> = listed.iter().take(MAX_NOTES).map(|(_, id)| *id).collect();
            (ids, listed.len(), listed_others)
        };
        let most = wanted.limit.unwrap_or(DEFAULT_NOTES).clamp(1, MAX_NOTES);
        let mut free = wanted.max_bytes.unwrap_or(DEFAULT_BYTES).clamp(1, MAX_BYTES);
        let mut notes = Vec::new();
        for id in &found {
            if notes.len() == most {
                break;
            }
            let bytes =
                self.records(memory)?.get(&keys::record(*id))?.ok_or_else(damaged_schema)?;
            let mut note = Note::read(*id, &bytes)?;
            let about = note.number.and_then(|number| self.catalog().numbered(number));
            note.about = about.map(|collection| collection.name.clone());
            note.links = links_to_show(&reading, &note, wanted.from_others)?;
            note.cites = reading.names_of(&note.cited)?;
            let more = [&note.also, &note.about, &note.space, &note.source];
            let more: usize = more.into_iter().flatten().map(String::len).sum();
            let cites: usize = note.cites.iter().map(|record| record.collection.len() + 8).sum();
            let size = note.topic.len() + note.text.len() + more + cites;
            // The best note always has a place, because an empty answer would be wrong.
            if size > free && !notes.is_empty() {
                continue;
            }
            free = free.saturating_sub(size);
            notes.push(note);
        }
        Ok(Recalled { more: fitting - notes.len() + not_shown, notes, from_others })
    }

    /// The copy of the notes in memory, when it can answer for this client. A rule that selects notes
    /// needs the complete record.
    fn copy_of_notes(&self, memory: &Collection) -> Result<Option<Arc<Copy>>> {
        if self.limits.as_ref().is_some_and(|limits| !limits.shows_all(memory)) {
            return Ok(None);
        }
        self.kept.at(memory.number, self.commit(), &self.records(memory)?)
    }

    /// Reads each note that the role of the client shows, in the order of the ids: all notes, or the
    /// ones with these ids.
    fn each_note(
        &self,
        memory: &Collection,
        end: Deadline,
        ids: Option<&[u64]>,
        copy: Option<&Copy>,
        mut read: impl FnMut(u64, Head<'_>) -> Result<()>,
    ) -> Result<()> {
        end.look()?;
        if let Some(ids) = ids {
            for id in ids {
                end.look()?;
                if let Some(bytes) = self.stored_until(memory, *id, end)? {
                    read(*id, Head::read(&bytes)?)?;
                }
            }
            return Ok(());
        }
        if let Some(copy) = copy {
            return copy.rows().try_for_each(|(id, head)| read(id, head));
        }
        let tree = self.records(memory)?;
        let mut range = tree.range(&[], None, Direction::Forward)?;
        for i in 0_u64.. {
            let Some(entry) = range.next_entry()? else { break };
            if i.is_multiple_of(64) {
                end.look()?;
            }
            let id = keys::id_of(entry.key()).ok_or_else(damaged_schema)?;
            let long;
            let bytes = match entry.short_value() {
                Some(bytes) => bytes,
                None => {
                    long = entry.value()?;
                    &long
                }
            };
            if let Some(limits) = &self.limits
                && !limits.shows(memory, id, bytes, end)?
            {
                continue;
            }
            read(id, Head::read(bytes)?)?;
        }
        Ok(())
    }
}

/// The links of a note to the notes that the client can get.
fn links_to_show(reading: &Reading<'_>, note: &Note, from_others: bool) -> Result<Vec<u64>> {
    let mut links = Vec::new();
    for id in &note.links {
        if let Some(bytes) = reading.note(*id)?
            && (from_others || reading.is_trusted(&Head::read(&bytes)?))
        {
            links.push(*id);
        }
    }
    Ok(links)
}

/// The best notes in order, as many as an answer can have.
fn best(fitting: &[Fitting]) -> Vec<Fitting> {
    let mut best = fitting.to_vec();
    if best.len() > MAX_NOTES {
        best.select_nth_unstable_by(MAX_NOTES, |a, b| b.cmp(a));
        best.truncate(MAX_NOTES);
    }
    best.sort_unstable_by(|a, b| b.cmp(a));
    best
}

/// Finds a note in a list in the order of the ids.
fn of_id(notes: &[Fitting], id: u64) -> Option<&Fitting> {
    notes.binary_search_by_key(&id, Fitting::id).ok().map(|i| &notes[i])
}

/// The notes that the client can get, and the links between them.
#[derive(Default)]
struct Graph {
    /// The place of each note and the position of its role, in the order of the ids.
    notes: Vec<(Newest, usize)>,
    /// The few different roles.
    roles: Vec<String>,
    /// A note, and another one to which it has a link.
    links: Vec<(u64, u64)>,
}

impl Graph {
    fn add(&mut self, place: Newest, head: &Head<'_>) {
        let role = self.roles.iter().position(|role| role == head.role).unwrap_or_else(|| {
            self.roles.push(head.role.to_owned());
            self.roles.len() - 1
        });
        self.notes.push((place, role));
        self.links.extend(head.links.iter().map(|other| (place.2.0, *other)));
    }

    fn note(&self, id: u64) -> Option<&(Newest, usize)> {
        self.notes.binary_search_by_key(&id, |(place, _)| place.2.0).ok().map(|i| &self.notes[i])
    }

    /// The notes that a note pulls: the ones that it has a link to, and the ones with a link to it from
    /// a writer with the same rights or more.
    fn pulled_by(&self, id: u64, fitting: &[Fitting]) -> Vec<Fitting> {
        let Some((_, role)) = self.note(id) else { return Vec::new() };
        // An answer has few notes, so this is faster than an index of all links.
        let linked = self.links.iter().filter_map(|(from, to)| {
            if *from == id {
                return self.note(*to);
            }
            let other = (*to == id).then(|| self.note(*from)).flatten()?;
            let rights = compare(&self.roles[other.1], &self.roles[*role]);
            rights.is_some_and(Ordering::is_ge).then_some(other)
        });
        // A note without a word of the question has no score of its own.
        let with_score = |place: Newest| {
            let own = of_id(fitting, place.2.0).copied();
            own.unwrap_or(Fitting { score: 0.0, place })
        };
        linked.map(|(place, _)| with_score(*place)).collect()
    }
}
