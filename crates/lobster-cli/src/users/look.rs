//! A look at a role of the database, before a user gets it.

use std::path::Path;

use anyhow::{Result, bail};
use lobster_core::{Database, StoreError};

/// What a look into the database tells about a role.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Found {
    Works,
    Missing,
    /// This command cannot read the database, with the reason. A damaged file has another reason than
    /// one that a server has open.
    Unknown(String),
}

impl Found {
    /// What the person who adds a user with this role must know.
    pub(super) fn note(&self, role: &str) -> String {
        match self {
            Self::Works => {
                format!("The user can do something only while the database has the role '{role}'.")
            }
            Self::Missing => format!(
                "The database has no role '{role}'. The server refuses this user until the role \
                 exists: make it with lobster role."
            ),
            Self::Unknown(reason) => format!(
                "The role '{role}' was not checked, because {reason}. The server refuses this user \
                 until the role exists and works."
            ),
        }
    }
}

/// Looks for a role, and refuses one whose rule does not work. Without a look, the server still refuses
/// each client of such a role.
pub(super) fn look_for(db: &Path, role: &str) -> Result<Found> {
    if !db.try_exists()? {
        bail!("there is no database {}", db.display());
    }
    let view = match Database::open(db).and_then(|db| db.read()) {
        Ok(view) => view,
        Err(error) => return Ok(Found::Unknown(why_unread(&error))),
    };
    let catalog = view.catalog();
    if let Some(broken) = catalog.broken_roles().iter().find(|broken| broken.name == role) {
        bail!("does not work: {}. Correct it first: lobster role", broken.reason);
    }
    let is_there = catalog.roles.iter().any(|one| one.name == role);
    Ok(if is_there { Found::Works } else { Found::Missing })
}

/// Why this command cannot read the database.
fn why_unread(error: &lobster_core::Error) -> String {
    match error {
        lobster_core::Error::Store(StoreError::Locked) => {
            "another program has the database open".to_owned()
        }
        lobster_core::Error::Store(StoreError::Encrypted) => "the database is encrypted".to_owned(),
        error => format!("the database cannot be read: {error}. Look at it with lobster check"),
    }
}
