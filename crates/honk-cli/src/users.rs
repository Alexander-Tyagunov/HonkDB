//! Users: the people and apps that can use a server.
//!
//! They are in the file `DB.users` and not in the database. Thus a backup has no users, and a restore
//! cannot bring back one that was removed. The file has no secret, only the SHA-256 of each key.
//!
//! A user has one access and nothing else: no groups, no sums and no exceptions. A missing or damaged
//! file refuses everybody.
//!
//! An app has one key, which is its token. A person has a key for each computer, and gets it with a
//! one-time password, see [`people`].

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use honk_core::{Access, Date, NoteRight, Sight};
use honk_views::files::{read, replace_beside};
use serde::{Deserialize, Serialize};

use crate::token::{hash, hex, new_secret, random, with_suffix};

mod clients;
mod commands;
mod look;
pub mod orders;
pub mod people;
mod rights;
#[cfg(test)]
mod tests;

pub use clients::Users;
#[cfg(test)]
pub use commands::At;
pub use commands::{Command, run};
use look::look_for;
use people::Invitation;
pub use rights::{Grant, Knowledge, Rights, Role};

const FORMAT: u32 = 1;
const MAX_NAME: usize = 64;
/// The days until the token of an app ends, when nobody says another number.
const APP_DAYS: u16 = 90;

/// A computer that nobody used for this number of days must join again.
const COMPUTER_DAYS: i32 = 30;

/// A user in the file. It has `access` or `role`, and never both, so that a role of the database cannot
/// get the meaning of a built-in one.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct User {
    /// It is random, so nobody has it a second time.
    id: String,
    name: String,
    /// Without it, the user is an app.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    person: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    access: Option<Role>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    role: Option<String>,
    #[serde(default)]
    knowledge: Knowledge,
    /// The user can publish live views, which people without an account can read.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    publish: bool,
    /// The last day, in UTC and as days after 1970-01-01.
    last_day: Option<i32>,
    keys: Vec<Key>,
    /// The one-time password of a person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    invitation: Option<Invitation>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Key {
    sha256: String,
    /// The day of the last request, or the day when somebody made the key.
    used: i32,
    /// Only a key of a person has these two.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    computer: Option<Computer>,
}

/// A computer of a person.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Computer {
    name: String,
    /// The public key that checks the signatures of the person, see [`crate::serve::confirm`].
    confirm: String,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct UserFile {
    format: u32,
    users: Vec<User>,
    /// The names of removed users. A role compares records with the name, so another person with the
    /// same name would get the records of the earlier one.
    removed: Vec<String>,
}

impl User {
    fn set(&mut self, rights: Rights) {
        (self.access, self.role) = match rights.grant {
            Grant::All(access) => (Some(access), None),
            Grant::Some(role) => (None, Some(role)),
        };
        self.knowledge = rights.knowledge;
        self.publish &= self.access.is_some();
    }

    fn rights(&self) -> Rights {
        let role = || Grant::Some(self.role.clone().unwrap_or_default());
        let grant = self.access.map_or_else(role, Grant::All);
        Rights { grant, knowledge: self.knowledge }
    }

    fn is_named(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name)
    }

    fn has_ended(&self) -> bool {
        self.last_day.is_some_and(|day| today() > day)
    }

    #[cfg(unix)]
    fn can_publish(&self) -> bool {
        self.role.is_none() && (self.publish || self.access == Some(Role::Admin))
    }

    /// Says if a key of this user works today.
    fn permits(&self, key: &Key) -> bool {
        !self.has_ended() && (!self.person || today() - key.used <= COMPUTER_DAYS)
    }
}

impl Key {
    fn of_app(secret: &str) -> Self {
        Self { sha256: hash(secret), used: today(), computer: None }
    }
}

impl UserFile {
    /// Refuses a file that somebody changed by hand and that has two meanings.
    fn check(self, path: &Path) -> Result<Self> {
        let wrong = |what: &str| bail!("{} has a wrong content: {what}", path.display());
        if self.format > FORMAT {
            return wrong("it is from a newer version");
        }
        let (mut ids, mut names) = (HashSet::new(), HashSet::new());
        for user in &self.users {
            if user.access.is_some() == user.role.is_some() {
                return wrong("a user needs an access or a role, and not both");
            }
            if !ids.insert(&user.id) || !names.insert(user.name.to_ascii_lowercase()) {
                return wrong("a user is there two times");
            }
            let is_app = |key: &Key| key.computer.is_none();
            if user.keys.iter().any(|key| is_app(key) == user.person)
                || user.invitation.is_some() && !user.person
            {
                return wrong("a key of an app and one of a person are mixed");
            }
        }
        let mut seen = HashSet::new();
        if self.users.iter().flat_map(|user| &user.keys).any(|key| !seen.insert(&key.sha256)) {
            return wrong("a key is there two times");
        }
        Ok(self)
    }

    /// A person who can manage the users for ever: with a computer, or with a way to join.
    fn has_admin(&self) -> bool {
        self.users.iter().any(|user| {
            let can_join = || user.invitation.as_ref().is_some_and(Invitation::is_open);
            user.person
                && user.access == Some(Role::Admin)
                && user.last_day.is_none()
                && (!user.keys.is_empty() || can_join())
        })
    }

    /// The rules for all users after each change.
    fn check_change(&self, had_admin: bool) -> Result<()> {
        let is_endless = |user: &&User| {
            !user.person && user.access == Some(Role::Admin) && user.last_day.is_none()
        };
        if let Some(user) = self.users.iter().find(is_endless) {
            bail!("the token of an admin needs an end. Use --days for '{}'", user.name);
        }
        if had_admin && !self.has_admin() {
            bail!(
                "this is the last person who is an admin without an end. Add another one first, with \
                 honk user add --person --role admin"
            );
        }
        Ok(())
    }

    /// Refuses a name that a user has or had.
    fn take_name(&mut self, name: &str, again: bool) -> Result<()> {
        check_name(name)?;
        if self.users.iter().any(|user| user.is_named(name)) {
            bail!("there is a user '{name}' already");
        }
        let was_there = |old: &String| old.eq_ignore_ascii_case(name);
        if self.removed.iter().any(was_there) && !again {
            bail!(
                "there was a user '{name}'. A role can give the new one the records of the earlier \
                 one. Use another name, or --again when this is right"
            );
        }
        self.removed.retain(|old| !was_there(old));
        Ok(())
    }

    fn user(&mut self, name: &str) -> Result<&mut User> {
        let found = self.users.iter_mut().find(|user| user.is_named(name));
        found.with_context(|| format!("there is no user '{name}'"))
    }
}

/// A user behind one valid key, with the rights at this moment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signed {
    pub id: String,
    pub name: String,
    pub role: Role,
    /// A role of the database, which permits only some records. Then `role` is `write`.
    pub only: Option<String>,
    pub last_day: Option<i32>,
    knowledge: Knowledge,
    publish: bool,
    /// The hash of the key.
    sha256: String,
    /// The public key of the computer of a person. An app has none.
    pub confirm: Option<String>,
}

impl Signed {
    fn new(user: &User, key: &Key) -> Self {
        Self {
            id: user.id.clone(),
            name: user.name.clone(),
            role: user.access.unwrap_or(Role::Write),
            only: user.role.clone(),
            last_day: user.last_day,
            knowledge: user.knowledge,
            publish: user.publish,
            sha256: key.sha256.clone(),
            confirm: key.computer.as_ref().map(|computer| computer.confirm.clone()),
        }
    }

    #[cfg(test)]
    pub fn for_test(id: &str) -> Self {
        Self {
            id: id.into(),
            name: "a".into(),
            role: Role::Write,
            only: None,
            last_day: None,
            knowledge: Knowledge::None,
            publish: false,
            sha256: String::new(),
            confirm: None,
        }
    }

    /// What this user can see.
    pub fn sight(&self) -> Sight {
        let user = self.name.clone();
        let access = self.only.clone().map(|role| Access { role, user });
        let notes = match self.knowledge {
            _ if self.role == Role::Admin => NoteRight::Write,
            Knowledge::None => NoteRight::None,
            Knowledge::Use => NoteRight::Read,
            Knowledge::Add => NoteRight::Write,
        };
        Sight { access, notes }
    }

    /// Whether this user can show numbers of the database to people without an account.
    #[cfg(unix)]
    pub fn can_publish(&self) -> bool {
        self.only.is_none() && (self.publish || self.role == Role::Admin)
    }
}

fn today() -> i32 {
    Date::today().days()
}

fn path(db: &Path) -> PathBuf {
    with_suffix(db, ".users")
}

fn load(path: &Path) -> Result<UserFile> {
    read::<UserFile>(path)?.check(path)
}

/// Changes the file in one step. With another owner of the database, for example after a command of root,
/// the file belongs to this owner, so the server can still read it.
fn change(db: &Path, change: impl FnOnce(&mut UserFile) -> Result<()>) -> Result<()> {
    let path = path(db);
    replace_beside(db, &path, load, |file| {
        file.format = FORMAT;
        let had_admin = file.has_admin();
        change(file)?;
        file.check_change(had_admin)
    })
}

/// A name is in the log of the server, and in the result of `me()`.
pub fn check_name(name: &str) -> Result<()> {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "-_.@+".contains(c);
    if name.is_empty() || name.len() > MAX_NAME || !name.chars().all(is_plain) {
        bail!("a name has 1 to {MAX_NAME} of the characters a-z, A-Z, 0-9 and -_.@+");
    }
    Ok(())
}

/// A user that does not exist yet.
pub struct New<'n> {
    pub name: &'n str,
    /// A person gets a one-time password, and an app a token.
    pub is_person: bool,
    pub rights: Rights,
    /// It stops after this number of days.
    pub days: Option<u16>,
    /// The name can be the one of a removed user.
    pub again: bool,
}

/// Adds a user, and returns its token or its one-time password. Only the hash stays in the file.
pub fn add(db: &Path, new: New<'_>) -> Result<String> {
    let New { name, is_person, rights, days, again } = new;
    check_name(name)?;
    rights.check()?;
    if !db.try_exists()? {
        bail!("there is no database {}", db.display());
    }
    if let Grant::Some(role) = &rights.grant {
        look_for(db, role)?;
    }
    let (secret, keys, invitation) = if is_person {
        let (password, invitation) = Invitation::new()?;
        (password, Vec::new(), Some(invitation))
    } else {
        let secret = new_secret()?;
        let key = Key::of_app(&secret);
        (secret, vec![key], None)
    };
    let mut user = User {
        id: hex(&random::<16>()?),
        name: name.into(),
        person: is_person,
        access: None,
        role: None,
        knowledge: Knowledge::None,
        publish: false,
        last_day: days.map(|days| today() + i32::from(days)),
        keys,
        invitation,
    };
    user.set(rights);
    change(db, |file| {
        file.take_name(name, again)?;
        file.users.push(user);
        Ok(())
    })?;
    Ok(secret)
}

/// An app without a right to the notes.
#[cfg(test)]
pub fn add_app(
    db: &Path,
    name: &str,
    role: Role,
    only: Option<&str>,
    days: Option<u16>,
) -> Result<String> {
    let grant = only.map_or(Grant::All(role), |role| Grant::Some(role.into()));
    let rights = Rights { grant, knowledge: Knowledge::None };
    add(db, New { name, is_person: false, rights, days, again: false })
}

/// A person who is an admin, with a computer that has these keys.
#[cfg(test)]
pub fn add_admin(db: &Path, name: &str, keys: &crate::ring::keys::Keys) -> Result<()> {
    let rights = Rights { grant: Grant::All(Role::Admin), knowledge: Knowledge::None };
    let password = add(db, New { name, is_person: true, rights, days: Some(1), again: false })?;
    match people::join(db, &keys.joining(&password, None, "laptop")?)? {
        people::Joined::Yes { .. } => Ok(()),
        other => bail!("{other:?}"),
    }
}

/// Gives an app a new token. The old one stops with the next request.
pub fn renew(db: &Path, name: &str) -> Result<String> {
    let secret = new_secret()?;
    change(db, |file| {
        let user = file.user(name)?;
        if user.person {
            bail!("'{name}' is a person and has no token. Use honk user invite");
        }
        user.keys = vec![Key::of_app(&secret)];
        Ok(())
    })?;
    Ok(secret)
}

/// Adds a second key to the user of `old`. Both work until [`keep_only`], so a program that stops in the
/// middle locks nobody out.
pub fn add_next(db: &Path, name: &str, old: &str, new: &str) -> Result<()> {
    let old = hash(old);
    change(db, |file| {
        let user = file.user(name).ok();
        let user = user.filter(|user| user.keys.iter().any(|key| key.sha256 == old));
        let user = user.context("the token is gone")?;
        user.keys.push(Key::of_app(new));
        Ok(())
    })
}

/// Tells if a user has more keys than this one.
pub fn has_others(db: &Path, name: &str, secret: &str) -> Result<bool> {
    let secret = hash(secret);
    let users = load(&path(db))?.users;
    let own = users.iter().filter(|user| user.is_named(name));
    Ok(own.flat_map(|user| &user.keys).any(|key| key.sha256 != secret))
}

/// Removes all other keys of a user.
pub fn keep_only(db: &Path, name: &str, secret: &str) -> Result<()> {
    let secret = hash(secret);
    change(db, |file| {
        file.user(name)?.keys.retain(|key| key.sha256 == secret);
        Ok(())
    })
}

/// Removes a user. A server refuses it from the next request. The name stays reserved.
pub fn remove(db: &Path, name: &str) -> Result<()> {
    if !remove_if_there(db, name)? {
        bail!("there is no user '{name}'");
    }
    Ok(())
}

/// Removes a user, or returns `false` when there is none.
pub fn remove_if_there(db: &Path, name: &str) -> Result<bool> {
    let mut is_there = false;
    change(db, |file| {
        let place = file.users.iter().position(|user| user.is_named(name));
        if let Some(place) = place {
            file.removed.push(file.users.remove(place).name);
            is_there = true;
        }
        Ok(())
    })?;
    Ok(is_there)
}

/// Gives a user other rights. It has them from the next request.
#[cfg(any(unix, test))]
pub fn set_rights(db: &Path, name: &str, rights: Rights) -> Result<()> {
    rights.check()?;
    change(db, |file| {
        file.user(name)?.set(rights);
        Ok(())
    })
}

/// The names of the users that have a role of the database.
pub fn with_role(db: &Path, role: &str) -> Result<Vec<String>> {
    let users = load(&path(db))?.users.into_iter();
    Ok(users.filter(|user| user.role.as_deref() == Some(role)).map(|user| user.name).collect())
}

/// Refuses to remove a role of the database that a user has. Another role with the same name would give
/// this user its records.
pub fn check_unused(db: &Path, role: &str) -> Result<()> {
    let names = with_role(db, role)?;
    if names.is_empty() {
        return Ok(());
    }
    bail!(
        "these users have the role '{role}': {}. Remove them or give them another role first, with \
         honk user",
        names.join(", ")
    )
}
