//! The schema: collections, fields and indexes.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::computed::MAX_COMPUTED;
use crate::error::{InputError, cut};
use crate::history::History;
use crate::query::{Token, tokenize};
use crate::retired::Retired;
use crate::{Check, Computed, Role, Schedule, Together, Trigger, Type, ZoneSetting};

/// The name of the record id. It is not in the field list.
pub const ID: &str = "id";

/// The most fields of a collection.
pub const MAX_FIELDS: usize = 1000;

/// The most bytes in the name of a collection, a field or a rule.
pub(crate) const MAX_NAME: usize = 100;

/// Words with a meaning in LobsterQuery. A field cannot use them as its name.
const RESERVED: [&str; 11] =
    [ID, "and", "or", "not", "in", "contains", "starts_with", "true", "false", "null", "desc"];

/// A query reads these words the same way in small and in capital letters, so a query cannot use a
/// field with such a name.
const RESERVED_IN_EACH_CASE: [&str; 4] = ["true", "false", "null", "not"];
/// In a trigger, `old.x` and `new.x` are values of the record, so a link cannot have such a name.
const RESERVED_FOR_LINKS: [&str; 2] = ["old", "new"];

/// A field of a collection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    /// The name in queries.
    pub name: String,
    /// The type of all values.
    #[serde(rename = "type")]
    pub ty: Type,
    /// An index makes filters and sorts on this field fast. A link always has one.
    #[serde(default)]
    pub indexed: bool,
    /// Each record must have a value.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
    /// Two records cannot have the same value. Such a field always has an index.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unique: bool,
    /// The value for new records that do not have this field, see [`Field::default_value`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Json>,
    /// Calculates the value for new records that do not have this field, see
    /// [`Field::default_expression`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_expression: Option<String>,
    /// The template of the automatic numbers, see [`Field::auto`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto: Option<String>,
}

impl Field {
    /// Makes a field. A link gets an index.
    pub fn new(name: impl Into<String>, ty: Type) -> Self {
        let indexed = matches!(ty, Type::Link(_));
        Self {
            name: name.into(),
            ty,
            indexed,
            required: false,
            unique: false,
            default: None,
            default_expression: None,
            auto: None,
        }
    }

    /// Adds an index.
    pub fn indexed(mut self) -> Self {
        self.indexed = true;
        self
    }

    /// Checks the name of a new field, and sets what follows from its other parts.
    pub(crate) fn make_new(&mut self) -> Result<(), InputError> {
        self.check_new_name(&self.name)?;
        self.unique |= self.auto.is_some();
        self.indexed |= self.unique || matches!(self.ty, Type::Link(_));
        Ok(())
    }

    /// Checks a new name for this field.
    pub(crate) fn check_new_name(&self, name: &str) -> Result<(), InputError> {
        validate_new_name(name)?;
        if matches!(self.ty, Type::Link(_)) && is_one_of(name, &RESERVED_FOR_LINKS) {
            let error = format!("'{name}' is a reserved name for a link");
            return Err(InputError::new(error)
                .hint("in a trigger it means the record before or after the write"));
        }
        Ok(())
    }
}

/// The names of all index trees start with this.
pub(crate) const INDEX_PREFIX: &str = "index/";

/// A set of records with the same fields.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Collection {
    pub(crate) number: u32,
    /// The name in queries.
    pub name: String,
    /// The fields, in storage order.
    pub fields: Vec<Field>,
    /// The conditions for each record, see [`crate::Writer::set_checks`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<Check>,
    /// The fields that a query computes, see [`crate::Writer::set_computed`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub computed: Vec<Computed>,
    /// The unique groups of fields, see [`crate::Writer::set_unique_together`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub together: Vec<Together>,
    /// The writes after a write, see [`crate::Writer::set_triggers`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub triggers: Vec<Trigger>,
    /// The old names of its fields. It is there in each collection after the first rename in the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) retired: Option<Vec<Retired>>,
}

impl Collection {
    /// A collection without a name and fields, for an expression that needs no record.
    pub(crate) fn empty() -> Self {
        Self {
            number: 0,
            name: String::new(),
            fields: Vec::new(),
            checks: Vec::new(),
            computed: Vec::new(),
            together: Vec::new(),
            triggers: Vec::new(),
            retired: None,
        }
    }

    /// Finds a field position by name.
    pub fn field(&self, name: &str) -> Result<usize, InputError> {
        self.fields.iter().position(|f| f.name == name).ok_or_else(|| {
            if self.computed.iter().any(|field| field.name == name) {
                let error = format!("'{name}' is a computed field of {}", self.name);
                return InputError::new(error).hint(
                    "only a query of its own collection can use it, and nobody can write it",
                );
            }
            let known = self.fields.iter().map(|f| f.name.as_str());
            InputError::unknown(&format!("field in {}", self.name), name, known)
        })
    }

    pub(crate) fn records_tree(&self) -> String {
        format!("records/{}", self.number)
    }

    pub(crate) fn index_tree(&self, field: usize) -> String {
        format!("{INDEX_PREFIX}{}/{field}", self.number)
    }

    pub(crate) fn next_id_key(&self) -> String {
        format!("next_id/{}", self.number)
    }

    pub(crate) fn validate(&self) -> Result<(), InputError> {
        validate_name(&self.name)?;
        if self.fields.len() > MAX_FIELDS {
            let error = format!("a collection can have at most {MAX_FIELDS} fields");
            return Err(InputError::new(error));
        }
        for (i, field) in self.fields.iter().enumerate() {
            validate_name(&field.name)?;
            if self.fields[..i].iter().any(|f| f.name == field.name) {
                return Err(InputError::new(format!("field '{}' is there twice", field.name)));
            }
            check_indexable(field)?;
            field.check_rules()?;
        }
        self.validate_together()?;
        if self.computed.len() > MAX_COMPUTED {
            let error = format!("a collection can have at most {MAX_COMPUTED} computed fields");
            return Err(InputError::new(error));
        }
        for (i, field) in self.computed.iter().enumerate() {
            validate_name(&field.name)?;
            let is_same = |name: &String| *name == field.name;
            let earlier = self.computed[..i].iter().map(|f| &f.name);
            if self.fields.iter().map(|f| &f.name).chain(earlier).any(is_same) {
                return Err(InputError::new(format!("field '{}' is there twice", field.name)));
            }
        }
        Ok(())
    }
}

pub(crate) fn check_indexable(field: &Field) -> Result<(), InputError> {
    if field.indexed && !field.ty.can_have_index() {
        let (ty, name) = (&field.ty, &field.name);
        return Err(InputError::new(format!("{ty} field '{name}' cannot have an index")));
    }
    Ok(())
}

/// All collections of a database.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Catalog {
    /// Changes with each schema change.
    pub(crate) version: u64,
    /// The collections, in the order of their creation.
    pub collections: Vec<Collection>,
    /// How long the database keeps its history, or `None` without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history: Option<History>,
    /// The time zone, or `None` for UTC, see [`Catalog::zone`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone: Option<ZoneSetting>,
    /// The writes at planned times, see [`crate::Writer::set_schedules`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub schedules: Vec<Schedule>,
    /// What some clients can read and write, see [`crate::Writer::set_roles`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<Role>,
    /// The old names of the collections. It is there after the first rename in the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) retired: Option<Vec<Retired>>,
}

impl Catalog {
    /// Finds a collection by name.
    pub fn collection(&self, name: &str) -> Result<&Collection, InputError> {
        self.position(name).map(|i| &self.collections[i])
    }

    /// Finds a collection by the number that it keeps for good.
    pub(crate) fn numbered(&self, number: u32) -> Option<&Collection> {
        self.collections.iter().find(|collection| collection.number == number)
    }

    /// Finds the collection that has this name in the schema `other`. It can have another name here.
    pub fn same_collection(&self, other: &Self, name: &str) -> Option<&Collection> {
        self.numbered(other.collection(name).ok()?.number)
    }

    /// Checks a catalog that comes from a file. The names go into queries and into the context
    /// of agents, so they must follow the same rules as new names.
    pub(crate) fn validate(&self) -> Result<(), InputError> {
        let names: HashSet<&str> = self.collections.iter().map(|c| c.name.as_str()).collect();
        let numbers: HashSet<u32> = self.collections.iter().map(|c| c.number).collect();
        let count = self.collections.len();
        if names.len() != count || numbers.len() != count || u32::try_from(count).is_err() {
            return Err(InputError::new("two collections are the same"));
        }
        self.zone()?;
        self.validate_retired()?;
        for collection in &self.collections {
            collection.validate()?;
            self.computed(collection)?;
            self.default_formulas(collection)?;
            self.conditions(collection)?;
            self.triggers(collection)?;
            for field in &collection.fields {
                if let Type::Link(target) = &field.ty
                    && !(field.indexed && names.contains(target.as_str()))
                {
                    return Err(InputError::new(format!("the link '{}' is not valid", field.name)));
                }
            }
        }
        self.plans()?;
        // Only the clients of a role need its rule, so one that does not work never closes the file.
        self.check_role_names()
    }

    /// Whether a saved rule or expression has a number with an exponent.
    pub(crate) fn has_exponent(&self) -> bool {
        let of_collections = self.collections.iter().flat_map(|c| {
            let defaults = c.fields.iter().filter_map(|field| field.default_expression.as_ref());
            let checks = c.checks.iter().map(|check| &check.condition);
            let computed = c.computed.iter().map(|field| &field.expression);
            let triggers = c.triggers.iter().map(|trigger| &trigger.rule);
            defaults.chain(checks).chain(computed).chain(triggers)
        });
        let schedules = self.schedules.iter().map(|schedule| &schedule.rule);
        let roles = self.roles.iter().map(|role| &role.rule);
        let is_one = |token: &Token| matches!(token, Token::Number(n) if n.contains(['e', 'E']));
        of_collections.chain(schedules).chain(roles).any(|text| {
            tokenize(text).is_ok_and(|tokens| tokens.iter().any(|(token, _)| is_one(token)))
        })
    }

    pub(crate) fn position(&self, name: &str) -> Result<usize, InputError> {
        self.collections.iter().position(|c| c.name == name).ok_or_else(|| {
            let known = self.collections.iter().map(|c| c.name.as_str());
            InputError::unknown("collection", name, known)
        })
    }

    pub(crate) fn add(&mut self, name: &str, fields: Vec<Field>) -> Result<(), InputError> {
        if self.collections.iter().any(|c| c.name == name) {
            return Err(InputError::new(format!("collection '{name}' exists already")));
        }
        validate_new_name(name)?;
        let number = self.collections.len() as u32;
        let mut fields = fields;
        fields.iter_mut().try_for_each(Field::make_new)?;
        let collection = Collection {
            number,
            name: name.to_owned(),
            fields,
            checks: Vec::new(),
            computed: Vec::new(),
            together: Vec::new(),
            triggers: Vec::new(),
            retired: self.retired.as_ref().map(|_| Vec::new()),
        };
        collection.validate()?;
        self.default_formulas(&collection)?;
        self.collections.push(collection);
        let added = &self.collections[self.collections.len() - 1];
        for field in &added.fields {
            if let Type::Link(target) = &field.ty
                && let Err(error) = self.collection(target)
            {
                self.collections.pop();
                return Err(error);
            }
        }
        Ok(())
    }

    /// Each field that links to `target`, as positions of the collection and the field.
    pub(crate) fn links_to(&self, target: &str) -> Vec<(usize, usize)> {
        let mut links = Vec::new();
        for (c, collection) in self.collections.iter().enumerate() {
            for (f, field) in collection.fields.iter().enumerate() {
                if matches!(&field.ty, Type::Link(to) if to == target) {
                    links.push((c, f));
                }
            }
        }
        links
    }
}

pub(crate) fn validate_name(name: &str) -> Result<(), InputError> {
    let mut chars = name.chars();
    let starts_well = chars.next().is_some_and(|c| c.is_alphabetic() || c == '_');
    if !starts_well || !chars.all(|c| c.is_alphanumeric() || c == '_') || name.len() > MAX_NAME {
        return Err(InputError::new(format!("'{}' is not a valid name", cut(name)))
            .hint("use letters, digits and _, and start with a letter"));
    }
    if RESERVED.contains(&name) {
        return Err(InputError::new(format!("'{name}' is a reserved name")));
    }
    Ok(())
}

/// Checks the name of a new collection, field or computed field. A file from an earlier version can
/// have a field with the name `True`, so [`validate_name`] permits it.
pub(crate) fn validate_new_name(name: &str) -> Result<(), InputError> {
    validate_name(name)?;
    if is_one_of(name, &RESERVED_IN_EACH_CASE) {
        return Err(InputError::new(format!("'{name}' is a reserved name")));
    }
    Ok(())
}

fn is_one_of(name: &str, words: &[&str]) -> bool {
    words.iter().any(|word| word.eq_ignore_ascii_case(name))
}

/// Changes any text to a valid name: `Order Date` becomes `order_date`.
pub fn clean_name(text: &str) -> String {
    let mut name = String::new();
    for c in text.trim().chars() {
        if c.is_alphanumeric() {
            name.extend(c.to_lowercase());
        } else if !name.ends_with('_') && !name.is_empty() {
            name.push('_');
        }
    }
    let name = name.trim_end_matches('_');
    if name.is_empty() || name.starts_with(|c: char| c.is_numeric()) || RESERVED.contains(&name) {
        return format!("f_{name}");
    }
    name.to_owned()
}
