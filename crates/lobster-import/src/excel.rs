//! Reads the sheets of an Excel file.
//!
//! The file can come from anybody. A small file can unpack to a very large one, so this module
//! measures the unpacked size first, and counts the cells and the text while it reads.

use std::io::{self, BufReader, Read, Seek};
use std::panic::{AssertUnwindSafe, catch_unwind};

use calamine::{
    Data, DataRef, Dimensions, ExcelDateTime, Reader, SheetType, SheetVisible, Xls, XlsOptions,
    Xlsx,
};
use serde_json::{Number, Value as Json};
use zip::ZipArchive;

use crate::error::{Error, Result};
use crate::limits::Limits as Most;
use crate::part::Part;
use crate::tab::Tab;

/// The most unpacked bytes of the part that stays in memory.
const MAX_SHARED: u64 = 256 << 20;
/// The old format has no limit for its texts, so its file must be small.
const MAX_XLS: u64 = 32 << 20;
const MAX_XLS_CELLS: usize = 10_000_000;
const MAX_ROWS: u32 = 1_048_576;
const MAX_COLUMNS: u32 = 16_384;
/// More empty rows between two cells are a mistake, or an attack: one cell in the last row makes a
/// million rows, and each step of the import goes through all of them.
const MAX_GAP: usize = 100_000;

type Input = BufReader<Part>;

/// Reads the visible sheets that have content.
pub fn read_xlsx(file: Input) -> Result<Vec<Tab>> {
    guard(|| read_new(file))
}

/// Reads a file of Excel 97 to 2003.
pub fn read_xls(file: Input) -> Result<Vec<Tab>> {
    guard(|| read_old(file))
}

/// The library can panic at a damaged file, above all at an old one. That must not end the program.
/// All data of the reader goes away with the panic, so nothing stays half done.
fn guard(read: impl FnOnce() -> Result<Vec<Tab>>) -> Result<Vec<Tab>> {
    catch_unwind(AssertUnwindSafe(read)).unwrap_or_else(|_| Err(failed("it is damaged")))
}

fn read_new(mut file: Input) -> Result<Vec<Tab>> {
    // A file with a password is not a ZIP file, and the reader has a clear error for it.
    if let Ok(mut archive) = ZipArchive::new(&mut file) {
        measure(&mut archive)?;
    }
    file.rewind()?;
    let mut book: Xlsx<_> = Xlsx::new(file).map_err(failed)?;
    let mut limits = Limits::default();
    let mut tabs = Vec::new();
    for name in sheets(&book) {
        let mut grid = Grid::default();
        {
            let mut cells = book.worksheet_cells_reader(&name).map_err(failed)?;
            while let Some(cell) = cells.next_cell().map_err(failed)? {
                let position = cell.get_position();
                let value = match cell.get_value() {
                    DataRef::SharedString(text) => limits.text(text)?,
                    other => limits.cell(&Data::from(other.clone()), &mut grid.errors)?,
                };
                grid.put(position, value, &mut limits)?;
            }
        }
        let merged = book.merge_cells_by_sheet_name(&name).map_err(failed)?;
        grid.fill(&merged, &mut limits)?;
        tabs.extend(grid.into_tab(name));
    }
    Ok(tabs)
}

fn read_old(file: Input) -> Result<Vec<Tab>> {
    if file.get_ref().size() > MAX_XLS {
        let limit = MAX_XLS >> 20;
        let error = format!("an .xls file can have at most {limit} MiB, save it as .xlsx");
        return Err(Error::Content(error));
    }
    let mut options = XlsOptions::default();
    options.max_cells = MAX_XLS_CELLS;
    let mut book = Xls::new_with_options(file, options).map_err(failed)?;
    let mut limits = Limits::default();
    let mut tabs = Vec::new();
    for name in sheets(&book) {
        let range = book.worksheet_range(&name).map_err(failed)?;
        let mut grid = Grid::default();
        let (top, left) = range.start().unwrap_or_default();
        for (row, column, cell) in range.used_cells() {
            let value = limits.cell(cell, &mut grid.errors)?;
            grid.put((top + row as u32, left + column as u32), value, &mut limits)?;
        }
        let merged = book.merge_cells_by_sheet_name(&name).map_err(failed)?;
        grid.fill(&merged, &mut limits)?;
        tabs.extend(grid.into_tab(name));
    }
    Ok(tabs)
}

fn sheets<R: Read + Seek>(book: &impl Reader<R>) -> Vec<String> {
    let sheets = book.sheets_metadata().iter();
    let data =
        sheets.filter(|s| s.typ == SheetType::WorkSheet && s.visible == SheetVisible::Visible);
    data.map(|sheet| sheet.name.clone()).collect()
}

/// Unpacks all parts and throws them away. The sizes that the file tells can be wrong.
fn measure(archive: &mut ZipArchive<&mut Input>) -> Result<()> {
    let mut left = Most::now().unpacked;
    for i in 0..archive.len() {
        let part = archive.by_index(i).map_err(failed)?;
        // The reader streams a sheet, and keeps the other parts.
        let is_sheet = part.name().is_ok_and(|name| name.contains("worksheets/"));
        let limit = if is_sheet { left } else { left.min(MAX_SHARED) };
        let size = io::copy(&mut part.take(limit + 1), &mut io::sink())?;
        if size > limit {
            return Err(Error::Content("the file unpacks to too much data, split it first".into()));
        }
        left -= size;
    }
    Ok(())
}

fn failed(error: impl std::fmt::Display) -> Error {
    Error::Content(format!("the Excel file cannot be read: {error}"))
}

/// What all sheets of a file used until now.
#[derive(Default)]
struct Limits {
    cells: usize,
    text: usize,
}

impl Limits {
    fn text(&mut self, text: &str) -> Result<Json> {
        self.text = self.text.saturating_add(text.len());
        // Many cells can use the same text of the file.
        if self.text > Most::now().text {
            return Err(Error::Content("the file has too much text, split it first".into()));
        }
        Ok(if text.is_empty() { Json::Null } else { Json::from(text) })
    }

    fn cell(&mut self, cell: &Data, errors: &mut usize) -> Result<Json> {
        Ok(match cell {
            Data::Empty => Json::Null,
            Data::Error(_) => {
                *errors += 1;
                Json::Null
            }
            Data::Bool(value) => Json::Bool(*value),
            Data::Int(value) => Json::from(*value),
            Data::Float(value) => number(*value),
            Data::DateTime(time) => Json::from(date(time)),
            Data::String(text) | Data::DateTimeIso(text) | Data::DurationIso(text) => {
                self.text(text)?
            }
        })
    }

    /// Adds the cells that a row needs. Empty ones use memory too.
    fn grow(&mut self, cells: usize) -> Result<()> {
        self.cells = self.cells.saturating_add(cells);
        if self.cells > Most::now().cells {
            return Err(Error::Content("the file has too many cells, split it first".into()));
        }
        Ok(())
    }
}

/// Excel stores each number as a float.
fn number(value: f64) -> Json {
    const EXACT: f64 = 9_007_199_254_740_992.0;
    if value.fract() == 0.0 && value.abs() < EXACT {
        return Json::from(value as i64);
    }
    Number::from_f64(value).map_or(Json::Null, Json::Number)
}

/// Excel stores a date as a number of days. A date without a time is only a date.
fn date(time: &ExcelDateTime) -> String {
    let (year, month, day, hour, minute, second, _) = time.to_ymd_hms_milli();
    if time.is_duration() {
        let seconds = (time.as_f64() * 86_400.0).round() as i64;
        let sign = if seconds < 0 { "-" } else { "" };
        let seconds = seconds.unsigned_abs();
        let (hours, minutes) = (seconds / 3600, seconds / 60 % 60);
        return format!("{sign}{hours:02}:{minutes:02}:{:02}", seconds % 60);
    }
    let clock = format!("{hour:02}:{minute:02}:{second:02}");
    match time.as_f64() {
        day if (0.0..1.0).contains(&day) => clock,
        _ if clock == "00:00:00" => format!("{year:04}-{month:02}-{day:02}"),
        _ => format!("{year:04}-{month:02}-{day:02}T{clock}"),
    }
}

/// The cells of one sheet. Rows can have different lengths until the end.
#[derive(Default)]
struct Grid {
    rows: Vec<Vec<Json>>,
    errors: usize,
}

impl Grid {
    fn put(&mut self, at: (u32, u32), value: Json, limits: &mut Limits) -> Result<()> {
        if value.is_null() {
            return Ok(());
        }
        if at.0 >= MAX_ROWS || at.1 >= MAX_COLUMNS {
            return Err(Error::Content("a cell is outside of the sheet".into()));
        }
        let (row, column) = (at.0 as usize, at.1 as usize);
        if self.rows.len() <= row {
            let gap = row - self.rows.len();
            if gap > MAX_GAP {
                let number = row + 1;
                let error = format!(
                    "row {number} is after {gap} empty rows, delete the empty rows or this row"
                );
                return Err(Error::Content(error));
            }
            limits.grow(gap + 1)?;
            self.rows.resize_with(row + 1, Vec::new);
        }
        let cells = &mut self.rows[row];
        if cells.len() <= column {
            limits.grow(column + 1 - cells.len())?;
            cells.resize(column + 1, Json::Null);
        }
        cells[column] = value;
        Ok(())
    }

    /// Gives each part of a merged cell the value of the first part, which is the only one in the
    /// file.
    fn fill(&mut self, merged: &[Dimensions], limits: &mut Limits) -> Result<()> {
        let height = self.rows.len() as u32;
        let width = self.rows.iter().map(Vec::len).max().unwrap_or_default() as u32;
        for area in merged {
            let (top, left) = area.start;
            let value = self.rows.get(top as usize).and_then(|row| row.get(left as usize));
            let Some(value) = value.filter(|value| !value.is_null()).cloned() else { continue };
            // A prepared file can repeat the same area many times.
            for row in top..area.end.0.saturating_add(1).min(height) {
                for column in left..area.end.1.saturating_add(1).min(width) {
                    limits.grow(1)?;
                    if let Json::String(text) = &value {
                        limits.text(text)?;
                    }
                    self.put((row, column), value.clone(), limits)?;
                }
            }
        }
        Ok(())
    }

    fn into_tab(self, name: String) -> Option<Tab> {
        Tab::of_sheet(name, self.rows, self.errors)
    }
}
