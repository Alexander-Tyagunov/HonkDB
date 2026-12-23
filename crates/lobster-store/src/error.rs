use std::{fmt, io};

use crate::Feature;

/// The result type of this crate.
pub type Result<T> = std::result::Result<T, Error>;

/// A storage failure.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The operating system reported a failure.
    Io(io::Error),
    /// Another process has the file open.
    Locked,
    /// The file is not a database, or its content is damaged.
    Corrupt(String),
    /// The file uses a format version that this build cannot read.
    UnsupportedVersion(u32),
    /// The file uses a feature that this build does not know.
    UnknownFeature(String),
    /// The file has format 1, which cannot have this feature.
    OldFormat(Feature),
    /// The file is encrypted. Open it with a storage that decrypts it.
    Encrypted,
    /// The password or the key does not open the file.
    WrongKey,
    /// The caller gave a password or a key, but the file is not encrypted.
    NotEncrypted,
    /// The key is longer than [`crate::MAX_KEY_LEN`].
    KeyTooLong(usize),
    /// The value is too long to store.
    ValueTooLong(usize),
    /// All reader slots are in use.
    TooManyReaders,
    /// An earlier change in this transaction failed, so it cannot be committed.
    TransactionFailed,
    /// A commit failed in a sync or in the write of the meta page.
    /// Open the file again to find the last durable state.
    CommitUnknown,
}

impl Error {
    /// Makes the same error again, for each caller that shares a failed commit. An i/o error keeps
    /// its kind and its text.
    #[must_use]
    pub fn copy(&self) -> Self {
        match self {
            Self::Io(e) => Self::Io(io::Error::new(e.kind(), e.to_string())),
            Self::Locked => Self::Locked,
            Self::Corrupt(what) => Self::Corrupt(what.clone()),
            Self::UnsupportedVersion(v) => Self::UnsupportedVersion(*v),
            Self::UnknownFeature(name) => Self::UnknownFeature(name.clone()),
            Self::OldFormat(feature) => Self::OldFormat(*feature),
            Self::Encrypted => Self::Encrypted,
            Self::WrongKey => Self::WrongKey,
            Self::NotEncrypted => Self::NotEncrypted,
            Self::KeyTooLong(n) => Self::KeyTooLong(*n),
            Self::ValueTooLong(n) => Self::ValueTooLong(*n),
            Self::TooManyReaders => Self::TooManyReaders,
            Self::TransactionFailed => Self::TransactionFailed,
            Self::CommitUnknown => Self::CommitUnknown,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "i/o error: {e}"),
            Self::Locked => f.write_str("the database is open in another process"),
            Self::Corrupt(what) => write!(f, "the file is damaged or is not a database: {what}"),
            Self::UnsupportedVersion(v) => write!(f, "file format version {v} is not supported"),
            Self::UnknownFeature(name) => {
                write!(f, "the file uses '{name}'. Open it with a newer version of LobsterDB")
            }
            Self::OldFormat(feature) => {
                write!(f, "the file has an old format without '{feature}'. Upgrade the file first")
            }
            Self::Encrypted => f.write_str("the database is encrypted, give its password or key"),
            Self::WrongKey => f.write_str(
                "this is not the password or the key of the database, or somebody changed the file",
            ),
            Self::NotEncrypted => f.write_str(
                "the database is not encrypted, but there is a password or a key for it. If you \
                 expected an encrypted file, somebody can have replaced it",
            ),
            Self::KeyTooLong(n) => {
                write!(f, "key has {n} bytes, the maximum is {}", crate::MAX_KEY_LEN)
            }
            Self::ValueTooLong(n) => write!(f, "value has {n} bytes, the maximum is 2 GiB"),
            Self::TooManyReaders => f.write_str("too many concurrent readers"),
            Self::TransactionFailed => {
                f.write_str("an earlier change failed, start the transaction again")
            }
            Self::CommitUnknown => {
                f.write_str("a commit failed and its result is unknown, open the database again")
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            // The text of `e` is in `Display`, so a chain of causes continues after it.
            Self::Io(e) => e.source(),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}
