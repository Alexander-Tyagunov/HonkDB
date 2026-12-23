//! Reads CSV, JSON and JSON lines, detects the types and fills a collection.
//!
//! The steps are [`Source::read`], [`Plan::new`] and [`Plan::run`]. A caller can change the
//! plan before it runs, for example to make a column a link.

pub mod demo;
mod detect;
mod error;
mod source;

use lobster_core::{Catalog, Database, Field, ID, Type, Value};

pub use error::{Error, Result};
pub use source::{Source, column_name};

/// What to do with one column of the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// Do not import the column.
    Skip,
    /// The column is the record id. A record without an id gets a new one.
    Id,
    /// The column goes to this field.
    Field(Field),
}

/// How a file fills a collection.
#[derive(Clone, Debug)]
pub struct Plan {
    /// The collection. The run creates it when it does not exist.
    pub into: String,
    /// One target for each column of the source.
    pub targets: Vec<Target>,
}

/// The number of records between two calls of the progress function.
const PROGRESS_STEP: usize = 1000;

impl Plan {
    /// Makes a plan from the names and values in the file.
    pub fn new(source: &Source, into: &str, catalog: &Catalog) -> Self {
        let existing = catalog.collection(into).ok();
        let target = |i: usize, name: &String| {
            if name == ID && source.has_valid_ids(i) {
                return Target::Id;
            }
            // An id such as `A-17` cannot be a record id.
            let name = if name == ID { "ext_id" } else { name };
            let known = existing.and_then(|c| c.fields.iter().find(|f| f.name == name));
            let field = known.cloned();
            Target::Field(field.unwrap_or_else(|| Field::new(name, source.detect_type(i))))
        };
        let targets = source.names.iter().enumerate().map(|(i, name)| target(i, name)).collect();
        Self { into: into.to_owned(), targets }
    }

    /// Imports all records in one transaction, and returns their number.
    ///
    /// `progress` gets the number of records that are done. The import stops without a change
    /// when it returns `false`.
    pub fn run(
        &self,
        db: &Database,
        source: &Source,
        mut progress: impl FnMut(usize) -> bool,
    ) -> Result<usize> {
        let mut writer = db.write()?;
        writer.sign("import", None);
        if writer.catalog().collection(&self.into).is_err() {
            writer.create_collection(&self.into, self.fields().cloned().collect())?;
        }
        let collection = writer.catalog().collection(&self.into)?.clone();
        let mut columns = Vec::new();
        for (i, target) in self.targets.iter().enumerate() {
            match target {
                Target::Skip => {}
                Target::Id => columns.push((i, None)),
                Target::Field(field) => columns.push((i, Some(collection.field(&field.name)?))),
            }
        }
        let mut has_column = vec![false; collection.fields.len()];
        for f in columns.iter().filter_map(|(_, field)| *field) {
            has_column[f] = true;
        }
        // A field without a column gets its default.
        let zone = writer.catalog().zone()?;
        let mut values = collection.defaults(zone)?;
        for (n, row) in source.rows.iter().enumerate() {
            if n % PROGRESS_STEP == 0 && !progress(n) {
                return Err(Error::Stopped);
            }
            let mut insert = || -> lobster_core::Result<u64> {
                let mut id = None;
                for (i, field) in &columns {
                    match field {
                        None => id = detect::positive_id(&row[*i]),
                        Some(f) => {
                            let value = Value::from_json(&row[*i], &collection.fields[*f].ty, zone);
                            values[*f] = value.map_err(|mut error| {
                                let name = &source.names[*i];
                                error.message = format!("column '{name}': {}", error.message);
                                error
                            })?;
                        }
                    }
                }
                // The next row must not see the calculated values of this one.
                let mut record = values.clone();
                writer.calculate_defaults(&self.into, &mut record, |f| has_column[f])?;
                writer.insert(&self.into, id, &record)
            };
            insert().map_err(|source| Error::Record { number: n + 1, source })?;
        }
        for field in self.fields().filter(|field| field.indexed) {
            writer.create_index(&self.into, &field.name)?;
        }
        writer.commit()?;
        Ok(source.rows.len())
    }

    fn fields(&self) -> impl Iterator<Item = &Field> {
        self.targets.iter().filter_map(|target| match target {
            Target::Field(field) => Some(field),
            _ => None,
        })
    }
}

/// Finds the collection that a column such as `customer_id` probably links to.
pub fn suggest_link<'c>(catalog: &'c Catalog, field: &Field) -> Option<&'c str> {
    if field.ty != Type::Int {
        return None;
    }
    let base = field.name.strip_suffix("_id").unwrap_or(&field.name);
    let names = catalog.collections.iter().map(|c| c.name.as_str());
    names.into_iter().find(|name| *name == base || name.strip_suffix('s') == Some(base))
}
