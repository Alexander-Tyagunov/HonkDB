//! Roles: which collections and records a client can read and write.
//!
//! A role is one line of text in the schema. [`Snapshot`] and [`Writer`] follow it themselves, so a
//! server cannot forget it. For a client with a role, a collection without a line does not exist,
//! and neither does a record that the condition refuses.

mod changes;

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use honk_store::Feature;
use serde::{Deserialize, Serialize};

use crate::catalog::validate_name;
use crate::error::{ErrorCode, InputError};
use crate::pattern_rules::Held;
use crate::query::{Deadline, Formula, count_patterns, grants};
use crate::record::Reader;
use crate::triggers::MAX_RULE;
use crate::writer::{Writer, no_record};
use crate::{Catalog, Choices, Collection, Result, Snapshot, Type, Value};

pub use changes::RoleChange;

/// The most roles of a database.
const MAX_ROLES: usize = 100;
/// The roles of a server for a complete database have these names.
const RESERVED: [&str; 4] = ["read", "write", "admin", "backup"];
/// The result of `me()` in a rule that no client uses at this moment.
const SOMEBODY: &str = "me";

/// What a group of clients can read and write.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Role {
    /// The name, for example `sales`.
    pub name: String,
    /// For example `read customers, orders; write orders where owner = me()`. Who can write a
    /// record can also read it.
    pub rule: String,
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "role {}: {}", self.name, self.rule)
    }
}

/// A role whose rule does not work with the schema, see [`Catalog::broken_roles`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrokenRole {
    /// The name of the role.
    pub name: String,
    /// The name of the role and why its rule does not work.
    pub reason: String,
}

/// A client with a role.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Access {
    /// The name of the role.
    pub role: String,
    /// The name of the person or the program, which is the result of `me()` in the rule.
    pub user: String,
}

/// What a client of a server can see. The rights for the notes of the memory are separate, because
/// they are knowledge for agents: a client that can read all records does not get them with that.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sight {
    /// The role that limits the client to some collections and records.
    pub access: Option<Access>,
    /// For a client with a role, its rule decides, and not this value.
    pub notes: NoteRight,
}

/// What a client that sees all collections can do with the notes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum NoteRight {
    /// It must not learn anything about them.
    None,
    /// It can find and read notes.
    Read,
    /// It can also save and delete notes.
    #[default]
    Write,
}

impl Sight {
    /// The owner sees everything.
    pub const ALL: Self = Self { access: None, notes: NoteRight::Write };

    /// The right that the engine looks at beside the rule of a role.
    fn own_notes(&self) -> NoteRight {
        if self.access.is_some() { NoteRight::Write } else { self.notes }
    }
}

impl crate::Database {
    /// Takes a snapshot that shows only what the client can see.
    pub fn read_for(&self, sight: &Sight) -> Result<Snapshot> {
        let mut snapshot = self.read_as(sight.access.as_ref())?;
        snapshot.limit_notes(sight.own_notes());
        Ok(snapshot)
    }
}

/// What a client can do, with the types checked.
#[derive(Debug)]
pub(crate) struct Limits {
    pub(crate) role: String,
    rule: String,
    /// The schema that the client can see.
    pub(crate) catalog: Arc<Catalog>,
    /// The memory, when the role can read it. It is not in the schema of the client, because its notes
    /// can name what the role hides. Only the operations of the memory leave these out.
    pub(crate) memory: Option<Collection>,
    /// By the number of the collection. Another collection can have its name later.
    grants: BTreeMap<u32, Granted>,
}

#[derive(Debug, Default)]
struct Granted {
    /// The records to read, or `None` for all of them.
    read: Option<Formula>,
    /// The records to write. The outer `None` is for no record.
    write: Option<Option<Formula>>,
}

impl Limits {
    /// The condition for the records that the client can read.
    pub(crate) fn condition(&self, collection: &Collection) -> Option<&Formula> {
        self.grants.get(&collection.number).and_then(|granted| granted.read.as_ref())
    }

    /// Returns `true` when the client can read all records of a collection.
    pub(crate) fn shows_all(&self, of: &Collection) -> bool {
        self.grants.get(&of.number).is_some_and(|granted| granted.read.is_none())
    }

    /// Returns `true` when the client can write all records of a collection.
    pub(crate) fn writes_all(&self, of: &Collection) -> bool {
        self.grants.get(&of.number).is_some_and(|granted| matches!(granted.write, Some(None)))
    }

    /// Returns `true` when the client can read this record of a collection.
    pub(crate) fn shows(
        &self,
        of: &Collection,
        id: u64,
        bytes: &[u8],
        end: Deadline,
    ) -> Result<bool> {
        let Some(granted) = self.grants.get(&of.number) else { return Ok(false) };
        let Some(condition) = &granted.read else { return Ok(true) };
        let mut reader = Reader::new(bytes, 0);
        let values = of.fields.iter().map(|field| Choices::decode(reader.value()?, &field.ty));
        condition.is_true(id, &values.collect::<Result<Vec<_>>>()?, end)
    }

    fn can_write(&self, name: &str) -> std::result::Result<(), InputError> {
        if self.can_write_number(self.catalog.collection(name)?.number) {
            return Ok(());
        }
        Err(InputError::new(format!("the role '{}' cannot write {name}", self.role))
            .code(ErrorCode::NotAllowed))
    }

    /// The same for the memory, which has no name for this client.
    pub(crate) fn can_write_notes(&self) -> std::result::Result<(), InputError> {
        if self.memory.as_ref().is_some_and(|memory| self.can_write_number(memory.number)) {
            return Ok(());
        }
        Err(InputError::new(format!("the role '{}' cannot write notes", self.role))
            .code(ErrorCode::NotAllowed))
    }

    /// Returns `true` when the client can write to at least some records of the collection.
    pub(crate) fn can_write_number(&self, number: u32) -> bool {
        self.grants.get(&number).is_some_and(|granted| granted.write.is_some())
    }

    /// Returns `true` when the client can write a record with these values.
    fn permits(
        &self,
        of: &Collection,
        id: u64,
        values: &[Value<'_>],
        end: Deadline,
    ) -> Result<bool> {
        match self.grants.get(&of.number).and_then(|granted| granted.write.as_ref()) {
            None => Ok(false),
            Some(None) => Ok(true),
            Some(Some(condition)) => condition.is_true(id, values, end),
        }
    }
}

impl Catalog {
    /// The names of the roles that can read records of a collection, and of the ones that can write
    /// them. Who can write a record can also read it. A role can use all fields of a record. A role
    /// that does not work reads nothing.
    pub fn roles_of(
        &self,
        collection: &str,
    ) -> std::result::Result<(Vec<String>, Vec<String>), InputError> {
        let number = self.collection(collection)?.number;
        let (mut readers, mut writers) = (Vec::new(), Vec::new());
        for role in &self.roles {
            let Ok(grants) = self.granted(role, SOMEBODY) else { continue };
            let Some(granted) = grants.get(&number) else { continue };
            readers.push(role.name.clone());
            if granted.write.is_some() {
                writers.push(role.name.clone());
            }
        }
        Ok((readers, writers))
    }

    /// The roles whose rule does not work with this schema. Their clients can do nothing until the
    /// owner corrects or removes the role. It is only for the owner. For a client with a role, the
    /// list is always empty.
    pub fn broken_roles(&self) -> Vec<BrokenRole> {
        let broken = self.roles.iter().filter_map(|role| {
            let error = self.check_role(role).err()?;
            Some(BrokenRole { name: role.name.clone(), reason: error.message })
        });
        broken.collect()
    }

    /// Returns `true` when the rule of the role works with this schema.
    pub(crate) fn role_works(&self, role: &Role) -> bool {
        self.check_role(role).is_ok()
    }

    /// Checks all names and types in the rule of a role. The error is only for the owner.
    pub(crate) fn check_role(&self, role: &Role) -> std::result::Result<(), InputError> {
        self.granted(role, SOMEBODY).map(drop)
    }

    /// Checks the roles and all names and types in their rules.
    pub(crate) fn check_roles(&self) -> std::result::Result<(), InputError> {
        self.check_role_names()?;
        self.roles.iter().try_for_each(|role| self.check_role(role))
    }

    /// Checks the form of the roles, but not what their rules say. A file opens with a rule that does
    /// not work, and [`Catalog::limits`] stops the clients of this role.
    pub(crate) fn check_role_names(&self) -> std::result::Result<(), InputError> {
        if self.roles.len() > MAX_ROLES {
            return Err(InputError::new(format!("a database can have at most {MAX_ROLES} roles")));
        }
        for (i, role) in self.roles.iter().enumerate() {
            validate_name(&role.name)?;
            if RESERVED.contains(&role.name.as_str()) {
                let error = format!("'{}' is a role for the complete database", role.name);
                return Err(InputError::new(error).hint("use another name"));
            }
            if self.roles[..i].iter().any(|other| other.name == role.name) {
                return Err(role.wrong(InputError::new("another one has the same name")));
            }
            if role.rule.len() > MAX_RULE || role.rule.chars().any(char::is_control) {
                let hint = format!("use one line with at most {MAX_RULE} bytes");
                return Err(role.wrong(InputError::new("the text is wrong").hint(hint)));
            }
        }
        Ok(())
    }

    /// What the rule of a role permits to a person. Its errors have names from the schema, so they are
    /// only for the owner.
    fn granted(
        &self,
        role: &Role,
        user: &str,
    ) -> std::result::Result<BTreeMap<u32, Granted>, InputError> {
        let mut found: BTreeMap<u32, [Option<Option<Formula>>; 2]> = BTreeMap::new();
        for grant in grants(&role.rule).map_err(|error| role.wrong(error))? {
            for name in &grant.names {
                let collection = self.collection(&name.text).map_err(|error| role.wrong(error))?;
                let condition = grant.condition.as_ref();
                let condition = condition
                    .map(|condition| Formula::of_role(self, collection, condition, user))
                    .transpose()
                    .map_err(|error| role.wrong(error))?;
                let place =
                    &mut found.entry(collection.number).or_default()[usize::from(grant.can_write)];
                if place.replace(condition).is_some() {
                    let word = if grant.can_write { "write" } else { "read" };
                    let error = format!("it has '{word} {}' two times", name.text);
                    let hint = "join the conditions with or";
                    return Err(role.wrong(InputError::new(error).hint(hint)));
                }
            }
        }
        let grants = found
            .into_iter()
            .map(|(number, [read, write])| {
                let read = match (read, &write) {
                    (Some(Some(read)), Some(Some(write))) => Some(read.or(write)),
                    (Some(None), _) | (_, Some(None)) | (None, None) => None,
                    (Some(read), None) => read,
                    (None, Some(Some(write))) => Some(write.clone()),
                };
                (number, Granted { read, write })
            })
            .collect();
        Ok(grants)
    }

    /// Fails when a client with this role can do nothing: the role is gone, or it does not work. It
    /// does not copy the schema, so a server can call it for each request.
    pub fn check_access(&self, access: &Access) -> std::result::Result<(), InputError> {
        self.rights(access).map(drop)
    }

    /// What a client with a role can do.
    pub(crate) fn limits(&self, access: &Access) -> std::result::Result<Limits, InputError> {
        let (role, grants) = self.rights(access)?;
        // Triggers, scheduled actions and roles name other collections and what is in them.
        let is_seen = |c: &&Collection| grants.contains_key(&c.number);
        // The old names can be of collections that the client cannot see.
        let without =
            |c: &Collection| Collection { triggers: Vec::new(), retired: None, ..c.clone() };
        let memory = self.memory().filter(is_seen).map(without);
        let seen = self.collections.iter().filter(|c| is_seen(c) && !c.memory);
        let collections = seen.map(without).collect();
        let catalog = Catalog {
            collections,
            history: None,
            schedules: Vec::new(),
            roles: Vec::new(),
            retired: None,
            ..self.clone()
        };
        let Role { name, rule } = role.clone();
        Ok(Limits { role: name, rule, catalog: Arc::new(catalog), memory, grants })
    }

    /// The role of a client and its rights. This is the only way to them, so a role that does not work
    /// can never look like no role or like a role without a condition.
    fn rights(
        &self,
        access: &Access,
    ) -> std::result::Result<(&Role, BTreeMap<u32, Granted>), InputError> {
        // A role that is gone and one that does not work give the same answer. The reason has names that
        // the client must not see, and which of the two it is tells what the owner did.
        let role = self.roles.iter().find(|role| role.name == access.role);
        let role = role.ok_or_else(no_rights)?;
        let grants = self.granted(role, &access.user).map_err(|_| no_rights())?;
        Ok((role, grants))
    }
}

/// The only answer to a client whose role is gone or does not work.
fn no_rights() -> InputError {
    InputError::new("the role of this client does not work")
        .code(ErrorCode::NotAllowed)
        .hint("the owner of the database can see why with honk check and honk role")
}

impl Role {
    fn wrong(&self, error: InputError) -> InputError {
        error.in_rule(format!("the role '{}'", self.name))
    }
}

impl Snapshot {
    /// Returns `false` when the client can read only some records of a collection. It cannot know
    /// how many there are.
    pub fn sees_all(&self, collection: &Collection) -> bool {
        self.limits.as_ref().is_none_or(|limits| limits.condition(collection).is_none())
    }

    /// Returns `true` when the client can write to records of this collection.
    pub fn can_write_to(&self, collection: &Collection) -> bool {
        let limits = self.limits.as_ref();
        limits.is_none_or(|limits| limits.can_write(&collection.name).is_ok())
    }

    /// Returns `true` when the client can write to at least one collection.
    pub fn can_write(&self) -> bool {
        self.limits.as_ref().is_none_or(|limits| {
            let memory = limits.memory.as_ref().map(|memory| memory.number);
            let mut grants = limits.grants.iter();
            grants.any(|(number, granted)| granted.write.is_some() && Some(*number) != memory)
        })
    }

    /// The rule of the role of the client, or `None` for a client without a role. It is not for the
    /// client: it can name things that the client cannot see.
    pub fn role_rule(&self) -> Option<&str> {
        self.limits.as_ref().map(|limits| limits.rule.as_str())
    }
}

/// A link that a client with a role wrote: the collection, the record, the field, the target, and if it
/// is one of `own_links`.
pub(crate) type WrittenLink = (usize, u64, usize, u64, bool);

impl Writer<'_> {
    /// Replaces all roles. A client with a role that is gone can do nothing. A new or changed rule must
    /// work. Another one that does not work can stay, so the owner can correct one after the other.
    pub fn set_roles(&mut self, roles: Vec<Role>) -> Result<()> {
        let new = Catalog { roles, ..self.catalog.clone() };
        new.check_role_names()?;
        new.check_patterns()?;
        for role in new.roles.iter().filter(|role| !self.catalog.roles.contains(role)) {
            self.in_time(|_| Ok(new.check_role(role)?))?;
        }
        if new.roles == self.catalog.roles {
            return Ok(());
        }
        if !new.roles.is_empty() {
            // Older programs would show all records.
            self.txn.use_feature(Feature::Roles)?;
        }
        self.catalog = new;
        self.change_schema();
        Ok(())
    }

    /// Permits only what the role permits, until the end of this change. Triggers have the rights of
    /// the database.
    pub fn limit_to(&mut self, access: &Access) -> Result<()> {
        self.change.held = Held::default();
        let role = self.catalog.roles.iter().find(|role| role.name == access.role);
        let patterns = role.map_or(0, |role| count_patterns(&role.rule));
        self.change.held = self.hold_patterns(patterns)?;
        self.change.limits = Some(Arc::new(self.catalog.limits(access)?));
        Ok(())
    }

    /// Permits only what the client can see and do, until the end of this change.
    pub fn limit_for(&mut self, sight: &Sight) -> Result<()> {
        if let Some(access) = &sight.access {
            self.limit_to(access)?;
        }
        self.catalog.notes = sight.own_notes();
        Ok(())
    }

    /// The limits of the client, or `None` for a write of a trigger.
    fn limits_now(&self) -> Option<Arc<Limits>> {
        self.change.limits.clone().filter(|_| !self.change.triggers.is_running())
    }

    /// An id is an open number for all clients: the highest one would stop each later insert, and a
    /// used one tells about a hidden record.
    pub(crate) fn refuse_id(&self) -> Result<()> {
        if self.limits_now().is_none() {
            return Ok(());
        }
        let error = InputError::new("a client with a role cannot choose the id of a new record")
            .code(ErrorCode::NotAllowed);
        Err(error.hint("leave the id out: the answer has it").into())
    }

    /// Finds a collection that the client can write.
    pub(crate) fn writable(&self, name: &str) -> Result<usize> {
        // An operation of the memory looked at the right already.
        if let Some(limits) = self.limits_now().filter(|_| !self.change.writes_note) {
            limits.can_write(name)?;
        }
        Ok(self.catalog.position(name)?)
    }

    /// Fails when the client cannot change the record with these values.
    pub(crate) fn check_old(&self, c: usize, id: u64, old: &[Value<'_>]) -> Result<()> {
        let Some(limits) = self.limits_now() else { return Ok(()) };
        let collection = &self.catalog.collections[c];
        if self.is_added(c, id) {
            return Err(no_record(&collection.name, id).into());
        }
        if let Some(condition) = limits.condition(collection)
            && !self.in_time(|end| condition.is_true(id, old, end))?
        {
            return Err(no_record(&collection.name, id).into());
        }
        self.check_write(&limits, c, id, old)
    }

    /// Fails when the client cannot write these values.
    pub(crate) fn check_new(
        &mut self,
        c: usize,
        id: u64,
        old: Option<&[Value<'_>]>,
        new: &[Value<'_>],
    ) -> Result<()> {
        let Some(limits) = self.limits_now() else { return Ok(()) };
        self.check_write(&limits, c, id, new)?;
        let collection = &self.catalog.collections[c];
        let defaults = collection.defaults(self.catalog.zone()?)?;
        for (f, (field, value)) in collection.fields.iter().zip(new).enumerate() {
            let (Type::Link(target), Value::Int(to)) = (&field.ty, value) else { continue };
            // A default can link to a record that the client cannot see.
            if old.unwrap_or(&defaults)[f] == *value {
                continue;
            }
            if limits.catalog.collection(target).is_err() {
                let error = format!("the role '{}' cannot set '{}'", limits.role, field.name);
                let hint = format!("it is a link to {target}, which the role cannot read");
                return Err(InputError::new(error).code(ErrorCode::NotAllowed).hint(hint).into());
            }
            let is_own = self.change.own_links.contains(&f);
            self.change.links.push((c, id, f, *to as u64, is_own));
        }
        Ok(())
    }

    fn check_write(&self, limits: &Limits, c: usize, id: u64, values: &[Value<'_>]) -> Result<()> {
        let collection = &self.catalog.collections[c];
        if self.in_time(|end| limits.permits(collection, id, values, end))? {
            return Ok(());
        }
        let (role, name) = (&limits.role, &collection.name);
        let error = format!("the role '{role}' cannot write this record of {name}");
        Err(InputError::new(error)
            .code(ErrorCode::NotAllowed)
            .hint("honk describe shows the owner its rule")
            .into())
    }

    /// Refuses what only a client without a role can do.
    pub(crate) fn refuse_role(&self, what: &str) -> Result<()> {
        match self.change.limits {
            Some(_) => Err(InputError::new(format!("a client with a role cannot {what}"))
                .code(ErrorCode::NotAllowed)
                .into()),
            None => Ok(()),
        }
    }

    /// Returns `true` when a client with a role added this record in the same change. The client does
    /// not know its id yet. The next id tells how many records there are, so a client that guesses it
    /// must get the same answer as for a record that does not exist.
    pub(crate) fn is_added(&self, c: usize, id: u64) -> bool {
        self.change.limits.is_some()
            && self.change.added_from.get(&c).is_some_and(|first| id >= *first)
    }

    /// The name of a record for an error. It has no id that the client does not know.
    pub(crate) fn name_of(&self, c: usize, id: u64) -> String {
        let name = &self.catalog.collections[c].name;
        if self.is_added(c, id) {
            format!("a new record of {name}")
        } else {
            format!("{name} {id}")
        }
    }

    pub(crate) fn missing_link(&self, c: usize, from_id: u64, to: &str, id: u64) -> InputError {
        let from = self.name_of(c, from_id);
        let error = InputError::new(format!("{from} links to {to} {id}, which does not exist"));
        error.code(ErrorCode::BrokenLink).hint(if self.change.limits.is_some() {
            format!("add {to} first, and use the id from the answer")
        } else {
            format!("add {to} {id} in this transaction, or change {from}")
        })
    }

    /// Returns `true` when the client has a role that does not show this record.
    pub(crate) fn is_hidden(&self, c: usize, id: u64) -> Result<bool> {
        let Some(limits) = &self.change.limits else { return Ok(false) };
        let bytes = self.stored(c, id)?;
        let of = &self.catalog.collections[c];
        let shows = |bytes| self.in_time(|end| limits.shows(of, id, bytes, end));
        Ok(!bytes.as_deref().map(shows).transpose()?.unwrap_or(false))
    }

    /// Checks what a client with a role did in this change. A link to a record that it cannot see
    /// gives the same error as a link to one that does not exist.
    pub(crate) fn check_limits(&mut self) -> Result<()> {
        if self.change.limits.is_none() {
            return Ok(());
        }
        if self.change.schema {
            self.refuse_role("change the schema")?;
        }
        for (c, id, f, to, is_own) in std::mem::take(&mut self.change.links) {
            // Many links can go to one large record.
            self.check_work()?;
            let from = &self.catalog.collections[c];
            let Type::Link(target) = &from.fields[f].ty else { continue };
            let t = self.catalog.position(target)?;
            if (!is_own && self.is_added(t, to)) || self.is_hidden(t, to)? {
                let error = self.missing_link(c, id, target, to);
                return Err(error.link(self.broken_link(c, id, f, to)).into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
