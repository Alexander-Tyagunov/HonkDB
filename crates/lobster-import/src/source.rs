//! The content of a file as columns and rows.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use lobster_core::{Choices, ID, InputError, MAX_FIELDS, Type, clean_name};
use serde_json::{Map, Value as Json};

use crate::detect::{self, positive_id};
use crate::error::{Error, Result};

/// The import keeps the file in memory. A small part of a prepared file can need many times its
/// size, so the limits are for the file and for the cells.
pub(crate) const MAX_FILE: u64 = 256 << 20;
/// The most bytes of a name, with room for a number after it.
const MAX_NAME: usize = 90;
pub(crate) const MAX_CELLS: usize = 50_000_000;

/// The rows of a file. CSV cells are text, and JSON cells keep their type.
#[derive(Clone, Debug)]
pub struct Source {
    /// The column names, as valid field names.
    pub names: Vec<String>,
    /// Each row has one cell for each column.
    pub rows: Vec<Vec<Json>>,
    /// The types that a step set, or `None` to find the type from the cells.
    pub(crate) types: Vec<Option<Type>>,
    pub(crate) text_only: bool,
    /// Stops the patterns in the steps when somebody sets it.
    pub(crate) stop: Option<Arc<AtomicBool>>,
}

impl Source {
    /// Reads the first table of a file, see [`crate::read_tabs`].
    pub fn read(path: &Path) -> Result<Self> {
        let tabs = crate::read_tabs(path)?;
        tabs[0].source(tabs[0].header)
    }

    /// Makes a table. Each row must have one cell for each title.
    pub(crate) fn new<'t>(
        titles: impl Iterator<Item = &'t str>,
        rows: Vec<Vec<Json>>,
        text_only: bool,
    ) -> Self {
        let mut names: Vec<String> = Vec::new();
        let mut seen = HashSet::new();
        for title in titles {
            let name = column_name(title);
            let mut unique = name.clone();
            let mut number = 1;
            while !seen.insert(unique.clone()) {
                number += 1;
                unique = format!("{name}_{number}");
            }
            names.push(unique);
        }
        let types = vec![None; names.len()];
        Self { names, rows, types, text_only, stop: None }
    }

    pub(crate) fn from_records(records: Vec<Json>) -> Result<Self> {
        let mut objects = Vec::with_capacity(records.len());
        for (i, record) in records.into_iter().enumerate() {
            let Json::Object(object) = record else {
                return Err(Error::Content(format!("record {} is not an object", i + 1)));
            };
            objects.push(object);
        }
        let mut positions: HashMap<String, usize> = HashMap::new();
        for key in objects.iter().flat_map(Map::keys) {
            if !positions.contains_key(key) {
                positions.insert(key.clone(), positions.len());
                check_size(positions.len(), objects.len())?;
            }
        }
        let mut titles = vec![""; positions.len()];
        for (key, position) in &positions {
            titles[*position] = key;
        }
        let to_row = |object: Map<String, Json>| {
            let mut row = vec![Json::Null; positions.len()];
            for (key, value) in object {
                row[positions[&key]] = value;
            }
            row
        };
        let rows = objects.into_iter().map(to_row).collect();
        Ok(Self::new(titles.into_iter(), rows, false))
    }

    /// Finds a column by name.
    pub fn column(&self, name: &str) -> Result<usize> {
        let found = self.names.iter().position(|known| known == name);
        found.ok_or_else(|| {
            InputError::unknown("column", name, self.names.iter().map(String::as_str)).into()
        })
    }

    /// A table with only the first rows.
    pub(crate) fn start(&self, most: usize) -> Self {
        let rows = &self.rows[..self.rows.len().min(most)];
        Self {
            names: self.names.clone(),
            rows: rows.to_vec(),
            types: self.types.clone(),
            text_only: self.text_only,
            stop: self.stop.clone(),
        }
    }

    /// A table with only one of the columns.
    pub(crate) fn clone_column(&self, name: &str) -> Result<Self> {
        let column = self.column(name)?;
        Ok(Self {
            names: vec![name.to_owned()],
            rows: self.rows.iter().map(|row| vec![row[column].clone()]).collect(),
            types: vec![self.types[column].clone()],
            text_only: self.text_only,
            stop: self.stop.clone(),
        })
    }

    pub(crate) fn clear_column(&mut self, name: &str) -> Result<()> {
        let column = self.column(name)?;
        for row in &mut self.rows {
            row[column] = Json::Null;
        }
        Ok(())
    }

    /// Finds the most exact type that can hold all cells of a column without a loss.
    pub fn detect_type(&self, column: usize) -> Type {
        if let Some(ty) = &self.types[column] {
            return ty.clone();
        }
        detect::detect_type(self.rows.iter().map(|row| &row[column]), self.text_only)
    }

    /// Makes a list of choices from the texts of a column, in the order of the file.
    ///
    /// Returns `None` when the column has no text, a value that is not a text, more than `most`
    /// different texts, or a text that cannot be a choice.
    pub fn choices(&self, column: usize, most: usize) -> Option<Choices> {
        let (mut seen, mut names) = (HashSet::new(), Vec::new());
        for cell in self.rows.iter().map(|row| &row[column]).filter(|cell| !cell.is_null()) {
            let name = cell.as_str()?;
            if seen.insert(name) {
                names.push(name);
                if names.len() > most {
                    return None;
                }
            }
        }
        Choices::new(names).ok()
    }

    /// Returns `true` when each cell of a column is empty or can be a record id.
    pub fn has_valid_ids(&self, column: usize) -> bool {
        self.rows.iter().all(|row| row[column].is_null() || positive_id(&row[column]).is_some())
    }
}

/// Stops before the rows need too much memory. Each JSON record can add new columns to all rows.
pub(crate) fn check_size(columns: usize, rows: usize) -> Result<()> {
    if columns > MAX_FIELDS {
        return Err(Error::Content(format!("the file has more than {MAX_FIELDS} columns")));
    }
    if columns.saturating_mul(rows) > MAX_CELLS {
        return Err(Error::Content("the file has too many cells, split it first".into()));
    }
    Ok(())
}

/// Changes a column name of a file to a field name.
pub fn column_name(text: &str) -> String {
    if text.trim().eq_ignore_ascii_case(ID) {
        return ID.to_owned();
    }
    let mut name = clean_name(text);
    // Excel often has a sentence as a title, and a field name has at most 100 bytes.
    while name.len() > MAX_NAME {
        name.pop();
    }
    name.trim_end_matches('_').to_owned()
}

pub(crate) fn is_empty_row(row: &[Json]) -> bool {
    row.iter().all(Json::is_null)
}
