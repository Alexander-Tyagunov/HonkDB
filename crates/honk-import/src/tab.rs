//! A file as tabs of cells, before one row becomes the names of the columns.

use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;

use serde_json::Value as Json;

use crate::error::{Error, Result};
use crate::excel;
use crate::limits::Limits;
use crate::part::Part;
use crate::source::{Source, check_size, is_empty_row};
use crate::text::{self, usual_length};

/// The names are in one of the first rows.
const HEADER_ROWS: usize = 25;
const SAMPLE: usize = 100;

/// The file name extensions that an import can read.
pub const KINDS: [&str; 9] =
    ["xlsx", "xlsm", "xls", "csv", "tsv", "txt", "json", "jsonl", "ndjson"];

/// One table of a file: a sheet of Excel, or the complete content of another file.
#[derive(Debug)]
pub struct Tab {
    /// The name of the sheet, or of the file without its extension.
    pub name: String,
    /// The number of the row with the names, as Excel shows it. It is 0 for JSON.
    pub header: usize,
    /// The cells with an Excel error such as `#N/A`. The import reads them as empty.
    pub errors: usize,
    /// The separator of a text file.
    pub separator: Option<char>,
    content: Content,
}

#[derive(Debug)]
enum Content {
    /// Rows of any length.
    Cells {
        rows: Vec<Vec<Json>>,
        text_only: bool,
    },
    Records(Source),
}

/// Reads all tabs of a file.
pub fn read_tabs(path: &Path) -> Result<Vec<Tab>> {
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    read_tabs_of(Part::all(File::open(path)?)?, &name, extension)
}

/// Reads all tabs of an open file. `extension` selects the format, and `name` is the name of the tab
/// when the format has no names. Neither of them is used as a path.
pub fn read_tabs_of(file: Part, name: &str, extension: &str) -> Result<Vec<Tab>> {
    let name = name.to_owned();
    let tabs = match extension.to_lowercase().as_str() {
        "xlsx" | "xlsm" => excel::read_xlsx(check(file)?)?,
        "xls" => excel::read_xls(check(file)?)?,
        "csv" | "txt" => vec![text::read_csv(name, bytes(file)?, None)?],
        "tsv" => vec![text::read_csv(name, bytes(file)?, Some(b'\t'))?],
        "json" => {
            let records = match serde_json::from_str(&text::decode(bytes(file)?)?)? {
                Json::Array(records) => records,
                record @ Json::Object(_) => vec![record],
                _ => return Err(content("the file must contain an array of objects")),
            };
            vec![Tab::of_records(name, records)?]
        }
        "jsonl" | "ndjson" => {
            let mut records = Vec::new();
            for (i, line) in check(file)?.take(Limits::now().file).lines().enumerate() {
                let line = line?;
                if !line.trim().is_empty() {
                    let record = serde_json::from_str(&line);
                    records.push(record.map_err(|e| Error::Line { number: i + 1, cause: e })?);
                }
            }
            vec![Tab::of_records(name, records)?]
        }
        "ods" | "xlsb" | "numbers" => {
            return Err(content("open the file in its program and save it as .xlsx first"));
        }
        _ => {
            let kinds = KINDS.join(", .");
            return Err(content(&format!("the file name must end with one of .{kinds}")));
        }
    };
    if tabs.is_empty() {
        return Err(content("the file has no visible sheet with data"));
    }
    Ok(tabs)
}

fn content(text: &str) -> Error {
    Error::Content(text.to_owned())
}

fn check(file: Part) -> Result<BufReader<Part>> {
    // A device or a pipe can give data without an end.
    if !file.is_file()? {
        return Err(content("this is not a normal file"));
    }
    let most = Limits::now().file;
    if file.size() > most {
        let limit = most >> 20;
        return Err(Error::Content(format!("the file is larger than {limit} MiB, split it first")));
    }
    Ok(BufReader::new(file))
}

fn bytes(file: Part) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    check(file)?.read_to_end(&mut bytes)?;
    Ok(bytes)
}

impl Tab {
    /// Returns `None` for a sheet without a value.
    pub(crate) fn of_sheet(name: String, rows: Vec<Vec<Json>>, errors: usize) -> Option<Self> {
        if rows.iter().all(|row| is_empty_row(row)) {
            return None;
        }
        let header = find_header(&rows) + 1;
        let content = Content::Cells { rows, text_only: false };
        Some(Self { name, header, errors, separator: None, content })
    }

    pub(crate) fn of_text(name: String, rows: Vec<Vec<Json>>, separator: u8) -> Self {
        let lengths: Vec<usize> = rows.iter().take(SAMPLE).map(Vec::len).collect();
        let usual = usual_length(&lengths);
        // Some programs write a title before the table. It has fewer cells than the table, or
        // empty ones.
        let is_long = |row: &Vec<Json>| row.len() >= usual;
        let is_header = |row: &Vec<Json>| is_long(row) && filled(row) * 3 >= usual * 2;
        let sample = &rows[..lengths.len()];
        let header = sample.iter().position(is_header).or_else(|| sample.iter().position(is_long));
        let header = header.unwrap_or_default() + 1;
        let content = Content::Cells { rows, text_only: true };
        Self { name, header, errors: 0, separator: Some(separator.into()), content }
    }

    fn of_records(name: String, records: Vec<Json>) -> Result<Self> {
        let content = Content::Records(Source::from_records(records)?);
        Ok(Self { name, header: 0, errors: 0, separator: None, content })
    }

    /// The first rows as they are in the file, to select the one with the names.
    pub fn first_rows(&self, count: usize) -> &[Vec<Json>] {
        match &self.content {
            Content::Cells { rows, .. } => &rows[..rows.len().min(count)],
            Content::Records(_) => &[],
        }
    }

    /// The number of rows in the file, with the names and with empty rows.
    pub fn len(&self) -> usize {
        match &self.content {
            Content::Cells { rows, .. } => rows.len(),
            Content::Records(source) => source.rows.len(),
        }
    }

    /// Returns `true` when there is no row.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Makes a table. The row with the number `header` has the names, and the data starts below.
    pub fn source(&self, header: usize) -> Result<Source> {
        self.start(header, usize::MAX)
    }

    /// Makes a table with at most `most` rows, for a preview.
    pub(crate) fn start(&self, header: usize, most: usize) -> Result<Source> {
        let (rows, text_only) = match &self.content {
            Content::Records(source) => return Ok(source.start(most)),
            Content::Cells { rows, text_only } => (rows, *text_only),
        };
        let first = header.checked_sub(1).and_then(|i| rows.get(i));
        let Some(first) = first.filter(|row| !is_empty_row(row)) else {
            return Err(Error::Content(format!("row {header} has no names")));
        };
        let data = &rows[header..];
        let data = &data[..data.len().min(most)];
        // An empty column on the left or on the right of a table has no name and no data. This looks
        // at each cell one time: a file with one far cell has many columns and many rows.
        let mut is_used = Vec::new();
        if text_only {
            let numbers = data.iter().enumerate().map(|(i, row)| (header + i + 1, row));
            for (number, row) in numbers {
                if row.len() != first.len() {
                    let (cells, names) = (row.len(), first.len());
                    let error =
                        format!("line {number} has {cells} values, and there are {names} names");
                    return Err(Error::Content(error));
                }
            }
            is_used.resize(first.len(), true);
        } else {
            for row in data.iter().chain([first]) {
                if is_used.len() < row.len() {
                    is_used.resize(row.len(), false);
                }
                for (is_used, cell) in is_used.iter_mut().zip(row) {
                    *is_used |= !cell.is_null();
                }
            }
        }
        let columns: Vec<usize> = (0..is_used.len()).filter(|column| is_used[*column]).collect();
        check_size(columns.len(), data.len())?;
        let cell = |row: &Vec<Json>, column: &usize| row.get(*column).cloned().unwrap_or_default();
        let titles = columns.iter().map(|column| match cell(first, column) {
            Json::Null => format!("column {}", column + 1),
            Json::String(text) => text,
            other => other.to_string(),
        });
        let titles: Vec<String> = titles.collect();
        // A sheet often has empty rows, but a line with only separators is a record.
        let filled = data.iter().filter(|row| text_only || !is_empty_row(row));
        let rows = filled.map(|row| columns.iter().map(|column| cell(row, column)).collect());
        Ok(Source::new(titles.iter().map(String::as_str), rows.collect(), text_only))
    }
}

fn filled(row: &[Json]) -> usize {
    row.iter().filter(|cell| !cell.is_null()).count()
}

/// Finds the row with the names: many different texts, with data below. Rows above it are often a
/// title or a date of the report.
fn find_header(rows: &[Vec<Json>]) -> usize {
    let widest = rows.iter().take(SAMPLE).map(|row| filled(row)).max().unwrap_or_default();
    let is_header = |i: &usize| {
        let row = &rows[*i];
        let texts: Vec<&str> = row.iter().filter_map(Json::as_str).collect();
        let is_different = texts.iter().enumerate().all(|(i, text)| !texts[..i].contains(text));
        // A few columns can be without a name.
        texts.len() == filled(row)
            && is_different
            && texts.len() * 3 >= widest * 2
            && rows.get(i + 1).is_some_and(|next| filled(next) > 0)
    };
    let last = rows.len().min(HEADER_ROWS);
    let first = rows.iter().position(|row| !is_empty_row(row)).unwrap_or_default();
    (0..last).find(is_header).unwrap_or(first)
}
