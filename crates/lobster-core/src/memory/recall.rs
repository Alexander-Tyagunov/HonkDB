//! Reads notes: the ones that fit a question, or the newest ones.

use std::borrow::Cow;
use std::cmp::{Ordering, Reverse};
use std::time::Duration;

use lobster_store::Direction;

use super::links::{follow, from_text as links_of};
use super::rank::{Rank, question};
use super::vector::{Vector, cosine};
use super::{MAX_SPACE, Note, OWNER, WRITER, can_see, check_text, compare, rank, topic_of};
use crate::database::damaged_schema;
use crate::error::{ErrorCode, InputError};
use crate::query::Deadline;
use crate::record::Reader;
use crate::{Collection, Result, Snapshot, Timestamp, Value, keys};

/// How many notes a client gets when it gives no number. Studies of agents found that more texts
/// make an answer worse, and that they give an attacker more places.
const DEFAULT_NOTES: usize = 5;
const MAX_NOTES: usize = 50;
/// The bytes of all notes of an answer, which are about 2,000 tokens.
const DEFAULT_BYTES: usize = 8_000;
const MAX_BYTES: usize = 32_000;
/// The most bytes of a question.
const MAX_QUESTION: usize = 4_000;

/// How much a word counts in the parts of a note.
const IN_TOPIC: f32 = 2.0;
const IN_TEXT: f32 = 1.0;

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
    /// Also the notes of this space. Without it, only notes without a space.
    pub space: Option<String>,
    /// Only pinned notes.
    pub pinned: bool,
    /// Also notes of clients with a role of the database. A client with such a role never gets the
    /// notes of another one, and not their number.
    pub from_others: bool,
    /// Only notes of the owner. [`Recalled::more`] also counts the other ones.
    pub of_owner: bool,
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

/// The place of a note in an order without a question.
type Newest = (bool, Timestamp, Reverse<u64>);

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
        let words = wanted.text.as_deref().map(question).unwrap_or_default();
        let asked = wanted.vector.as_ref();
        let asked =
            asked.map(|asked| Ok::<_, InputError>((asked.model.as_str(), asked.to_text()?)));
        let asked = asked.transpose()?;
        let has_question =
            asked.is_some() || wanted.text.as_ref().is_some_and(|text| !text.trim().is_empty());
        let topic = wanted.topic.as_deref().map(topic_of);
        // A note has its space without the blanks around it.
        let space = wanted.space.as_deref().map(str::trim);
        let end = Deadline::within(wanted.timeout);
        space.map(|space| check_text("space", space, MAX_SPACE)).transpose()?;
        let now = Timestamp::now();
        let (mut can_follow, mut links) = (Vec::new(), Vec::new());
        let mut own = Rank::new(words.clone());
        let mut others = Rank::new(words);
        let (mut listed, mut listed_others, mut not_shown) = (Vec::new(), 0, 0);
        self.each_note(memory, end, |id, bytes| {
            let head = Head::read(bytes)?;
            let is_wanted = topic.as_ref().is_none_or(|topic| *topic == head.topic)
                && about.is_none_or(|about| Some(about.number) == head.about)
                && (head.pinned || !wanted.pinned)
                && (head.space.is_none() || head.space == space)
                && head.until.is_none_or(|until| until > now)
                && head.about.is_none_or(|number| self.catalog().numbered(number).is_some());
            if !is_wanted {
                return Ok(());
            }
            if self.limits.as_ref().is_some_and(|limits| !can_see(&limits.role, head.role)) {
                return Ok(());
            }
            let is_trusted =
                wanted.from_others || self.limits.is_some() || rank(head.role) >= rank(WRITER);
            if wanted.of_owner && is_trusted && head.role != OWNER {
                not_shown += 1;
                return Ok(());
            }
            let place = (head.pinned, head.updated, Reverse(id));
            if has_question {
                let parts = [
                    (head.topic, IN_TOPIC),
                    (head.text, IN_TEXT),
                    (head.also.unwrap_or_default(), IN_TEXT),
                ];
                if is_trusted {
                    can_follow.push((id, head.role.to_owned()));
                    links.extend(links_of(head.links)?.into_iter().map(|other| (id, other)));
                }
                let to = if is_trusted { &mut own } else { &mut others };
                let near = match (&asked, head.vector) {
                    (Some((model, asked)), Some((of, vector)))
                        if *model == of && asked.len() == vector.len() =>
                    {
                        Some(cosine(asked, vector)?)
                    }
                    _ => None,
                };
                to.add(&parts, near, || (place, id));
            } else if is_trusted {
                listed.push((place, id));
            } else {
                listed_others += 1;
            }
            Ok(())
        })?;
        let (found, from_others) = if has_question {
            let ranked = own.sorted(|(place, _): &(Newest, u64)| *place);
            let ranked: Vec<_> = ranked.into_iter().map(|(score, (_, id))| (score, id)).collect();
            (
                follow(&ranked, &pulls(&can_follow, &links), MAX_NOTES),
                others.sorted(|(place, _)| *place).len(),
            )
        } else {
            listed.sort_unstable_by(|a, b| b.cmp(a));
            (listed.into_iter().map(|(_, id)| id).collect(), listed_others)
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
            note.links = self.links_to_show(memory, &note, wanted.from_others, end)?;
            let more = [&note.also, &note.about, &note.space, &note.source];
            let more: usize = more.into_iter().flatten().map(String::len).sum();
            let size = note.topic.len() + note.text.len() + more;
            // The best note always has a place, because an empty answer would be wrong.
            if size > free && !notes.is_empty() {
                continue;
            }
            free = free.saturating_sub(size);
            notes.push(note);
        }
        Ok(Recalled { more: found.len() - notes.len() + not_shown, notes, from_others })
    }

    /// The links of a note to the notes that the client can get.
    fn links_to_show(
        &self,
        memory: &Collection,
        note: &Note,
        from_others: bool,
        end: Deadline,
    ) -> Result<Vec<u64>> {
        let (now, mut links) = (Timestamp::now(), Vec::new());
        for id in &note.links {
            let Some(bytes) = self.records(memory)?.get(&keys::record(*id))? else { continue };
            let head = Head::read(&bytes)?;
            let is_shown = match &self.limits {
                Some(limits) => {
                    limits.shows(memory, *id, &bytes, end)? && can_see(&limits.role, head.role)
                }
                None => from_others || rank(head.role) >= rank(WRITER),
            };
            let is_over = head.until.is_some_and(|until| until <= now);
            if is_shown
                && !is_over
                && head.about.is_none_or(|number| self.catalog().numbered(number).is_some())
            {
                links.push(*id);
            }
        }
        Ok(links)
    }

    /// Reads each note that the role of the client shows.
    fn each_note(
        &self,
        memory: &Collection,
        end: Deadline,
        mut read: impl FnMut(u64, &[u8]) -> Result<()>,
    ) -> Result<()> {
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
            read(id, bytes)?;
        }
        Ok(())
    }
}

/// Which note pulls which one. `notes` has the role of the writer of each note that the client can get,
/// in the order of the ids, and `links` the links of these notes.
fn pulls(notes: &[(u64, String)], links: &[(u64, u64)]) -> Vec<(u64, u64)> {
    let role = |id| notes.binary_search_by_key(&id, |(id, _)| *id).map(|i| notes[i].1.as_str());
    let mut pulls = Vec::new();
    for (id, other) in links {
        let (Ok(writer), Ok(other_writer)) = (role(*id), role(*other)) else { continue };
        pulls.push((*id, *other));
        if compare(writer, other_writer).is_some_and(Ordering::is_ge) {
            pulls.push((*other, *id));
        }
    }
    pulls
}

/// The parts of a stored note that a recall looks at. It borrows them, so a scan copies nothing.
struct Head<'a> {
    topic: &'a str,
    text: &'a str,
    also: Option<&'a str>,
    about: Option<u32>,
    space: Option<&'a str>,
    pinned: bool,
    until: Option<Timestamp>,
    role: &'a str,
    updated: Timestamp,
    links: Option<&'a str>,
    vector: Option<(&'a str, &'a str)>,
}

impl<'a> Head<'a> {
    fn read(bytes: &'a [u8]) -> Result<Self> {
        let mut reader = Reader::new(bytes, 0);
        let topic = text(&mut reader)?.ok_or_else(damaged_schema)?;
        let content = text(&mut reader)?.ok_or_else(damaged_schema)?;
        let also = text(&mut reader)?;
        let about = match reader.value()? {
            Value::Null => None,
            Value::Int(number) => Some(u32::try_from(number).map_err(|_| damaged_schema())?),
            _ => return Err(damaged_schema()),
        };
        let [space, _source] = [text(&mut reader)?, text(&mut reader)?];
        let pinned = matches!(reader.value()?, Value::Bool(true));
        let until = time(&mut reader)?;
        let _by = reader.value()?;
        let role = text(&mut reader)?.ok_or_else(damaged_schema)?;
        let (_version, _created) = (reader.value()?, reader.value()?);
        let updated = time(&mut reader)?.ok_or_else(damaged_schema)?;
        let links = text(&mut reader)?;
        let vector = text(&mut reader)?.zip(text(&mut reader)?);
        Ok(Self {
            topic,
            text: content,
            also,
            about,
            space,
            pinned,
            until,
            role,
            updated,
            links,
            vector,
        })
    }
}

fn text<'a>(reader: &mut Reader<'a>) -> Result<Option<&'a str>> {
    match reader.value()? {
        Value::Str(Cow::Borrowed(text)) => Ok(Some(text)),
        Value::Null => Ok(None),
        _ => Err(damaged_schema()),
    }
}

fn time(reader: &mut Reader<'_>) -> Result<Option<Timestamp>> {
    match reader.value()? {
        Value::Timestamp(time) => Ok(Some(time)),
        Value::Null => Ok(None),
        _ => Err(damaged_schema()),
    }
}
