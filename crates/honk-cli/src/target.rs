//! The database that a command changes: a file here, or a server.
//!
//! Both get the same JSON as `/v1/write`, and both give the same answer.

use std::ops::Range;
use std::path::Path;

use anyhow::{Context, Result, anyhow, ensure};
use honk_core::{Database, Error, Zone};
use serde::Deserialize;
use serde_json::{Value as Json, json};

use crate::changes::Changes;
use crate::remote::address::Address;
#[cfg(unix)]
use crate::remote::client::{Access, Client};
#[cfg(unix)]
use crate::remote::commands;
use crate::remote::{Place, RemoteArgs};
use crate::serve::rules;
use crate::values::Form;
use crate::{error_json, owner};

pub enum Target {
    File(Database),
    #[cfg(unix)]
    Remote(Box<Client>),
}

/// The database refused a request and saved nothing.
pub struct Refusal {
    /// The error in the form of the API.
    pub json: String,
    /// The part of the text of the person that is wrong.
    pub place: Option<Range<usize>>,
    pub error: anyhow::Error,
}

/// A trigger, a scheduled action or a role.
#[derive(Deserialize)]
pub struct Named {
    /// Only a trigger has one.
    pub collection: Option<String>,
    pub name: String,
    pub rule: String,
    /// The next run of a scheduled action.
    pub next: Option<String>,
    /// Why the last run failed, or why a role does not work.
    pub error: Option<String>,
}

/// The answer as JSON, or why there is none.
pub type Answered = std::result::Result<String, Refusal>;

impl Target {
    pub fn open(
        db: &Path,
        remote: &RemoteArgs,
        open: impl FnOnce(&Path) -> Result<Database>,
    ) -> Result<Self> {
        Self::open_for_rules(db, remote, false, open)
    }

    /// The same for a command that shows roles, triggers or scheduled actions. With `is_change`, it also
    /// opens the key for the signature.
    pub fn open_for_rules(
        db: &Path,
        remote: &RemoteArgs,
        is_change: bool,
        open: impl FnOnce(&Path) -> Result<Database>,
    ) -> Result<Self> {
        match remote.place_to_sign(db, is_change)? {
            Some(place) => Self::connect(place),
            None => Ok(Self::File(open(db)?)),
        }
    }

    #[cfg(unix)]
    fn connect(place: Place) -> Result<Self> {
        Ok(Self::Remote(Box::new(Client::new(Access::open(place)?)?)))
    }

    #[cfg(not(unix))]
    fn connect(_: Place) -> Result<Self> {
        anyhow::bail!("the address of a server works only on macOS and Linux");
    }

    /// The address of a server.
    pub fn address(&self) -> Option<&Address> {
        match self {
            Self::File(_) => None,
            #[cfg(unix)]
            Self::Remote(client) => Some(client.address()),
        }
    }

    /// The user of the key ring, for a server.
    pub fn login(&self) -> Option<&str> {
        match self {
            Self::File(_) => None,
            #[cfg(unix)]
            Self::Remote(client) => client.login(),
        }
    }

    /// Saves the body of a `/v1/write`, or only tries it when it has `dry_run`.
    pub fn save(&mut self, body: &Json, form: Form) -> Result<Answered> {
        match self {
            Self::File(db) => save_here(db, body, form),
            #[cfg(unix)]
            Self::Remote(client) => client.save(body),
        }
    }

    /// The time zone of the database.
    pub fn zone(&mut self) -> Result<Zone> {
        match self {
            Self::File(db) => Ok(db.read()?.catalog().zone()?),
            #[cfg(unix)]
            Self::Remote(client) => commands::zone(client),
        }
    }

    pub fn triggers(&mut self) -> Result<Vec<Named>> {
        named(match self {
            Self::File(db) => rules::triggers(db.read()?.catalog()),
            #[cfg(unix)]
            Self::Remote(client) => client.rules("triggers")?,
        })
    }

    pub fn schedules(&mut self) -> Result<Vec<Named>> {
        named(match self {
            Self::File(db) => rules::schedules(&db.read()?)?,
            #[cfg(unix)]
            Self::Remote(client) => client.rules("schedules")?,
        })
    }

    pub fn roles(&mut self) -> Result<Vec<Named>> {
        let list = match self {
            Self::File(db) => rules::roles(db.read()?.catalog()),
            #[cfg(unix)]
            Self::Remote(client) => client.rules("roles")?,
        };
        // Only an admin gets the list.
        ensure!(
            !list.is_null(),
            "this token cannot see the roles. Use a token with the role admin"
        );
        named(list)
    }

    /// Makes one change, and returns the answer. A server gives it in its own form.
    pub fn send(&mut self, change: &Json, is_dry: bool, form: Form) -> Result<Json> {
        let answer = self.save(&json!({ "changes": [change], "dry_run": is_dry }), form)?;
        Ok(serde_json::from_str(&answer.map_err(|refusal| refusal.error)?)?)
    }
}

fn named(list: Json) -> Result<Vec<Named>> {
    serde_json::from_value(list).context("the server gave a wrong list")
}

/// Saves changes in a file. It is open only here, so no other writer waits and there are no limits.
pub fn save_here(db: &Database, body: &Json, form: Form) -> Result<Answered> {
    let changes: Changes = serde_json::from_value(body.clone())?;
    match changes.without_limits().save_as(db, owner::author(), form) {
        Ok(answer) => Ok(Ok(answer)),
        Err(Error::Input(error)) => {
            let (json, place) = (error_json(&error), error.span.clone());
            Ok(Err(Refusal { json, place, error: anyhow!(error) }))
        }
        Err(error) => Err(error.into()),
    }
}
