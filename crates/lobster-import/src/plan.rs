//! Writes one table to a collection.

use lobster_core::{Catalog, Collection, Database, Field, ID, InputError, Type, Value, Writer};

use crate::detect;
use crate::error::{Error, Result};
use crate::keys::Known;
use crate::source::Source;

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

impl Target {
    pub(crate) fn field(&self) -> Option<&Field> {
        match self {
            Self::Field(field) => Some(field),
            _ => None,
        }
    }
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
        self.fill(&mut writer, source, None, &mut progress)?;
        writer.commit()?;
        Ok(source.rows.len())
    }

    /// Adds the records to a transaction, and returns the id for each row.
    ///
    /// With `update`, a row that has the key of a record in this field changes the record.
    pub(crate) fn fill(
        &self,
        writer: &mut Writer<'_>,
        source: &Source,
        mut update: Option<(String, Known)>,
        progress: &mut dyn FnMut(usize) -> bool,
    ) -> Result<Vec<u64>> {
        if writer.catalog().collection(&self.into).is_err() {
            writer.create_collection(&self.into, self.fields().cloned().collect())?;
        }
        let collection = writer.catalog().collection(&self.into)?.clone();
        let columns = self.columns(source, &collection)?;
        let mut update = match &mut update {
            Some((name, known)) if name != ID => Some((Some(collection.field(name)?), known)),
            Some((_, known)) => Some((None, known)),
            None => None,
        };
        let mut has_column = vec![false; collection.fields.len()];
        for f in columns.iter().filter_map(|(_, field)| *field) {
            has_column[f] = true;
        }
        // A field without a column gets its default.
        let zone = writer.catalog().zone()?;
        let mut values = collection.defaults(zone)?;
        let mut ids = Vec::with_capacity(source.rows.len());
        for (n, row) in source.rows.iter().enumerate() {
            if n % PROGRESS_STEP == 0 && !progress(n) {
                return Err(Error::Stopped);
            }
            let mut write = || -> lobster_core::Result<u64> {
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
                let key = |field: Option<usize>| match field {
                    Some(f) => values[f].clone(),
                    None => id.map_or(Value::Null, |id| Value::Int(id.cast_signed())),
                };
                let old = match &update {
                    Some((field, known)) => known.find(&key(*field))?,
                    None => None,
                };
                if let Some(id) = old {
                    let given = columns.iter().filter_map(|(_, field)| *field);
                    let changes: Vec<_> = given.map(|f| (f, values[f].clone())).collect();
                    writer.update(&self.into, id, &changes)?;
                    return Ok(id);
                }
                // The next row must not see the calculated values of this one.
                let mut record = values.clone();
                writer.calculate_defaults(&self.into, &mut record, |f| has_column[f])?;
                let new = writer.insert(&self.into, id, &record)?;
                if let Some((field, known)) = &mut update {
                    let key = field.map_or(Value::Int(new.cast_signed()), |f| values[f].clone());
                    known.insert(&key, new);
                }
                Ok(new)
            };
            ids.push(write().map_err(|source| Error::Record { number: n + 1, cause: source })?);
        }
        for field in self.fields().filter(|field| field.indexed) {
            writer.create_index(&self.into, &field.name)?;
        }
        Ok(ids)
    }

    /// The columns that the import uses, with the position of the field. `None` is the id.
    fn columns(
        &self,
        source: &Source,
        collection: &Collection,
    ) -> Result<Vec<(usize, Option<usize>)>> {
        let mut columns = Vec::new();
        for (i, target) in self.targets.iter().enumerate() {
            match target {
                Target::Skip => {}
                Target::Id => columns.push((i, None)),
                Target::Field(field) => {
                    let known = collection.field(&field.name).map_err(|mut error| {
                        error.message = format!("column '{}': {}", source.names[i], error.message);
                        error
                    })?;
                    columns.push((i, Some(known)));
                }
            }
        }
        Ok(columns)
    }

    pub(crate) fn fields(&self) -> impl Iterator<Item = &Field> {
        self.targets.iter().filter_map(Target::field)
    }

    /// The field that a column goes to.
    pub(crate) fn field_mut(&mut self, source: &Source, column: &str) -> Result<&mut Field> {
        match &mut self.targets[source.column(column)?] {
            Target::Field(field) => Ok(field),
            _ => Err(InputError::new(format!("'{column}' is the record id")).into()),
        }
    }
}

/// Finds the collection that a column such as `customer_id` probably links to.
pub fn suggest_link<'c>(catalog: &'c Catalog, field: &Field) -> Option<&'c str> {
    if field.ty != Type::Int {
        return None;
    }
    let names = catalog.collections.iter().map(|c| c.name.as_str());
    names.into_iter().find(|name| is_name_of(&field.name, name))
}

/// Returns `true` when a column such as `customer_id` or `customer` has the name of a collection
/// such as `customers`.
pub(crate) fn is_name_of(column: &str, collection: &str) -> bool {
    const ENDS: [&str; 6] = ["_id", "_no", "_number", "_code", "_email", "_name"];
    let base = ENDS.iter().find_map(|end| column.strip_suffix(end)).unwrap_or(column);
    let one = match collection.strip_suffix("ies") {
        Some(start) => format!("{start}y"),
        None => collection.strip_suffix('s').unwrap_or(collection).to_owned(),
    };
    collection == base || one == base
}
