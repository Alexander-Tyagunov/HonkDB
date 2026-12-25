//! The names of linked records, for a plot that has one group for each of them.

use std::collections::{HashMap, HashSet};

use lobster_core::{Collection, Field, Type};

use crate::name::{seen, short_name, with_end};
use crate::{Fields, Group, GroupKind, Plot};

/// The field that names a record: `name` or `title`, or the first field when it is a text. Another
/// text, for example a status, does not identify the record.
pub fn name_field(collection: &Collection) -> Option<&Field> {
    let is_name = |field: &&Field| ["name", "title"].contains(&field.name.as_str());
    let named = collection.fields.iter().find(is_name);
    named.or(collection.fields.first()).filter(|field| field.ty == Type::String)
}

/// Where the names for a link are.
pub(crate) struct Names {
    /// The path of the name: `customer.name`.
    pub path: String,
    /// The collection of the linked records.
    pub target: String,
}

impl Names {
    /// Returns `None` for a field that is no link, and for records that this person cannot read or
    /// that have no name.
    fn find(path: &str, fields: &Fields<'_>) -> Option<Self> {
        let Ok(Type::Link(target)) = fields.find(path) else { return None };
        let name = name_field(fields.catalog().collection(&target).ok()?)?;
        let path = format!("{path}.{}", name.name);
        fields.find(&path).ok()?;
        Some(Self { path, target })
    }

    /// The names for the x axis and for the split.
    pub(crate) fn of(plot: &Plot, fields: &Fields<'_>) -> [Option<Self>; 2] {
        [&plot.x, &plot.split].map(|path| Self::find(path.as_deref()?, fields))
    }

    /// The text for a record without a name.
    pub(crate) fn unnamed(target: &str, id: &str) -> String {
        format!("{target} {id}")
    }

    /// Two records can have names that look equal, or the same start of a long one, so each of them gets its id
    /// too. Until here, the number of a group is its id. Returns `true` when a group shows an id.
    pub(crate) fn separate<'a>(&self, groups: impl Iterator<Item = &'a mut Group>) -> bool {
        let mut groups: Vec<&mut Group> = groups.collect();
        let mut counts: HashMap<String, usize> = HashMap::new();
        for group in &mut groups {
            group.label = short_name(&group.label);
            *counts.entry(seen(&group.label)).or_default() += 1;
        }
        let mut taken: HashSet<String> = counts.keys().cloned().collect();
        let mut has_id = false;
        for group in groups.iter_mut().filter(|group| group.kind == GroupKind::Value) {
            let Some(id) = group.number.take() else { continue };
            let id = id.value().to_string();
            if counts[&seen(&group.label)] > 1 {
                let mut end = format!(" ({id})");
                let mut label = with_end(&group.label, &end);
                // Each turn needs one more record with such a name, so it ends.
                while !taken.insert(seen(&label)) {
                    end.push('*');
                    label = with_end(&group.label, &end);
                }
                group.label = label;
                has_id = true;
            } else {
                has_id |= group.label == Self::unnamed(&self.target, &id);
            }
        }
        has_id
    }
}
