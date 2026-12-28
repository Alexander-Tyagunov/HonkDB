//! Reads all notes in pages, for a person who wants to see and check them.

use std::time::Duration;

use honk_store::Direction;

use super::Note;
use super::about::Reading;
use super::head::Head;
use super::recall::links_to_show;
use crate::database::damaged_schema;
use crate::query::Deadline;
use crate::{NoteRight, Result, Snapshot, keys};

/// The most notes of one page.
const MAX_PAGE: usize = 1_000;

impl Snapshot {
    /// What the client can do with the notes. The owner of a database without a memory can write, because
    /// the first note makes the memory.
    pub fn note_right(&self) -> NoteRight {
        match &self.limits {
            Some(limits) if limits.memory.is_none() => NoteRight::None,
            Some(_) if self.can_remember() => NoteRight::Write,
            Some(_) => NoteRight::Read,
            None => self.catalog().notes,
        }
    }

    /// The next notes after the id `after`, in the order of the ids and for each space. The client gets
    /// the same notes as from [`Snapshot::recall`], and only links and records that it can get. An empty
    /// page is the end.
    ///
    /// `from_others` is as in [`crate::Recall`]. The notes have no vector.
    pub fn notes(
        &self,
        after: Option<u64>,
        limit: usize,
        from_others: bool,
        timeout: Option<Duration>,
    ) -> Result<Vec<Note>> {
        let Some(memory) = self.memory() else { return Ok(Vec::new()) };
        let reading = Reading::new(self, memory, Deadline::within(timeout));
        let end = reading.end;
        let Some(first) = after.map_or(Some(0), |id| id.checked_add(1)) else {
            return Ok(Vec::new());
        };
        let limit = limit.clamp(1, MAX_PAGE);
        let mut notes = Vec::new();
        let tree = self.records(memory)?;
        let mut range = tree.range(&keys::record(first), None, Direction::Forward)?;
        while notes.len() < limit {
            end.look()?;
            let Some(entry) = range.next_entry()? else { break };
            let id = keys::id_of(entry.key()).ok_or_else(damaged_schema)?;
            let bytes = entry.value()?;
            let head = Head::read(&bytes)?;
            let is_shown = match &self.limits {
                Some(limits) => limits.shows(memory, id, &bytes, end)?,
                None => from_others || reading.is_trusted(&head),
            };
            if !is_shown || !reading.is_open(&head)? {
                continue;
            }
            let mut note = Note::read(id, &bytes)?;
            let about = note.number.and_then(|number| self.catalog().numbered(number));
            note.about = about.map(|collection| collection.name.clone());
            note.links = links_to_show(&reading, &note, from_others)?;
            note.cites = reading.names_of(&note.cited)?;
            note.vector = None;
            notes.push(note);
        }
        Ok(notes)
    }
}
