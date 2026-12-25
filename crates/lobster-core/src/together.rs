//! Values that are unique only together, such as one budget for each customer and month.

use std::fmt;

use lobster_store::{Direction, Feature, MAX_KEY_LEN};
use serde::{Deserialize, Serialize};

use crate::catalog::MAX_FIELDS;
use crate::database::damaged_schema;
use crate::error::InputError;
use crate::record::Reader;
use crate::writer::Writer;
use crate::{Choices, Collection, Result, Value, keys};

/// The most groups of a collection. Each one has an index.
const MAX_GROUPS: usize = 20;
/// The most fields of a group.
const MAX_GROUP_FIELDS: usize = 8;

/// Fields whose values together are in at most one record.
///
/// A record with an empty field in the group does not conflict with another one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Together {
    /// The number in the name of the index. It is free again when the group is gone.
    pub(crate) number: usize,
    /// The names of the fields.
    pub fields: Vec<String>,
}

/// The text of a group in the schema: `unique (customer, month)`.
impl fmt::Display for Together {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unique ({})", self.fields.join(", "))
    }
}

impl Together {
    /// The position of its index. The indexes of single fields have the positions before it.
    pub(crate) fn slot(&self) -> usize {
        MAX_FIELDS + self.number
    }

    /// The index key of a record, or `None` when one of the fields is empty.
    pub(crate) fn key(
        &self,
        collection: &Collection,
        values: &[Value<'_>],
        id: u64,
    ) -> Result<Option<Vec<u8>>> {
        let mut key = Vec::new();
        for name in &self.fields {
            let value = &values[collection.field(name)?];
            if value.is_null() {
                return Ok(None);
            }
            keys::encode(value, &mut key);
        }
        key.extend_from_slice(&keys::record(id));
        if key.len() > MAX_KEY_LEN {
            let names = self.fields.join("', '");
            return Err(InputError::new(format!("the texts in '{names}' are too long together"))
                .hint("fields that are unique have a maximum of approximately 980 bytes")
                .into());
        }
        Ok(Some(key))
    }
}

fn check_groups(count: usize) -> std::result::Result<(), InputError> {
    if count > MAX_GROUPS {
        let error = format!("a collection can have at most {MAX_GROUPS} unique groups");
        return Err(InputError::new(error));
    }
    Ok(())
}

impl Collection {
    pub(crate) fn validate_together(&self) -> std::result::Result<(), InputError> {
        check_groups(self.together.len())?;
        for (i, group) in self.together.iter().enumerate() {
            if !(2..=MAX_GROUP_FIELDS).contains(&group.fields.len()) {
                let error = format!("a unique group has 2 to {MAX_GROUP_FIELDS} fields");
                return Err(InputError::new(error).hint("one field alone can be unique itself"));
            }
            for (n, name) in group.fields.iter().enumerate() {
                let ty = &self.fields[self.field(name)?].ty;
                if !ty.can_have_index() {
                    return Err(InputError::new(format!("{ty} field '{name}' cannot be unique")));
                }
                if group.fields[..n].contains(name) {
                    return Err(InputError::new(format!("'{name}' is there twice in a group")));
                }
            }
            let is_same = |g: &Together| g.number == group.number || g.fields == group.fields;
            if group.number >= MAX_GROUPS || self.together[..i].iter().any(is_same) {
                return Err(InputError::new(format!("{group} is there twice")));
            }
        }
        Ok(())
    }

    /// Finds the group whose index has this position.
    pub(crate) fn group(&self, slot: usize) -> Option<&Together> {
        self.together.iter().find(|group| group.slot() == slot)
    }

    /// Whether an index can have each value only once. The index is of a field or of a group.
    pub(crate) fn is_unique(&self, slot: usize) -> bool {
        self.fields.get(slot).map_or(self.group(slot).is_some(), |field| field.unique)
    }

    /// The names of the fields in an index, for an error.
    pub(crate) fn names_in(&self, slot: usize) -> String {
        match (self.fields.get(slot), self.group(slot)) {
            (Some(field), _) => field.name.clone(),
            (None, group) => group.map(|g| g.fields.join("', '")).unwrap_or_default(),
        }
    }

    /// The values of a record in an index, for an error.
    pub(crate) fn values_in(&self, slot: usize, values: &[Value<'_>]) -> Result<String> {
        let Some(group) = self.group(slot) else { return Ok(values[slot].to_string()) };
        let text = |name: &String| Ok(values[self.field(name)?].to_string());
        Ok(group.fields.iter().map(text).collect::<Result<Vec<_>>>()?.join(", "))
    }
}

impl Writer<'_> {
    /// Replaces the groups of fields that are unique together. When records break a new group, the
    /// error gives their number and the first ids.
    pub fn set_unique_together(
        &mut self,
        collection: &str,
        groups: Vec<Vec<String>>,
    ) -> Result<()> {
        let c = self.catalog.position(collection)?;
        // The steps below compare each group with each other one.
        check_groups(groups.len())?;
        let old = self.catalog.collections[c].clone();
        let mut new = Collection { together: Vec::new(), ..old.clone() };
        // A group that stays keeps its index.
        for fields in &groups {
            new.together.extend(old.together.iter().find(|group| group.fields == *fields).cloned());
        }
        let mut added = Vec::new();
        for fields in groups {
            if new.together.iter().any(|group| group.fields == fields) {
                continue;
            }
            let is_free = |number: &usize| new.together.iter().all(|group| group.number != *number);
            let number = (0..=MAX_GROUPS).find(is_free).unwrap_or(MAX_GROUPS);
            let group = Together { number, fields };
            added.push(group.slot());
            new.together.push(group);
        }
        new.validate_together()?;
        if new == old {
            return Ok(());
        }
        if !new.together.is_empty() {
            // Older programs would not write the index.
            self.txn.use_feature(Feature::UniqueTogether)?;
        }
        for group in old.together.iter().filter(|group| !new.together.contains(group)) {
            self.clear_index(c, group.slot())?;
        }
        self.catalog.collections[c] = new;
        self.change_schema();
        for slot in added {
            self.build_group(c, slot)?;
            self.find_repeated(c, slot)?;
        }
        Ok(())
    }

    /// Removes all entries of an index, also the ones that wait for a write.
    fn clear_index(&mut self, c: usize, slot: usize) -> Result<()> {
        self.index_changes.remove(&(c, slot));
        let tree = self.txn.tree(&self.catalog.collections[c].index_tree(slot))?;
        let mut range = tree.range(&[], None, Direction::Forward)?;
        let mut entries = Vec::new();
        while let Some(entry) = range.next_entry()? {
            entries.push((entry.key().to_vec(), false));
        }
        self.index_changes.insert((c, slot), entries);
        self.write_index(c, slot)
    }

    /// Writes the index of a group again from the records.
    fn build_group(&mut self, c: usize, slot: usize) -> Result<()> {
        self.clear_index(c, slot)?;
        let collection = &self.catalog.collections[c];
        let group = collection.group(slot).ok_or_else(damaged_schema)?;
        let records = self.txn.tree(&collection.records_tree())?;
        let mut range = records.range(&[], None, Direction::Forward)?;
        let mut entries = Vec::new();
        while let Some(entry) = range.next_entry()? {
            let id = keys::id_of(entry.key()).ok_or_else(damaged_schema)?;
            let bytes = entry.value()?;
            let mut reader = Reader::new(&bytes, 0);
            let fields = collection.fields.iter();
            let values = fields.map(|field| Choices::decode(reader.value()?, &field.ty));
            let values = values.collect::<Result<Vec<_>>>()?;
            entries.extend(group.key(collection, &values, id)?.map(|key| (key, true)));
        }
        self.index_changes.insert((c, slot), entries);
        self.write_index(c, slot)
    }

    /// Writes the groups with this field again, because the keys of its values changed.
    pub(crate) fn build_groups_with(&mut self, c: usize, f: usize) -> Result<()> {
        let collection = &self.catalog.collections[c];
        let name = &collection.fields[f].name;
        let groups = collection.together.iter().filter(|group| group.fields.contains(name));
        let slots: Vec<usize> = groups.map(Together::slot).collect();
        slots.into_iter().try_for_each(|slot| self.build_group(c, slot))
    }

    /// Changes the index of each group after a change of a record. A new record has no old values,
    /// and a deleted one has no new values.
    pub(crate) fn change_groups(
        &mut self,
        c: usize,
        id: u64,
        old: Option<&[Value<'_>]>,
        new: Option<&[Value<'_>]>,
    ) -> Result<()> {
        for i in 0..self.catalog.collections[c].together.len() {
            let collection = &self.catalog.collections[c];
            let group = &collection.together[i];
            let slot = group.slot();
            let key = |values: Option<&[Value<'_>]>| match values {
                Some(values) => group.key(collection, values, id),
                None => Ok(None),
            };
            let (old, new) = (key(old)?, key(new)?);
            if old == new {
                continue;
            }
            if let Some(key) = old {
                self.change_index(c, slot, key, false)?;
            }
            if let Some(key) = new {
                self.change_index(c, slot, key, true)?;
            }
        }
        Ok(())
    }
}
