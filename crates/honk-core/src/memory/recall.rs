//! Reads notes: the ones that fit a question, or the newest ones.

use std::cmp::Reverse;
use std::sync::Arc;
use std::time::Duration;

use honk_store::Direction;

use super::about::{Kept, Reading};
use super::check::{MAX_SPACE, check_text, topic_of};
use super::copy::Copy;
use super::head::{Content, Head};
use super::links::{Fitting, Graph, Place, Taken, follow, of_id};
use super::rank::{Question, Rank, usual};
use super::scope::Scope;
use super::vector::{Numbers, Vector};
use super::{Note, OWNER, RecordRef};
use crate::database::damaged_schema;
use crate::error::{ErrorCode, InputError};
use crate::query::Deadline;
use crate::{Collection, NoteRight, Result, Snapshot, keys};

/// How many notes a client gets when it gives no number. Studies of agents found that more texts
/// make an answer worse, and that they give an attacker more places.
const DEFAULT_NOTES: usize = 5;
const MAX_NOTES: usize = 50;
/// The bytes of all notes of an answer, which are about 2,000 tokens.
const DEFAULT_BYTES: usize = 8_000;
const MAX_BYTES: usize = 32_000;
/// A recall that looks at fewer notes than this reads them from the file.
const MIN_FOR_COPY: usize = 256;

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
    /// Start at this record of the collection in `about`. A recall then has the notes about the record,
    /// about the records that it links to, about its collection, and about the complete database. Without
    /// a question, they come in this order. With one, the notes about the record are always there, and
    /// come after the ones that fit.
    pub record: Option<u64>,
    /// Only the notes with these ids, at most 50.
    pub ids: Vec<u64>,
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
    /// Also tell how the recall found the notes.
    pub steps: bool,
    /// The most time. A role can have a pattern for the notes, and a long text can need much time for
    /// it. Without a value, there is no limit.
    pub timeout: Option<Duration>,
}

impl Recall {
    /// The most bytes of [`Recall::text`].
    pub const MAX_TEXT: usize = 4_000;
}

/// The result of [`Snapshot::recall`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Recalled {
    /// The best one first.
    pub notes: Vec<Note>,
    /// How many more notes fit, but have no place in the answer.
    pub more: usize,
    /// How many notes of clients with a role of the database fit. [`Recall::from_others`] shows them.
    pub from_others: usize,
    /// The way of the recall, when [`Recall::steps`] is set: the records that it started from, and then
    /// the notes in their order. It can have a note that has no place in the answer.
    pub steps: Vec<Step>,
}

/// One step of a recall.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    /// What it found.
    pub found: Found,
    /// The position of the step that it came from. The first ones have none.
    pub from: Option<usize>,
    /// How it was found.
    pub by: By,
    /// How well a note fits the question. It is a logarithm of odds, so only the difference between two
    /// scores of one answer has a meaning. A record has 0.
    pub score: f32,
}

/// What a [`Step`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    /// The note with this id.
    Note(u64),
    /// A record.
    Record(RecordRef),
}

/// How a [`Step`] found something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    /// The question named this record.
    Start,
    /// A link field of the first record has this record.
    Data,
    /// The note is for this place, and not for the words of a question.
    About,
    /// Its words fit, and they count more than its vector.
    Words,
    /// Its vector is near, and it counts more than the words.
    Meaning,
    /// It has a link to the note before, or the other way round.
    Link,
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
            None => self.catalog().notes == NoteRight::Write && self.catalog().memory().is_some(),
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
        if wanted.text.as_ref().is_some_and(|text| text.len() > Recall::MAX_TEXT) {
            let error = format!("the text to look for has at most {} bytes", Recall::MAX_TEXT);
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
        let mut reading = Reading::new(self, memory, end);
        let scope = Scope::new(&reading, wanted, about)?;
        // To make the copy costs more than to read a few notes.
        let has_few = scope.ids.as_ref().is_some_and(|ids| ids.len() < MIN_FOR_COPY);
        let copy = if has_few { None } else { self.copy_of_notes(memory)? };
        let model = asked.as_ref().map(|(model, _)| model.as_str());
        let fits = copy.as_ref().map(|copy| copy.fits(&question, model));
        if let Some(copy) = &copy {
            reading.use_copy(copy)?;
        }
        let mut graph = Graph::new(copy.as_deref());
        let usual = model.and_then(usual);
        let (mut own, mut others) = (Rank::new(&question, usual), Rank::new(&question, usual));
        let (mut listed, mut listed_others, mut not_shown) = (Vec::new(), 0, 0);
        self.each_note(memory, end, scope.ids.as_deref(), copy.as_deref(), |id, head| {
            let is_wanted = topic.as_ref().is_none_or(|topic| *topic == head.topic)
                && (head.pinned || !wanted.pinned)
                && (head.space.is_none() || head.space == space);
            let Some(group) = scope.group_of(&head).filter(|_| is_wanted) else { return Ok(()) };
            if !reading.is_open(&head)? {
                return Ok(());
            }
            let is_trusted = wanted.from_others || reading.is_trusted(&head);
            let is_in_schema = head.role == OWNER && head.record.is_none();
            if wanted.for_schema && is_trusted && !is_in_schema {
                not_shown += 1;
                return Ok(());
            }
            let (pinned, updated) = (head.pinned, head.updated);
            let place = Place { group: Reverse(group), pinned, updated, id: Reverse(id) };
            let mut fits_question = false;
            if has_question {
                let counted;
                let ((counts, length), near) = match (&head.content, &fits) {
                    (Content::Kept(row, slot), Some(fits)) => {
                        (row.count(*slot, fits), fits.near(*slot, asked.as_ref()))
                    }
                    (Content::Record(texts), _) => {
                        counted = question.count(&texts.parts());
                        ((&counted.counts[..], counted.length), texts.near(asked.as_ref())?)
                    }
                    (Content::Kept(..), None) => return Err(damaged_schema()),
                };
                if is_trusted {
                    graph.add(place, &head);
                }
                let to = if is_trusted { &mut own } else { &mut others };
                fits_question = to.add(counts, length, near, place);
            }
            if fits_question || has_question && !scope.is_nearest(group) {
                return Ok(());
            }
            if is_trusted {
                listed.push(place);
            } else {
                listed_others += 1;
            }
            Ok(())
        })?;
        let mut starts = Vec::new();
        let mut with_score = Vec::new();
        for (score, place) in own.scores() {
            let is_meaning = score.meaning > score.words;
            let note = Fitting { score: score.words + score.meaning, is_meaning, place };
            with_score.push(note);
            if score.fits {
                starts.push(note);
            } else if scope.is_nearest(place.group.0) {
                listed.push(place);
            }
        }
        let mut found = follow(&best(&starts), |id| graph.pulled_by(id, &with_score), MAX_NOTES);
        // The notes that only a link found.
        let by_link: Vec<u64> =
            found.iter().map(|note| note.id).filter(|id| of_id(&starts, *id).is_none()).collect();
        listed.retain(|place| !by_link.contains(&place.id.0));
        listed.sort_unstable_by(|a, b| b.cmp(a));
        let count = starts.len() + by_link.len() + listed.len();
        let from_others =
            others.scores().iter().filter(|(score, _)| score.fits).count() + listed_others;
        let with_question = found.len();
        let rest = listed.iter().take(MAX_NOTES - with_question);
        found.extend(rest.map(|place| Taken {
            id: place.id.0,
            score: 0.0,
            from: None,
            is_meaning: false,
        }));
        let mut steps: Vec<Step> = scope.records.iter().enumerate().map(first_step).collect();
        let most = wanted.limit.unwrap_or(DEFAULT_NOTES).clamp(1, MAX_NOTES);
        let mut free = wanted.max_bytes.unwrap_or(DEFAULT_BYTES).clamp(1, MAX_BYTES);
        let mut notes = Vec::new();
        for (i, taken) in found.iter().enumerate() {
            if notes.len() == most {
                break;
            }
            let id = taken.id;
            let bytes = self.records(memory)?.get(&keys::record(id))?.ok_or_else(damaged_schema)?;
            let mut note = Note::read(id, &bytes)?;
            // Each note has one step after the ones of the records, so its position is known.
            let record = note.number.zip(note.record).and_then(|record| scope.position(record));
            steps.push(Step {
                found: Found::Note(id),
                from: taken.from.map(|from| scope.records.len() + from).or(record),
                by: match taken {
                    Taken { from: Some(_), .. } => By::Link,
                    _ if i >= with_question => By::About,
                    Taken { is_meaning: true, .. } => By::Meaning,
                    _ => By::Words,
                },
                score: taken.score,
            });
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
        if !wanted.steps {
            steps.clear();
        }
        Ok(Recalled { more: count - notes.len() + not_shown, notes, from_others, steps })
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
        if let (Some(ids), Some(copy)) = (ids, copy) {
            let mut rows = ids.iter().filter_map(|id| Some((*id, copy.row(*id)?)));
            return rows.try_for_each(|(id, head)| read(id, head));
        }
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

fn first_step((i, (_, record)): (usize, &(Kept, RecordRef))) -> Step {
    let (from, by) = if i == 0 { (None, By::Start) } else { (Some(0), By::Data) };
    Step { found: Found::Record(record.clone()), from, by, score: 0.0 }
}

/// The links of a note to the notes that the client can get.
pub(super) fn links_to_show(
    reading: &Reading<'_>,
    note: &Note,
    from_others: bool,
) -> Result<Vec<u64>> {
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
