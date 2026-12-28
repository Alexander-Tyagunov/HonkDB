//! The features that a file uses. A program that does not know one must not open the file.

use std::fmt;

use crate::{Error, Result};

/// A capability that changes the content of a file. The file has a list of the ones that it needs.
///
/// The names of all layers are here, so two features never have the same name. A name is part of
/// the file format: do not change one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Feature {
    /// A field with a fixed list of values.
    Choices,
    /// Trees that keep a value one time with a list of its ids.
    CompactIndexes,
    /// Fields that are required or unique, or have a default value or automatic numbers.
    Rules,
    /// Fields with amounts of one currency.
    Money,
    /// Conditions that each record of a collection must follow.
    Checks,
    /// Fields that a query computes from the other fields of the record.
    Computed,
    /// Groups of fields whose values are unique together, each with an index.
    UniqueTogether,
    /// A log of all changes, with the earlier states of the records.
    History,
    /// A time zone that is not UTC.
    TimeZone,
    /// Default values that come from an expression.
    DefaultExpressions,
    /// Fields with files, and the trees with their content.
    Files,
    /// Fields with a local time and its time zone.
    Appointments,
    /// Writes that the program does after a write.
    Triggers,
    /// Writes that a program does at planned times.
    Schedules,
    /// Clients that see only some records.
    Roles,
    /// Answers to writes that a client can repeat.
    SavedAnswers,
    /// Saved rules with a number such as `1e-7`, which release 0.1.0 cannot read.
    QueryExponents,
    /// Rules, computed fields or roles with a pattern for a text.
    Patterns,
    /// A collection or a field got another name. The schema keeps the old names.
    ChangedSchema,
    /// A collection with the notes of people and agents, which only its own operations can write.
    Memory,
    /// Collections with the content of a website, which only its own operations can write.
    Content,
    /// All pages are encrypted. Only the envelope of such a file has this feature, see
    /// [`crate::envelope`].
    Encryption,
}

impl Feature {
    const ALL: [Self; 22] = [
        Self::Choices,
        Self::CompactIndexes,
        Self::Rules,
        Self::Money,
        Self::Checks,
        Self::Computed,
        Self::UniqueTogether,
        Self::History,
        Self::TimeZone,
        Self::DefaultExpressions,
        Self::Files,
        Self::Appointments,
        Self::Triggers,
        Self::Schedules,
        Self::Roles,
        Self::SavedAnswers,
        Self::QueryExponents,
        Self::Patterns,
        Self::ChangedSchema,
        Self::Memory,
        Self::Content,
        Self::Encryption,
    ];

    /// The name in the file and in errors.
    pub fn name(self) -> &'static str {
        match self {
            Self::Choices => "choices",
            Self::CompactIndexes => "compact_indexes",
            Self::Rules => "rules",
            Self::Money => "money",
            Self::Checks => "checks",
            Self::Computed => "computed",
            Self::UniqueTogether => "unique_together",
            Self::History => "history",
            Self::TimeZone => "time_zone",
            Self::DefaultExpressions => "default_expressions",
            Self::Files => "files",
            Self::Appointments => "appointments",
            Self::Triggers => "triggers",
            Self::Schedules => "schedules",
            Self::Roles => "roles",
            Self::SavedAnswers => "saved_answers",
            Self::QueryExponents => "query_exponents",
            Self::Patterns => "patterns",
            Self::ChangedSchema => "changed_schema",
            Self::Memory => "memory",
            Self::Content => "content",
            Self::Encryption => "encryption",
        }
    }
}

impl fmt::Display for Feature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A set of features.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Features(u32);

impl Features {
    pub(crate) fn add(&mut self, feature: Feature) {
        self.0 |= 1 << feature as u32;
    }

    pub(crate) fn has(self, feature: Feature) -> bool {
        self.0 & (1 << feature as u32) != 0
    }

    pub(crate) fn iter(self) -> impl Iterator<Item = Feature> {
        Feature::ALL.into_iter().filter(move |feature| self.has(*feature))
    }

    /// Writes the length and the names with a space between them. Returns the size.
    pub(crate) fn encode(self, out: &mut [u8]) -> usize {
        let names: Vec<_> = self.iter().map(Feature::name).collect();
        let text = names.join(" ");
        out[..2].copy_from_slice(&(text.len() as u16).to_le_bytes());
        out[2..2 + text.len()].copy_from_slice(text.as_bytes());
        2 + text.len()
    }

    /// Reads the list of the features that a program must know.
    pub(crate) fn decode(bytes: &[u8]) -> Result<Self> {
        let damaged = || Error::Corrupt("the list of features is not valid".into());
        let len = usize::from(u16::from_le_bytes([bytes[0], bytes[1]]));
        let text = bytes.get(2..2 + len).ok_or_else(damaged)?;
        let mut features = Self::default();
        for name in text.split(|byte| *byte == b' ').filter(|name| !name.is_empty()) {
            // The name goes into an error, and a person can make a file with any bytes.
            if name.len() > 40 || !name.iter().all(|c| c.is_ascii_lowercase() || *c == b'_') {
                return Err(damaged());
            }
            match Feature::ALL.into_iter().find(|known| known.name().as_bytes() == name) {
                Some(known) => features.add(known),
                None => {
                    return Err(Error::UnknownFeature(String::from_utf8_lossy(name).into_owned()));
                }
            }
        }
        Ok(features)
    }
}
