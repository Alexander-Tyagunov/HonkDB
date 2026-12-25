//! Finds records by the value of a field, for the links and updates of an import.

use std::collections::HashMap;

use lobster_core::{Catalog, Database, ID, InputError, QueryOptions, Type, Value};
use serde_json::Value as Json;

use crate::error::Result;
use crate::plan::{Plan, Target};
use crate::recipe::{Link, Recipe};
use crate::source::Source;
use crate::steps::Otherwise;

/// For each collection and field that the recipe needs, the text of the field by record id.
pub(crate) struct Keys(HashMap<(String, String), HashMap<u64, String>>);

impl Keys {
    /// Reads the records that are in the database already. The caller must hold the writer, so
    /// that no other write comes between.
    pub fn read(db: &Database, recipe: &Recipe) -> Result<Self> {
        let snapshot = db.read()?;
        let mut keys = HashMap::new();
        for (collection, field) in recipe.key_names() {
            let mut texts = HashMap::new();
            let known = snapshot.catalog().collection(&collection);
            if known.is_ok_and(|c| field == ID || c.field(&field).is_ok()) {
                let query = format!("{collection} | select id, {field}");
                let query = if field == ID { &query[..query.len() - 4] } else { &query };
                for row in snapshot.query(query, &QueryOptions::default())?.rows {
                    if let (Some(Value::Int(id)), Some(key)) = (row.first(), row.last())
                        && !key.is_null()
                    {
                        texts.insert(id.unsigned_abs(), key.to_string());
                    }
                }
            }
            keys.insert((collection, field), texts);
        }
        Ok(Self(keys))
    }

    /// The same without records. The caller adds them with [`Keys::add_one`].
    pub fn without_records(recipe: &Recipe) -> Self {
        Self(recipe.key_names().into_iter().map(|name| (name, HashMap::new())).collect())
    }

    /// The collections and fields.
    pub fn names(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.keys().map(|(collection, field)| (collection.as_str(), field.as_str()))
    }

    /// Adds a record of the database.
    pub fn add_one(&mut self, collection: &str, field: &str, id: u64, key: &Value<'_>) {
        if let Some(texts) = self.0.get_mut(&(collection.to_owned(), field.to_owned()))
            && !key.is_null()
        {
            texts.insert(id, key.to_string());
        }
    }

    /// The records by the text of a field.
    pub fn known(&self, collection: &str, field: &str) -> Known {
        let texts = self.0.get(&(collection.to_owned(), field.to_owned()));
        let mut known = Known(HashMap::new());
        for (id, text) in texts.into_iter().flatten() {
            let entry = known.0.entry(text.clone());
            entry.and_modify(|id| *id = None).or_insert(Some(*id));
        }
        known
    }

    /// Adds the records of a table that is in the transaction now.
    pub fn add(
        &mut self,
        catalog: &Catalog,
        plan: &Plan,
        table: &Source,
        ids: &[u64],
    ) -> Result<()> {
        let collection = catalog.collection(&plan.into)?;
        let zone = catalog.zone()?;
        for ((into, name), texts) in &mut self.0 {
            if *into != plan.into {
                continue;
            }
            if name == ID {
                texts.extend(ids.iter().map(|id| (*id, id.to_string())));
                continue;
            }
            let is_field = |target: &Target| matches!(target, Target::Field(f) if f.name == *name);
            let Some(column) = plan.targets.iter().position(is_field) else { continue };
            let ty = &collection.fields[collection.field(name)?].ty;
            for (id, row) in ids.iter().zip(&table.rows) {
                match Value::from_json(&row[column], ty, zone)? {
                    Value::Null => texts.remove(id),
                    key => texts.insert(*id, key.to_string()),
                };
            }
        }
        Ok(())
    }

    /// Replaces the keys in a column with the ids of the records.
    pub fn resolve(&self, catalog: &Catalog, table: &mut Source, link: &Link) -> Result<()> {
        let Some(by) = &link.by else { return Ok(()) };
        let column = table.column(&link.column)?;
        let known = self.known(&link.to, by);
        let target = catalog.collection(&link.to)?;
        let ty = &target.fields[target.field(by)?].ty;
        let zone = catalog.zone()?;
        for (i, row) in table.rows.iter_mut().enumerate() {
            let find = || {
                let key = Value::from_json(&row[column], ty, zone)?;
                let id = known.find(&key)?;
                if id.is_none() && !key.is_null() {
                    let error = format!("no record of {} has {by} '{key}'", link.to);
                    return Err(InputError::new(error)
                        .hint("add 'or empty' to the link to import the row without it"));
                }
                Ok(id)
            };
            let id = match (find(), link.or) {
                (Ok(id), _) => id,
                (Err(_), Otherwise::Empty) => None,
                (Err(mut error), Otherwise::Error) => {
                    error.message = format!("row {}: {}", i + 1, error.message);
                    return Err(error.into());
                }
            };
            row[column] = id.map_or(Json::Null, Json::from);
        }
        table.types[column] = Some(Type::Int);
        Ok(())
    }
}

/// The ids of records by the text of a field. It is `None` for a text that several records have.
pub(crate) struct Known(HashMap<String, Option<u64>>);

impl Known {
    /// Finds the record with a key. An empty key has no record.
    pub fn find(&self, key: &Value<'_>) -> std::result::Result<Option<u64>, InputError> {
        if key.is_null() {
            return Ok(None);
        }
        match self.0.get(&key.to_string()) {
            Some(None) => Err(InputError::new(format!("several records have '{key}'"))
                .hint("use a field that has a different value in each record")),
            Some(id) => Ok(*id),
            None => Ok(None),
        }
    }

    /// The file can have the same key again, and then the later row changes the same record.
    pub fn insert(&mut self, key: &Value<'_>, id: u64) {
        if !key.is_null() {
            self.0.insert(key.to_string(), Some(id));
        }
    }
}
