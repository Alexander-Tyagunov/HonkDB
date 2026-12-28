//! What a change of the schema does to the roles whose rules stay as they are.
//!
//! A new name can be the one that a rule needs, and then the clients of its role have their rights
//! back. The owner must learn this before the change is saved, so all programs ask this part.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

use super::SOMEBODY;
use crate::{Catalog, Collection, Field, Result, Role, Writer};

/// A role that works again after a change of the schema, or that stops working, although its rule is
/// the same. It is only for the owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleChange {
    /// The name of the role.
    pub name: String,
    /// `true` when the role did not work before and works after the change, and `false` for the
    /// opposite.
    pub works: bool,
    /// The collections that its clients can read after the change. A condition can permit only some
    /// records of them.
    pub reads: Vec<String>,
    /// The ones of these that its clients can also write.
    pub writes: Vec<String>,
}

impl fmt::Display for RoleChange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.works {
            return write!(f, "the role '{}' stops working", self.name);
        }
        let list = |names: &[String]| match names {
            [] => "nothing".to_owned(),
            names => names.join(", "),
        };
        let (reads, writes) = (list(&self.reads), list(&self.writes));
        write!(f, "the role '{}' works again. ", self.name)?;
        write!(f, "It can read: {reads}. It can write: {writes}")
    }
}

impl Catalog {
    /// The roles that work again or stop working when this schema becomes `after`. A role with a new
    /// rule is not in the list, because its rule is what the owner wants now.
    ///
    /// The schema of a client with a role has no roles, so then the list is empty.
    pub fn roles_changed(&self, after: &Self) -> Vec<RoleChange> {
        let kept = after.roles.iter().filter(|role| self.roles.contains(role));
        let changed = kept.filter(|role| self.role_works(role) != after.role_works(role));
        changed.map(|role| after.role_change(role)).collect()
    }

    fn role_change(&self, role: &Role) -> RoleChange {
        let grants = self.granted(role, SOMEBODY);
        let works = grants.is_ok();
        let grants = grants.unwrap_or_default();
        let names = |must_write: bool| {
            let seen = self.collections.iter().filter(|collection| {
                let granted = grants.get(&collection.number);
                granted.is_some_and(|granted| !must_write || granted.write.is_some())
            });
            seen.map(|collection| collection.name.clone()).collect()
        };
        RoleChange { name: role.name.clone(), works, reads: names(false), writes: names(true) }
    }

    /// This schema with more fields in a collection, or with a new collection that has them. It is only
    /// for a question before a change, such as [`Catalog::roles_changed`]: it checks no names, and a
    /// field that is there stays as it is.
    #[must_use]
    pub fn with_fields(&self, collection: &str, fields: &[Field]) -> Self {
        let mut after = self.clone();
        let c = after.position(collection).unwrap_or_else(|_| {
            let number = after.collections.len() as u32;
            let name = collection.to_owned();
            after.collections.push(Collection { number, name, ..Collection::empty() });
            after.collections.len() - 1
        });
        let known = &mut after.collections[c];
        for field in fields {
            let is_there = known.fields.iter().any(|one| one.name == field.name)
                || known.computed.iter().any(|one| one.name == field.name);
            if !is_there {
                known.fields.push(field.clone());
            }
        }
        after
    }
}

impl Writer<'_> {
    /// The roles that work again with this change, although the owner did not write a new rule. A
    /// change after which a role stops working is not saved, so there is none of these.
    ///
    /// Only the owner may see them. For all others, the list is empty.
    pub fn roles_changed(&self) -> Result<Vec<RoleChange>> {
        if !self.change.schema {
            return Ok(Vec::new());
        }
        let mut names = self.change.working_roles.clone();
        names.extend(self.working_since_check()?);
        // A later change of the same request can remove a role or its right.
        let roles = self.catalog.roles.iter().filter(|role| names.contains(&role.name));
        let mut changed = Vec::new();
        for role in roles {
            changed.push(self.in_time(|_| Ok(self.catalog.role_change(role)))?);
        }
        changed.retain(|role| role.works);
        Ok(changed)
    }

    /// Compares the next changes of the schema with the one of now.
    pub(crate) fn note_checked_schema(&mut self) -> Result<()> {
        self.check_content_schema()?;
        let names = self.working_since_check()?;
        self.change.working_roles.extend(names);
        self.checked_schema = Arc::new(self.catalog.clone());
        Ok(())
    }

    fn working_since_check(&self) -> Result<BTreeSet<String>> {
        let mut names = BTreeSet::new();
        if !self.is_owner() || self.change.limits.is_some() {
            return Ok(names);
        }
        let (before, now) = (&self.checked_schema, &self.catalog);
        for role in now.roles.iter().filter(|role| before.roles.contains(role)) {
            if !self.role_works(before, role)? && self.role_works(now, role)? {
                names.insert(role.name.clone());
            }
        }
        Ok(names)
    }
}
