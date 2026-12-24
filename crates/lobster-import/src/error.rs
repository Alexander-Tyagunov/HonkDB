//! The errors of an import.

use std::io;

/// A result with an import [`Error`].
pub type Result<T> = std::result::Result<T, Error>;

/// Why an import failed. A failed import changes nothing.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The file cannot be read.
    #[error(transparent)]
    Io(#[from] io::Error),
    /// The file is not valid CSV.
    #[error(transparent)]
    Csv(#[from] csv::Error),
    /// The file is not valid JSON.
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    /// A line of a `.jsonl` file is not valid JSON.
    #[error("line {number}: {source}")]
    Line {
        /// The first line is 1.
        number: usize,
        /// The problem in the line.
        source: serde_json::Error,
    },
    /// The content does not fit a table.
    #[error("{0}")]
    Content(String),
    /// The database refused a record.
    #[error("record {number} of the file: {source}")]
    Record {
        /// The first record is 1.
        number: usize,
        /// The reason.
        source: lobster_core::Error,
    },
    /// A step cannot change the table.
    #[error("step {number}, `{step}`: {source}")]
    Step {
        /// The first step is 1.
        number: usize,
        /// The text of the step.
        step: String,
        /// The reason.
        source: Box<Self>,
    },
    /// A line of a recipe is wrong.
    #[error("line {number} of the recipe: {source}")]
    Recipe {
        /// The first line is 1.
        number: usize,
        /// The reason.
        source: Box<Self>,
    },
    /// A tab cannot be imported.
    #[error("tab '{name}': {source}")]
    Tab {
        /// The name of the tab.
        name: String,
        /// The reason.
        source: Box<Self>,
    },
    /// The database refused the collection or the commit.
    #[error(transparent)]
    Database(#[from] lobster_core::Error),
    /// The progress function stopped the import.
    #[error("the import was stopped, and nothing was saved")]
    Stopped,
}

impl From<lobster_core::InputError> for Error {
    fn from(error: lobster_core::InputError) -> Self {
        Self::Database(error.into())
    }
}
