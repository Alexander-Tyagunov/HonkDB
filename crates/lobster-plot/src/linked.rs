//! The names of linked records, for a plot that has one group for each of them.

use std::collections::{HashMap, HashSet};

use lobster_core::{Collection, Field, InputError, Type};

use crate::name::{seen, short_name, with_end};
use crate::{Fields, Group, GroupKind, Plot, Result};

/// The field that names a record: `name` or `title`, or the first field when it is a text. Another
/// text, for example a status, does not identify the record.
pub fn name_field(collection: &Collection) -> Option<&Field> {
    let is_name = |field: &&Field| ["name", "title"].contains(&field.name.as_str());
    let named = collection.fields.iter().find(is_name);
    named.or(collection.fields.first()).filter(|field| field.ty == Type::String)
}

/// The paths of the names for the x axis and for the split, for example `customer.name`. `None` stands
/// for a field that is no link, and for records that show their id.
pub type LinkNames = [Option<String>; 2];

/// The names that a plot shows with the schema of today. [`Fields::with_names`] keeps them for later,
/// when the linked records can have another field that names them.
///
/// # Errors
///
/// Returns an error when `fields` has names already, and one of them is not a text any more.
pub fn link_names(plot: &Plot, fields: &Fields<'_>) -> Result<LinkNames> {
    Ok(Names::of(plot, fields)?.map(|names| names.map(|names| names.path)))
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
    /// that have no name. `place` is the one in [`LinkNames`].
    fn find(path: Option<&str>, fields: &Fields<'_>, place: usize) -> Result<Option<Self>> {
        let Some(path) = path else { return Ok(None) };
        let Ok(Type::Link(target)) = fields.find(path) else { return Ok(None) };
        let name = match fields.names() {
            Some(names) => names[place].clone(),
            None => Self::usual(path, &target, fields),
        };
        let Some(path) = name else { return Ok(None) };
        if fields.find(&path)? != Type::String {
            return Err(InputError::new(format!("'{path}' is not a name any more")));
        }
        Ok(Some(Self { path, target }))
    }

    /// The path of the name in the schema of today.
    fn usual(path: &str, target: &str, fields: &Fields<'_>) -> Option<String> {
        let name = name_field(fields.catalog().collection(target).ok()?)?;
        let path = format!("{path}.{}", name.name);
        fields.find(&path).is_ok().then_some(path)
    }

    /// The names for the x axis and for the split.
    pub(crate) fn of(plot: &Plot, fields: &Fields<'_>) -> Result<[Option<Self>; 2]> {
        let x = Self::find(plot.x.as_deref(), fields, 0)?;
        Ok([x, Self::find(plot.split.as_deref(), fields, 1)?])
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
