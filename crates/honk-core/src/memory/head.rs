//! What a recall looks at in each note.

use std::borrow::Cow;

use super::about::{self, Kept};
use super::copy::Row;
use super::links;
use super::vector::Numbers;
use crate::database::damaged_schema;
use crate::record::Reader;
use crate::{Result, Timestamp, Value};

/// How much a word counts in the parts of a note.
const IN_TOPIC: u32 = 2;
const IN_TEXT: u32 = 1;

/// The parts of a note that a recall looks at, from a record or from the copy in memory. It borrows
/// them. Who can get a note depends only on these fields, so both sources have the same rules.
pub(super) struct Head<'a> {
    pub(super) topic: &'a str,
    pub(super) about: Option<u32>,
    pub(super) record: Option<u64>,
    pub(super) space: Option<&'a str>,
    pub(super) pinned: bool,
    pub(super) until: Option<Timestamp>,
    pub(super) role: &'a str,
    pub(super) updated: Timestamp,
    pub(super) content: Content<'a>,
}

/// The large parts of a note.
pub(super) enum Content<'a> {
    Record(Texts<'a>),
    /// A note of the copy in memory, and its position there.
    Kept(&'a Row, usize),
}

/// The large parts as a record has them.
pub(super) struct Texts<'a> {
    pub(super) topic: &'a str,
    pub(super) text: &'a str,
    pub(super) also: Option<&'a str>,
    /// The name of the model, and the numbers.
    vector: Option<(&'a str, &'a str)>,
    links: Vec<u64>,
    cites: Vec<Kept>,
}

impl<'a> Head<'a> {
    pub(super) fn read(bytes: &'a [u8]) -> Result<Self> {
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
        let links = links::from_text(text(&mut reader)?)?;
        let vector = text(&mut reader)?.zip(text(&mut reader)?);
        let record = about::record_from_text(text(&mut reader)?, about)?;
        let cites = about::from_text(text(&mut reader)?)?;
        let content = Content::Record(Texts { topic, text: content, also, vector, links, cites });
        Ok(Self { topic, about, record, space, pinned, until, role, updated, content })
    }

    /// The ids of the notes that it has a link to.
    pub(super) fn links(&self) -> &[u64] {
        match &self.content {
            Content::Record(texts) => &texts.links,
            Content::Kept(row, _) => row.links(),
        }
    }

    /// The records that it cites.
    pub(super) fn cites(&self) -> &[Kept] {
        match &self.content {
            Content::Record(texts) => &texts.cites,
            Content::Kept(row, _) => row.cites(),
        }
    }
}

impl Texts<'_> {
    /// The parts with the weight of their words.
    pub(super) fn parts(&self) -> [(&str, u32); 3] {
        [(self.topic, IN_TOPIC), (self.text, IN_TEXT), (self.also.unwrap_or_default(), IN_TEXT)]
    }

    pub(super) fn vector(&self) -> Result<Option<(&str, Numbers)>> {
        self.vector.map(|(model, text)| Ok((model, Numbers::read(text)?))).transpose()
    }

    /// How near the vector is to the one of the question, when both are of the same model.
    pub(super) fn near(&self, asked: Option<&(String, Numbers)>) -> Result<Option<f32>> {
        match (asked, self.vector) {
            (Some((model, asked)), Some((of, text))) if model == of => {
                Ok(asked.cosine(&Numbers::read(text)?))
            }
            _ => Ok(None),
        }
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
