use std::ops::Range;

/// The result type of this crate.
pub type Result<T> = std::result::Result<T, Error>;

/// A failure in the database or in the input.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The storage engine reported a failure.
    #[error(transparent)]
    Store(#[from] lobster_store::Error),
    /// The input is not valid. The reader can correct it.
    #[error(transparent)]
    Input(#[from] InputError),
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
}

impl InputError {
    /// Makes an error with a message.
    pub fn new(message: impl Into<String>) -> Self {
        Self { message: message.into(), hint: None, span: None }
    }

    /// Adds what the person or the agent can do.
    #[must_use]
    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub(crate) fn at(mut self, span: Range<usize>) -> Self {
        self.span.get_or_insert(span);
        self
    }

    /// Reports a name that does not exist. The hint gives the nearest name or all names.
    /// An error for a name that is not there, with the most similar known name.
    pub fn unknown<'a>(what: &str, name: &str, known: impl IntoIterator<Item = &'a str>) -> Self {
        let known: Vec<&str> = known.into_iter().collect();
        let nearest = known
            .iter()
            .map(|k| (edit_distance(name, k), *k))
            .filter(|(distance, k)| *distance <= k.len().max(name.len()) / 3 + 1)
            .min();
        let error = Self::new(format!("unknown {what} '{name}'"));
        match nearest {
            Some((_, near)) => error.hint(format!("did you mean '{near}'?")),
            None if known.is_empty() => error.hint(format!("there is no {what} yet")),
            None => error.hint(format!("available: {}", known.join(", "))),
        }
    }
}

/// Levenshtein distance without case.
fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.to_lowercase().chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.to_lowercase().chars().enumerate() {
        let mut diagonal = i;
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let replace = diagonal + usize::from(ca != *cb);
            diagonal = row[j + 1];
            row[j + 1] = replace.min(row[j] + 1).min(diagonal + 1);
        }
    }
    row[b.len()]
}
