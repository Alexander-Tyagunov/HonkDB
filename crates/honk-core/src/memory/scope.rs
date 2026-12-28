//! Which notes a recall looks at, and how near they are to the record that it starts with.
//!
//! With a record, a recall looks at four groups, and each one is further away than the one before: the
//! notes about the record, about the records that it links to, about its collection, and about the
//! complete database. An index has the notes of each group, so the time does not grow with the notes
//! about other records.

use super::about::{Kept, Reading, RecordRef};
use super::head::Head;
use super::recall::Recall;
use crate::error::{ErrorCode, InputError};
use crate::record::Reader;
use crate::writer::no_record;
use crate::{Collection, Result, Type, Value};

/// The most ids in one question.
const MAX_IDS: usize = 50;
/// The groups after the records.
const COLLECTION: u8 = 2;
const DATABASE: u8 = 3;

pub(super) struct Scope {
    about: Option<u32>,
    /// The record of the question, and then the ones that it links to and that the client can read.
    pub(super) records: Vec<(Kept, RecordRef)>,
    /// The only notes to look at, in their order, or all of them.
    pub(super) ids: Option<Vec<u64>>,
}

impl Scope {
    pub(super) fn new(
        reading: &Reading<'_>,
        wanted: &Recall,
        about: Option<&Collection>,
    ) -> Result<Self> {
        let invalid = |error: String| InputError::new(error).code(ErrorCode::InvalidValue);
        if wanted.ids.len() > MAX_IDS {
            return Err(invalid(format!("a recall can have at most {MAX_IDS} ids")).into());
        }
        let records = match (wanted.record, about) {
            (None, _) => Vec::new(),
            (Some(id), Some(about)) => records_from(reading, about, id)?,
            (Some(_), None) => {
                return Err(invalid("a record needs its collection in about".into()).into());
            }
        };
        let mut ids = wanted.ids.clone();
        if ids.is_empty() && !records.is_empty() {
            for (record, _) in &records {
                ids.extend(reading.ids_about(Some(*record))?);
            }
            ids.extend(reading.ids_about(None)?);
        }
        ids.sort_unstable();
        ids.dedup();
        let has_ids = !(wanted.ids.is_empty() && records.is_empty());
        Ok(Self { about: about.map(|about| about.number), records, ids: has_ids.then_some(ids) })
    }

    /// The group of a note, from 0 for the nearest one, or `None` when the question is not for it.
    pub(super) fn group_of(&self, head: &Head<'_>) -> Option<u8> {
        if self.records.is_empty() {
            return self.about.is_none_or(|about| head.about == Some(about)).then_some(0);
        }
        match (head.about, head.record) {
            (None, _) => Some(DATABASE),
            (about, None) => (about == self.about).then_some(COLLECTION),
            (Some(about), Some(id)) => self.position((about, id)).map(|i| u8::from(i > 0)),
        }
    }

    /// The position of a record in [`Self::records`].
    pub(super) fn position(&self, record: Kept) -> Option<usize> {
        self.records.iter().position(|(known, _)| *known == record)
    }

    /// Returns `true` for a note about the record of the question. Each question is for it.
    pub(super) fn is_nearest(&self, group: u8) -> bool {
        group == 0 && !self.records.is_empty()
    }
}

/// A record, and the ones that its link fields name.
fn records_from(reading: &Reading<'_>, of: &Collection, id: u64) -> Result<Vec<(Kept, RecordRef)>> {
    let Some(bytes) = reading.record(of, id)? else {
        return Err(no_record(&of.name, id).into());
    };
    let mut kept: Vec<Kept> = vec![(of.number, id)];
    let mut reader = Reader::new(&bytes, 0);
    for field in &of.fields {
        let value = reader.value()?;
        if let (Type::Link(target), Value::Int(to)) = (&field.ty, value)
            && let Some(target) = reading.collection(target)
        {
            kept.push((target.number, to as u64));
        }
    }
    let mut records: Vec<(Kept, RecordRef)> = Vec::new();
    for record in kept {
        if records.iter().all(|(known, _)| *known != record) {
            let names = reading.names_of(&[record])?;
            records.extend(names.into_iter().map(|name| (record, name)));
        }
    }
    Ok(records)
}
