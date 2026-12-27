//! One change of the users, the same from the command line and from `/v1/users`.

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use super::people::{forget, invite};
use super::*;

/// What an admin wants.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Order {
    /// Adds an app, or a person.
    Add {
        name: String,
        #[serde(default)]
        person: bool,
        /// A built-in role, or a role of the database.
        role: String,
        #[serde(default)]
        knowledge: Knowledge,
        /// It stops after this number of days. `null` is no end.
        #[serde(deserialize_with = "Option::deserialize")]
        days: Option<u16>,
        /// The name can be the one of a removed user.
        #[serde(default)]
        again: bool,
    },
    /// Changes the members that are there, and keeps the others.
    Change {
        name: String,
        role: Option<String>,
        knowledge: Option<Knowledge>,
        days: Option<u16>,
        #[serde(default)]
        no_end: bool,
        /// The user can publish live views.
        publish: Option<bool>,
    },
    /// Gives an app a new token. The old one stops.
    Token { name: String },
    /// Gives a person a one-time password for another computer.
    Invite {
        name: String,
        /// All computers of the person stop.
        #[serde(default)]
        end_others: bool,
    },
    /// Removes a computer of a person.
    Forget { name: String, computer: String },
    /// Removes a user. Nobody gets the name again by mistake.
    Remove { name: String },
}

/// What an order did.
#[derive(Debug, Default, Deserialize, Serialize)]
pub struct Done {
    /// The user now, or `None` when it is gone.
    pub user: Option<Shown>,
    /// The new token of an app. Nobody can read it again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    /// The new one-time password of a person.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
}

/// A user without its secrets, for a list.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Shown {
    pub name: String,
    pub person: bool,
    /// `read`, `write`, `admin` or `backup`, or null with a role of the database.
    pub role: Option<Role>,
    pub database_role: Option<String>,
    pub knowledge: Knowledge,
    pub publish: bool,
    /// Such as `2027-03-31`, or null without an end.
    pub last_day: Option<String>,
    /// The day of the last request, or of the newest key.
    pub used: Option<String>,
    pub computers: Vec<ShownComputer>,
    /// The end of a one-time password that nobody used yet.
    pub can_join_until: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct ShownComputer {
    pub name: String,
    pub used: Option<String>,
    /// Nobody used it for a long time, so it must join again.
    pub has_ended: bool,
}

impl Shown {
    fn new(user: &User) -> Self {
        let day = |day: i32| Date::from_days(day.into()).map(|day| day.to_string());
        let computers = user.keys.iter().filter_map(|key| {
            let name = key.computer.as_ref()?.name.clone();
            Some(ShownComputer { name, used: day(key.used), has_ended: !user.permits(key) })
        });
        let open = user.invitation.as_ref().filter(|invitation| invitation.is_open());
        Self {
            name: user.name.clone(),
            person: user.person,
            role: user.access,
            database_role: user.role.clone(),
            knowledge: user.knowledge,
            publish: user.publish,
            last_day: user.last_day.and_then(day),
            used: user.keys.iter().map(|key| key.used).max().and_then(day),
            computers: computers.collect(),
            can_join_until: open.and_then(Invitation::until).map(|until| until.to_string()),
        }
    }
}

/// All users, in the order of the file.
pub fn list(db: &Path) -> Result<Vec<Shown>> {
    Ok(load(&path(db))?.users.iter().map(Shown::new).collect())
}

impl Order {
    /// The name of the user.
    pub fn name(&self) -> &str {
        match self {
            Self::Add { name, .. }
            | Self::Change { name, .. }
            | Self::Token { name }
            | Self::Invite { name, .. }
            | Self::Forget { name, .. }
            | Self::Remove { name } => name,
        }
    }

    /// The role of the database that a user gets with it.
    pub fn database_role(&self) -> Option<String> {
        let (Self::Add { role, .. } | Self::Change { role: Some(role), .. }) = self else {
            return None;
        };
        match Grant::parse(role) {
            Grant::Some(role) => Some(role),
            Grant::All(_) => None,
        }
    }

    /// Changes the file of the users. A server uses the change from the next request.
    pub fn run(&self, db: &Path) -> Result<Done> {
        let mut done = Done::default();
        match self {
            Self::Add { name, person, role, knowledge, days, again } => {
                let rights = Rights { grant: Grant::parse(role), knowledge: *knowledge };
                let new = New { name, is_person: *person, rights, days: *days, again: *again };
                let secret = Some(add(db, new)?);
                if *person {
                    done.password = secret;
                } else {
                    done.token = secret;
                }
            }
            Self::Change { name, .. } => self.change(db, name)?,
            Self::Token { name } => done.token = Some(renew(db, name)?),
            Self::Invite { name, end_others } => {
                done.password = Some(invite(db, name, *end_others)?);
            }
            Self::Forget { name, computer } => forget(db, name, computer)?,
            Self::Remove { name } => {
                remove(db, name)?;
                return Ok(done);
            }
        }
        done.user = list(db)?.into_iter().find(|user| user.name.eq_ignore_ascii_case(self.name()));
        Ok(done)
    }

    /// Gives a user the rights that the order names, and keeps the others.
    fn change(&self, db: &Path, name: &str) -> Result<()> {
        let Self::Change { role, knowledge, days, no_end, publish, .. } = self else {
            return Ok(());
        };
        if role.is_none() && knowledge.is_none() && days.is_none() && !no_end && publish.is_none() {
            bail!("say what to change: the role, the knowledge, the days, no end, or publish");
        }
        if *no_end && days.is_some() {
            bail!("give a number of days or no end, and not both");
        }
        if let Some(role) = self.database_role() {
            look_for(db, &role)?;
        }
        change(db, |file| {
            let user = file.user(name)?;
            let mut rights = user.rights();
            if let Some(role) = role {
                rights.grant = Grant::parse(role);
                // The rule of a role decides, and a smaller role cannot keep a larger right.
                if rights.check().is_err() {
                    rights.knowledge = Knowledge::None;
                }
            }
            rights.knowledge = knowledge.unwrap_or(rights.knowledge);
            rights.check()?;
            user.set(rights);
            if *no_end {
                user.last_day = None;
            } else if let Some(days) = days {
                user.last_day = Some(today() + i32::from(*days));
            }
            if let Some(publish) = publish {
                if *publish && user.role.is_some() {
                    bail!(
                        "a user with a role of the database sees only some records. It cannot publish"
                    );
                }
                user.publish = *publish;
            }
            Ok(())
        })
    }
}
