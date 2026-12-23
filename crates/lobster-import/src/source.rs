//! The content of a file as columns and rows.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;

use lobster_core::{Choices, ID, MAX_FIELDS, Type, clean_name};
use serde_json::{Map, Value as Json};

use crate::detect::{self, positive_id};
use crate::error::{Error, Result};

/// The import keeps the file in memory. A small part of a prepared file can need many times its
/// size, so the limits are for the file and for the cells.
const MAX_FILE: u64 = 256 << 20;
const MAX_CELLS: usize = 50_000_000;

/// The rows of a file. CSV cells are text, and JSON cells keep their type.
#[derive(Debug)]
pub struct Source {
    /// The column names, as valid field names.
    pub names: Vec<String>,
    /// Each row has one cell for each column.
    pub rows: Vec<Vec<Json>>,
    text_only: bool,
}

impl Source {
    /// Reads a `.csv`, `.json` or `.jsonl` file.
    pub fn read(path: &Path) -> Result<Self> {
        let extension = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
        match extension.to_lowercase().as_str() {
            "csv" => Self::read_csv(open(path)?),
            "json" => match serde_json::from_reader(open(path)?)? {
                Json::Array(records) => Self::from_records(records),
                record @ Json::Object(_) => Self::from_records(vec![record]),
                _ => Err(Error::Content("the file must contain an array of objects".into())),
            },
            "jsonl" | "ndjson" => {
                let mut records = Vec::new();
                for (i, line) in open(path)?.lines().enumerate() {
                    let line = line?;
                    if !line.trim().is_empty() {
                        let record = serde_json::from_str(&line);
                        records.push(record.map_err(|e| Error::Line { number: i + 1, source: e })?);
                    }
                }
                Self::from_records(records)
            }
            _ => Err(Error::Content("the file name must end with .csv, .json or .jsonl".into())),
        }
    }

    fn read_csv(file: impl Read) -> Result<Self> {
        let mut reader = csv::Reader::from_reader(file);
        let headers = reader.headers()?.clone();
        check_size(headers.len(), 0)?;
        // Some programs write a byte order mark before the first name.
        let names = headers.iter().map(|h| column_name(h.trim_start_matches('\u{feff}'))).collect();
        let cell = |text: &str| if text.is_empty() { Json::Null } else { Json::from(text) };
        let mut rows = Vec::new();
        for record in reader.records() {
            rows.push(record?.iter().map(cell).collect());
            check_size(headers.len(), rows.len())?;
        }
        Self { names, rows, text_only: true }.checked()
    }

    fn from_records(records: Vec<Json>) -> Result<Self> {
        let mut objects = Vec::with_capacity(records.len());
        for (i, record) in records.into_iter().enumerate() {
            let Json::Object(object) = record else {
                return Err(Error::Content(format!("record {} is not an object", i + 1)));
            };
            objects.push(object);
        }
        let mut positions: HashMap<String, usize> = HashMap::new();
        let mut names = Vec::new();
        for key in objects.iter().flat_map(Map::keys) {
            if !positions.contains_key(key) {
                positions.insert(key.clone(), names.len());
                names.push(column_name(key));
                check_size(names.len(), objects.len())?;
            }
        }
        let to_row = |object: Map<String, Json>| {
            let mut row = vec![Json::Null; names.len()];
            for (key, value) in object {
                row[positions[&key]] = value;
            }
            row
        };
        let rows = objects.into_iter().map(to_row).collect();
        Self { names, rows, text_only: false }.checked()
    }

    fn checked(self) -> Result<Self> {
        for (i, name) in self.names.iter().enumerate() {
            if self.names[..i].contains(name) {
                return Err(Error::Content(format!("two columns have the name '{name}'")));
            }
        }
        Ok(self)
    }

    /// Finds the most exact type that can hold all cells of a column without a loss.
    pub fn detect_type(&self, column: usize) -> Type {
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

fn open(path: &Path) -> Result<BufReader<impl Read>> {
    let file = File::open(path)?;
    let info = file.metadata()?;
    // A device or a pipe can give data without an end.
    if !info.is_file() {
        return Err(Error::Content("this is not a normal file".into()));
    }
    if info.len() > MAX_FILE {
        let limit = MAX_FILE >> 20;
        return Err(Error::Content(format!("the file is larger than {limit} MiB, split it first")));
    }
    // The file can grow after the check.
    Ok(BufReader::new(file.take(MAX_FILE)))
}

/// Stops before the rows need too much memory. Each JSON record can add new columns to all rows.
fn check_size(columns: usize, rows: usize) -> Result<()> {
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
    if text.trim().eq_ignore_ascii_case(ID) { ID.to_owned() } else { clean_name(text) }
}
