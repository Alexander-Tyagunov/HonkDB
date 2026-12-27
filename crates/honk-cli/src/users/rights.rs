//! What a user can do: one built-in role or one role of the database, and the right to the notes.

use anyhow::{Result, bail};
use clap::ValueEnum;
use serde::{Deserialize, Serialize};

/// What a user can do with the complete database.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Query and describe
    Read,
    /// Also change records and add collections
    Write,
    /// Also make backups and read the metrics
    Admin,
    /// Make backups and read the metrics, and nothing else. A backup has all data
    Backup,
}

impl Role {
    /// Says if a user with this role can do what needs the other one.
    pub fn permits(self, needed: Self) -> bool {
        match self {
            Self::Admin => true,
            Self::Write => matches!(needed, Self::Write | Self::Read),
            Self::Read => needed == Self::Read,
            Self::Backup => needed == Self::Backup,
        }
    }

    pub(super) fn name(self) -> String {
        format!("{self:?}").to_lowercase()
    }
}

/// What a user can do with the notes of agents. For a role of the database, its rule decides.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize, ValueEnum,
)]
#[serde(rename_all = "lowercase")]
pub enum Knowledge {
    /// It does not learn that there are notes
    #[default]
    None,
    /// Find and read notes
    Use,
    /// Also save and delete notes. It needs the role write
    Add,
}

/// The rights of a new user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rights {
    pub grant: Grant,
    pub knowledge: Knowledge,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Grant {
    /// The complete database.
    All(Role),
    /// A role of the database, which permits only some records.
    Some(String),
}

impl Grant {
    /// A role of the database cannot have the name of a built-in one.
    pub fn parse(text: &str) -> Self {
        Role::from_str(text, false).map_or_else(|_| Self::Some(text.into()), Self::All)
    }
}

impl Rights {
    pub(super) fn check(&self) -> Result<()> {
        match &self.grant {
            Grant::Some(_) if self.knowledge != Knowledge::None => bail!(
                "the rule of a role decides about the notes. Leave --knowledge out, and write \
                 memories in the rule"
            ),
            Grant::All(Role::Read | Role::Backup) if self.knowledge == Knowledge::Add => {
                bail!("only a user with the role write can add notes. Use --knowledge use")
            }
            Grant::All(Role::Backup) if self.knowledge != Knowledge::None => {
                bail!("a user with the role backup cannot read notes with a request")
            }
            _ => Ok(()),
        }
    }
}
