use std::borrow::Cow;
use std::num::NonZeroU32;
use std::ops::Range;

use crate::links::BrokenLink;

/// The result type of this crate.
pub type Result<T> = std::result::Result<T, Error>;

/// A failure in the database or in the input.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The storage engine reported a failure.
    #[error(transparent)]
    Store(#[from] honk_store::Error),
    /// The input is not valid. The reader can correct it.
    #[error(transparent)]
    Input(#[from] InputError),
}

/// The kind of an [`InputError`], for a program that must decide what to do next. The message is
/// for people and agents, and it can change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum ErrorCode {
    /// Another problem in the input.
    #[default]
    InvalidInput,
    /// A collection, a field, a function or another name does not exist, or the client cannot see it.
    UnknownName,
    /// A value does not fit the type of its field.
    InvalidValue,
    /// The record does not exist, or the client cannot see it.
    RecordNotFound,
    /// A record has this id already.
    IdExists,
    /// Another record has a value that only one can have.
    NotUnique,
    /// A required field has no value.
    Required,
    /// A link points to a record that does not exist.
    BrokenLink,
    /// A record breaks a check of its collection.
    CheckFailed,
    /// A record does not have the values any more that the client read.
    RecordChanged,
    /// The memory has another note with this topic, see [`crate::NewNote::replaces`].
    NoteExists,
    /// The client has no right to do this.
    NotAllowed,
    /// The query needs too much memory.
    QueryTooLarge,
    /// The query needs too much time.
    QueryTimeout,
    /// The changes of one write need too much work, see [`crate::Writer::limit_work`].
    WriteTooLarge,
    /// A role can use the new fields, and the caller did not say yes to this.
    RolesCanUse,
    /// A rename to the name that is there already.
    SameName,
    /// A collection or a field had this name before, see [`crate::Writer::reuse_names`].
    NameRetired,
    /// Only the owner of the database can do this.
    OwnerOnly,
    /// The list of old names is full.
    TooManyRenames,
    /// The write was saved earlier, and the client cannot see its answer any more.
    SavedAnswerUnavailable,
    /// The caller stopped the query.
    Canceled,
    /// The database has no website content, or the client cannot see it.
    NoContent,
    /// The database has website content already.
    ContentExists,
    /// An earlier version made the website content, and it needs an upgrade before a write.
    ContentIsOld,
}

impl ErrorCode {
    /// The name in JSON, for example `not_unique`.
    pub fn name(self) -> &'static str {
        match self {
            Self::InvalidInput => "invalid_input",
            Self::UnknownName => "unknown_name",
            Self::InvalidValue => "invalid_value",
            Self::RecordNotFound => "record_not_found",
            Self::IdExists => "id_exists",
            Self::NotUnique => "not_unique",
            Self::Required => "required",
            Self::BrokenLink => "broken_link",
            Self::CheckFailed => "check_failed",
            Self::RecordChanged => "record_changed",
            Self::NoteExists => "note_exists",
            Self::NotAllowed => "not_allowed",
            Self::QueryTooLarge => "query_too_large",
            Self::QueryTimeout => "query_timeout",
            Self::WriteTooLarge => "write_too_large",
            Self::RolesCanUse => "roles_can_use",
            Self::SameName => "same_name",
            Self::NameRetired => "name_retired",
            Self::OwnerOnly => "owner_only",
            Self::TooManyRenames => "too_many_renames",
            Self::SavedAnswerUnavailable => "saved_answer_unavailable",
            Self::Canceled => "canceled",
            Self::NoContent => "no_content",
            Self::ContentExists => "content_exists",
            Self::ContentIsOld => "content_is_old",
        }
    }
}

/// A problem in a query, a record or a name, with a hint that tells how to correct it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}{}", hint.as_ref().map(|h| format!(" ({h})")).unwrap_or_default())]
pub struct InputError {
    /// What is wrong.
    pub message: String,
    /// How to correct it.
    pub hint: Option<String>,
    /// The byte range in the query text.
    pub span: Option<Range<usize>>,
    /// The kind of the problem.
    pub code: ErrorCode,
    /// The number of the change with the problem in a list of changes, starting with 1.
    pub position: Option<NonZeroU32>,
    /// The message without the values of records, when the message has some.
    pub(crate) public: Option<Box<str>>,
    /// The link that goes to no record, only for the program. Its ids can be a secret.
    pub link: Option<Box<BrokenLink>>,
    /// Another version of this program could accept the same rule, so its file is not damaged.
    pub(crate) by_version: bool,
}

impl InputError {
    /// Makes an error with a message.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            hint: None,
            span: None,
            code: ErrorCode::default(),
            position: None,
            public: None,
            link: None,
            by_version: false,
        }
    }

    /// The name of the kind for programs, for example `not_unique`. A place in the text means that the
    /// text of the query is wrong, and this is `invalid_query`.
    pub fn code_name(&self) -> &'static str {
        match self.code {
            ErrorCode::InvalidInput if self.span.is_some() => "invalid_query",
            code => code.name(),
        }
    }

    /// Sets the kind of the problem.
    #[must_use]
    pub fn code(mut self, code: ErrorCode) -> Self {
        self.code = code;
        self
    }

    /// Tells that another version could accept the same text, because its limits or its patterns are
    /// different.
    #[must_use]
    pub(crate) fn by_version(mut self) -> Self {
        self.by_version = true;
        self
    }

    /// Adds what the person or the agent can do.
    #[must_use]
    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// Gives the same message without the values of records and without text from a query.
    #[must_use]
    pub(crate) fn public(mut self, message: impl Into<String>) -> Self {
        self.public = Some(message.into().into_boxed_str());
        self
    }

    pub(crate) fn link(mut self, link: BrokenLink) -> Self {
        self.link = Some(Box::new(link));
        self
    }

    /// The message for a log or a program that must not get the values of records.
    pub fn public_message(&self) -> &str {
        self.public.as_deref().unwrap_or(&self.message)
    }

    /// Tells where the problem is: `place: message`.
    #[must_use]
    pub fn context(mut self, place: impl std::fmt::Display) -> Self {
        self.message = format!("{place}: {}", self.message);
        self.public = self.public.map(|message| format!("{place}: {message}").into());
        self
    }

    /// Adds the number of the change with the problem, and that no change was saved.
    #[must_use]
    pub fn in_change(self, position: u32) -> Self {
        let mut error = self.context(format_args!("change {position}"));
        error.message.push_str("; nothing was saved");
        error.public = error.public.map(|message| format!("{message}; nothing was saved").into());
        error.position = NonZeroU32::new(position);
        error
    }

    /// The same as [`Self::context`] for a problem in the text of a rule. The span is not a place in a query.
    pub(crate) fn in_rule(self, place: impl std::fmt::Display) -> Self {
        Self { span: None, ..self.context(place) }
    }

    pub(crate) fn at(mut self, span: Range<usize>) -> Self {
        self.span.get_or_insert(span);
        self
    }

    /// An error for a name that is not there, with the most similar known name.
    pub fn unknown<'a>(what: &str, name: &str, known: impl IntoIterator<Item = &'a str>) -> Self {
        let known: Vec<&str> = known.into_iter().collect();
        let nearest = nearest(name, &known);
        let error =
            Self::new(format!("unknown {what} '{}'", cut(name))).code(ErrorCode::UnknownName);
        match nearest {
            Some(near) => error.hint(format!("did you mean '{near}'?")),
            None if known.is_empty() => error.hint(format!("there is no {what} yet")),
            None if known.len() > MAX_LISTED => {
                let (first, more) = known.split_at(MAX_LISTED);
                error.hint(format!("available: {} and {} more", first.join(", "), more.len()))
            }
            None => error.hint(format!("available: {}", known.join(", "))),
        }
    }
}

/// The most known names in a hint.
const MAX_LISTED: usize = 20;

/// The most bytes of a name in an error, and of one that gets a suggestion.
const MAX_NAME: usize = 200;
/// The most known names that one error compares.
const MAX_COMPARED: usize = 1000;

/// The start of a long text: at most 200 bytes and `…`. An error that repeats a name or a value of the
/// caller must use it, because the caller chooses the length.
pub fn cut(name: &str) -> Cow<'_, str> {
    if name.len() <= MAX_NAME {
        return name.into();
    }
    let end = (0..=MAX_NAME).rev().find(|i| name.is_char_boundary(*i)).unwrap_or(0);
    format!("{}…", &name[..end]).into()
}

/// The most similar known name, if one is similar enough.
fn nearest<'a>(name: &str, known: &[&'a str]) -> Option<&'a str> {
    if name.len() > MAX_NAME {
        return None;
    }
    let lower: Vec<char> = name.to_lowercase().chars().collect();
    let compared = known.iter().filter(|k| k.len() <= MAX_NAME).take(MAX_COMPARED);
    let similar = compared.filter_map(|k| {
        let limit = k.len().max(name.len()) / 3 + 1;
        edit_distance(&lower, k, limit).map(|distance| (distance, *k))
    });
    similar.min().map(|(_, near)| near)
}

/// Levenshtein distance to `b` without case. `a` has small letters already. It is `None` when the
/// distance is larger than `limit`, and then the work ends early.
fn edit_distance(a: &[char], b: &str, limit: usize) -> Option<usize> {
    let b: Vec<char> = b.to_lowercase().chars().collect();
    if a.len().abs_diff(b.len()) > limit {
        return None;
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut diagonal = i;
        row[0] = i + 1;
        let mut least = row[0];
        for (j, cb) in b.iter().enumerate() {
            let replace = diagonal + usize::from(ca != cb);
            diagonal = row[j + 1];
            row[j + 1] = replace.min(row[j] + 1).min(diagonal + 1);
            least = least.min(row[j + 1]);
        }
        // No later row can have a smaller number than this one.
        if least > limit {
            return None;
        }
    }
    Some(row[b.len()]).filter(|distance| *distance <= limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hint(name: &str, known: &[&str]) -> String {
        InputError::unknown("field", name, known.iter().copied()).hint.unwrap_or_default()
    }

    #[test]
    fn a_similar_name_is_a_suggestion() {
        let known = ["status", "total", "customer"];
        for (name, near) in [("Statsu", "status"), ("totl", "total"), ("costumer", "customer")] {
            assert_eq!(hint(name, &known), format!("did you mean '{near}'?"));
        }
        assert_eq!(hint("zzzzzzzz", &known), "available: status, total, customer");
        assert_eq!(hint("a", &[]), "there is no field yet");
        assert_eq!(hint("ÜBER", &["über"]), "did you mean 'über'?");
        let lower = |text: &str| text.chars().collect::<Vec<_>>();
        assert_eq!(edit_distance(&lower("kitten"), "Sitting", 3), Some(3));
        assert_eq!(edit_distance(&lower("kitten"), "Sitting", 2), None);
        assert_eq!(edit_distance(&[], "abc", 3), Some(3));
    }

    #[test]
    fn a_hint_lists_at_most_20_names() {
        let names: Vec<_> = (10..35).map(|i| format!("name{i}")).collect();
        let known: Vec<_> = names.iter().map(String::as_str).collect();
        let first = known[..20].join(", ");
        assert_eq!(hint("zzzzzzzz", &known), format!("available: {first} and 5 more"));
        assert_eq!(hint("zzzzzzzz", &known[..20]), format!("available: {first}"));
    }

    #[test]
    fn a_long_name_is_cut() {
        let longest = "a".repeat(MAX_NAME);
        assert_eq!(hint(&longest, &[&longest]), format!("did you mean '{longest}'?"));
        let long = "é".repeat(1 << 19) + "a";
        let error = InputError::unknown("field", &format!("a{long}"), [long.as_str()]);
        // The limit is in the middle of a character.
        assert_eq!(error.message, format!("unknown field 'a{}…'", "é".repeat(99)));
        assert_eq!(cut(&longest), longest);
        assert_eq!(cut(&(longest.clone() + "b")), longest + "…");
    }
}
