//! Writes rows as a CSV, Excel or JSON file.

use std::fmt;
use std::io::Write;
use std::path::Path;
use std::str::FromStr;

use lobster_core::{
    Column, InputError, Params, QueryOptions, QueryResult, Snapshot, Type, Value, Zone,
    write_json_text,
};
use rust_xlsxwriter::{ExcelDateTime, Format as CellFormat, Workbook, Worksheet, XlsxError};
use serde_json::Value as Json;

use crate::clean::to_cell;
use crate::error::{Error, Result};
use crate::source::{Source, check_size};
use crate::steps::Step;

/// The rows of a sheet, without the one with the names.
const MAX_SHEET_ROWS: usize = 1_048_575;
const MAX_SHEET_COLUMNS: usize = 16_384;
/// Excel counts the characters of a cell as UTF-16.
const MAX_CELL: usize = 32_767;
/// Excel shows numbers with 15 digits.
const MAX_DIGITS: usize = 15;
/// The longest name of a sheet.
const MAX_SHEET_NAME: usize = 31;
/// The records that one query reads.
const BATCH: usize = 10_000;

/// A kind of file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    /// Text with commas.
    Csv,
    /// An Excel workbook.
    Excel,
    /// One array of objects.
    Json,
    /// One JSON object in each line.
    JsonLines,
}

impl FileKind {
    /// All kinds.
    pub const ALL: [Self; 4] = [Self::Excel, Self::Csv, Self::Json, Self::JsonLines];

    /// The extension of a file name.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Excel => "xlsx",
            Self::Json => "json",
            Self::JsonLines => "jsonl",
        }
    }

    /// Finds the kind for a file name.
    pub fn of(path: &Path) -> Option<Self> {
        path.extension()?.to_str()?.parse().ok()
    }
}

impl fmt::Display for FileKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.extension())
    }
}

impl FromStr for FileKind {
    type Err = InputError;

    fn from_str(text: &str) -> std::result::Result<Self, InputError> {
        let text = text.to_lowercase();
        let found = Self::ALL.into_iter().find(|kind| kind.extension() == text);
        found.ok_or_else(|| {
            InputError::unknown("kind of file", &text, Self::ALL.map(Self::extension))
        })
    }
}

/// Writes one table row by row.
pub struct TableWriter {
    columns: Vec<Column>,
    rows: usize,
    output: Output,
}

enum Output {
    Csv(csv::Writer<Box<dyn Write + Send>>),
    Excel(Box<Workbook>, Formats),
    Json { out: Box<dyn Write + Send>, is_lines: bool },
}

struct Formats {
    date: CellFormat,
    time: CellFormat,
}

impl TableWriter {
    /// Starts a file. `name` is the name of the sheet in Excel.
    pub fn new(
        out: impl Write + Send + 'static,
        kind: FileKind,
        name: &str,
        columns: Vec<Column>,
    ) -> Result<Self> {
        let mut out: Box<dyn Write + Send> = Box::new(out);
        let output = match kind {
            FileKind::Csv => {
                // The library can only quote for one separator, so `quoted` does it.
                let mut csv =
                    csv::WriterBuilder::new().quote_style(csv::QuoteStyle::Never).from_writer(out);
                let names = columns.iter().map(|column| guarded(column.name.clone()));
                csv.write_record(names.map(quoted))?;
                Output::Csv(csv)
            }
            FileKind::Excel => {
                if columns.len() > MAX_SHEET_COLUMNS {
                    return Err(limit(format!("a sheet can have {MAX_SHEET_COLUMNS} columns")));
                }
                let mut book = Workbook::new();
                book.save_to_writer_start(out)?;
                let sheet = book.add_worksheet_with_low_memory_streaming()?;
                start_sheet(sheet, name, &columns)?;
                let date = CellFormat::new().set_num_format("yyyy-mm-dd");
                let time = CellFormat::new().set_num_format("yyyy-mm-dd hh:mm:ss");
                Output::Excel(Box::new(book), Formats { date, time })
            }
            FileKind::Json => {
                out.write_all(b"[")?;
                Output::Json { out, is_lines: false }
            }
            FileKind::JsonLines => Output::Json { out, is_lines: true },
        };
        Ok(Self { columns, rows: 0, output })
    }

    /// Writes a row with one value for each column.
    pub fn row(&mut self, row: &[Value<'_>]) -> Result<()> {
        match &mut self.output {
            Output::Csv(csv) => csv.write_record(row.iter().map(csv_text).map(quoted))?,
            Output::Excel(book, formats) => {
                if self.rows == MAX_SHEET_ROWS {
                    return Err(limit(format!("a sheet can have {MAX_SHEET_ROWS} records")));
                }
                let sheet = book.worksheet_from_index(0)?;
                let line = u32::try_from(self.rows + 1).unwrap_or(u32::MAX);
                for (i, value) in (0_u16..).zip(row) {
                    write_cell(sheet, (line, i), value, formats)?;
                }
            }
            Output::Json { out, is_lines } => {
                let mut line = String::new();
                if !*is_lines {
                    line.push_str(if self.rows == 0 { "\n" } else { ",\n" });
                }
                for (i, (column, value)) in self.columns.iter().zip(row).enumerate() {
                    line.push(if i == 0 { '{' } else { ',' });
                    write_json_text(&column.name, &mut line);
                    line.push(':');
                    value.write_exact_json(&column.ty, &mut line);
                }
                line.push('}');
                if *is_lines {
                    line.push('\n');
                }
                out.write_all(line.as_bytes())?;
            }
        }
        self.rows += 1;
        Ok(())
    }

    /// Writes the end of the file, and returns the number of rows.
    pub fn finish(self) -> Result<usize> {
        match self.output {
            Output::Csv(mut csv) => csv.flush()?,
            Output::Excel(mut book, _) => {
                book.save_to_writer_finish()?;
            }
            Output::Json { mut out, is_lines } => {
                if !is_lines {
                    out.write_all(b"\n]\n")?;
                }
                out.flush()?;
            }
        }
        Ok(self.rows)
    }
}

fn limit(text: String) -> Error {
    let hint = "export fewer records with a query, or write a csv file";
    InputError::new(text).hint(hint).into()
}

fn start_sheet(sheet: &mut Worksheet, name: &str, columns: &[Column]) -> Result<()> {
    // Excel does not permit these signs in the name of a sheet.
    let clean = |c: char| if "[]:*?/\\'".contains(c) || c.is_control() { ' ' } else { c };
    let name: String = name.chars().map(clean).take(MAX_SHEET_NAME).collect();
    let name = if name.trim().is_empty() { "Data" } else { name.trim() };
    // Some names are not permitted, for example "History". The name of the library is good then.
    let _ = sheet.set_name(name);
    let bold = CellFormat::new().set_bold();
    sheet.set_freeze_panes(1, 0)?;
    for (i, column) in (0_u16..).zip(columns) {
        let width: f64 = match column.ty {
            Type::Date => 12.0,
            Type::Timestamp => 20.0,
            Type::String | Type::Json => 28.0,
            _ => 14.0,
        };
        sheet.set_column_width(i, width.max(column.name.chars().count() as f64 + 2.0).min(60.0))?;
    }
    for (i, column) in (0_u16..).zip(columns) {
        sheet.write_string_with_format(0, i, &column.name, &bold)?;
    }
    Ok(())
}

/// Text is always text in the sheet, so Excel does not read it as a formula.
fn write_cell(
    sheet: &mut Worksheet,
    (row, column): (u32, u16),
    value: &Value<'_>,
    formats: &Formats,
) -> Result<()> {
    let has_all_digits = |text: &str| text.bytes().filter(u8::is_ascii_digit).count() <= MAX_DIGITS;
    match value {
        Value::Null => return Ok(()),
        Value::Bool(value) => {
            sheet.write_boolean(row, column, *value)?;
            return Ok(());
        }
        Value::Float(number) if number.is_finite() => {
            sheet.write_number(row, column, *number)?;
            return Ok(());
        }
        Value::Int(_) | Value::Decimal(_) if has_all_digits(&value.to_string()) => {
            sheet.write_number(row, column, value.as_f64().unwrap_or_default())?;
            return Ok(());
        }
        Value::Date(date) => {
            if let Some(date) = excel_time(&date.to_string()) {
                sheet.write_datetime_with_format(row, column, &date, &formats.date)?;
                return Ok(());
            }
        }
        Value::Timestamp(time) => {
            if let Some(time) = excel_time(time.to_string().trim_end_matches('Z')) {
                sheet.write_datetime_with_format(row, column, &time, &formats.time)?;
                return Ok(());
            }
        }
        _ => {}
    }
    let text = plain_text(value);
    if text.encode_utf16().count() > MAX_CELL {
        let error = format!("record {row} has a text that is longer than {MAX_CELL} characters");
        return Err(InputError::new(error).hint("write a csv or json file").into());
    }
    sheet.write_string(row, column, text)?;
    Ok(())
}

/// Excel knows no dates before 1900. They stay text.
fn excel_time(text: &str) -> Option<ExcelDateTime> {
    ExcelDateTime::parse_from_str(text).ok()
}

/// The text of a value without quotes. JSON and files keep their JSON form.
fn plain_text(value: &Value<'_>) -> String {
    match value {
        Value::Null => String::new(),
        Value::Json(_) | Value::File(_) => {
            let mut text = String::new();
            value.write_json(&mut text);
            text
        }
        other => other.to_string(),
    }
}

fn csv_text(value: &Value<'_>) -> String {
    let text = plain_text(value);
    match value {
        Value::Str(_) | Value::Choice(..) | Value::Json(_) | Value::File(_) => guarded(text),
        // A number can start with a minus, and it is not a formula.
        _ => text,
    }
}

/// A program for tables runs a CSV text such as `=HYPERLINK(...)` as a formula. A quote before
/// it makes it text.
///
/// A phone number such as `+46 70 123` stays as it is, because it has nothing to run.
fn guarded(text: String) -> String {
    if !starts_like_formula(&text) {
        return text;
    }
    let is_harmless = text
        .trim_start_matches(' ')
        .strip_prefix(['+', '-'])
        .is_some_and(|rest| rest.bytes().all(|b| b.is_ascii_digit() || matches!(b, b' ' | b'.')));
    if is_harmless { text } else { format!("'{text}") }
}

/// Says if a program for tables can read the start of a CSV text as a formula, also when only digits
/// come after the sign.
///
/// A program can skip spaces and signs that nobody sees, and read a sign of full width as the usual
/// one.
pub fn starts_like_formula(text: &str) -> bool {
    let is_skipped = |c: char| {
        c.is_whitespace()
            || c.is_control()
            || matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}')
            || matches!(c, '\u{2060}'..='\u{206f}' | '\u{feff}')
    };
    let start = text.trim_start_matches(is_skipped);
    start.starts_with(['=', '+', '-', '@', '＝', '＋', '－', '＠'])
        || text.starts_with(['\t', '\r', '\n'])
}

/// Puts quotes around a cell that needs them, also for a semicolon or a tab: a program for tables can
/// split a file there, and `a;=1+1` would give a cell with a formula.
///
/// This helps only in the first column. After a comma, such a program is already in the middle of
/// its cell, and does not take the quote as the start of one.
fn quoted(text: String) -> String {
    if !text.contains(['"', ',', ';', '\t', '\r', '\n']) {
        return text;
    }
    format!("\"{}\"", text.replace('"', "\"\""))
}

/// What to export: a collection or a query, and the steps that change it.
#[derive(Clone, Debug)]
pub struct Export {
    /// The name of a collection, or a query.
    pub query: String,
    /// The values for the names with a `$` in the query.
    pub params: Params,
    /// The time zone of the query and of the steps. Without it, they use the one of the database.
    pub zone: Option<Zone>,
    /// The steps, as in an import.
    pub steps: Vec<Step>,
    /// The kind of the file.
    pub kind: FileKind,
}

impl Export {
    /// Writes the file. One snapshot gives consistent data.
    ///
    /// `progress` gets the number of rows that are done. The export stops when it returns `false`.
    pub fn run(
        &self,
        snapshot: &Snapshot,
        out: impl Write + Send + 'static,
        mut progress: impl FnMut(usize) -> bool,
    ) -> Result<usize> {
        let name = self.query.split('|').next().unwrap_or_default().trim();
        let mut batches = Batches::new(snapshot, self);
        let first = batches.next()?;
        if !self.steps.is_empty() {
            let zone = self.zone_in(snapshot)?;
            let mut table = Source::from_result(&first)?;
            while let Some(batch) = batches.more()? {
                table.add_rows(&batch)?;
            }
            table.clean(&self.steps, zone)?;
            return write_table(
                &table,
                zone,
                TableWriter::new(out, self.kind, name, table.typed_columns())?,
                progress,
            );
        }
        let mut columns = first.columns.clone();
        let names = columns.iter().map(|column| column.name.as_str());
        let names = Source::new(names, Vec::new(), false).names;
        for (column, name) in columns.iter_mut().zip(names) {
            column.name = name;
        }
        let mut writer = TableWriter::new(out, self.kind, name, columns)?;
        let mut batch = Some(first);
        while let Some(result) = batch {
            for row in &result.rows {
                writer.row(row)?;
            }
            if !progress(writer.rows) {
                return Err(Error::Stopped);
            }
            batch = batches.more()?;
        }
        writer.finish()
    }

    /// The first rows with the steps, for a preview.
    pub fn preview(&self, snapshot: &Snapshot, rows: usize) -> Result<Source> {
        let options = QueryOptions { max_rows: rows, ..self.options() };
        self.preview_of(&snapshot.query(&self.query, &options)?, self.zone_in(snapshot)?)
    }

    fn options(&self) -> QueryOptions {
        QueryOptions { params: self.params.clone(), zone: self.zone, ..QueryOptions::default() }
    }

    fn zone_in(&self, snapshot: &Snapshot) -> Result<Zone> {
        Ok(self.zone.map_or_else(|| snapshot.catalog().zone(), Ok)?)
    }

    /// The same for the first rows of the query, when the database is on another computer.
    pub fn preview_of(&self, rows: &QueryResult, zone: Zone) -> Result<Source> {
        let mut table = Source::from_result(rows)?;
        table.clean(&self.steps, zone)?;
        Ok(table)
    }
}

/// Writes a file from the rows of a server, which writes its values as `/v1` does. Without steps, it
/// keeps only one row in the memory.
pub fn write_rows(
    mut columns: Vec<Column>,
    rows: impl Iterator<Item = Result<Vec<Json>>>,
    steps: &[Step],
    zone: Zone,
    writer: impl FnOnce(Vec<Column>) -> Result<TableWriter>,
) -> Result<usize> {
    let names = columns.iter().map(|column| column.name.as_str());
    let mut table = Source::new(names, Vec::new(), false);
    let width = columns.len();
    let rows = rows.map(|row| match row {
        Ok(row) if row.len() != width => Err(Error::Content("a row is not complete".into())),
        row => row,
    });
    if !steps.is_empty() {
        table.types = columns.into_iter().map(|column| Some(column.ty)).collect();
        for row in rows {
            check_size(width, table.rows.len() + 1)?;
            table.rows.push(row?);
        }
        table.clean(steps, zone)?;
        let columns = table.typed_columns();
        return write_table(&table, zone, writer(columns)?, |_| true);
    }
    for (column, name) in columns.iter_mut().zip(table.names) {
        column.name = name;
    }
    let mut writer = writer(columns.clone())?;
    for row in rows {
        let row = row?;
        let values = row.iter().zip(&columns);
        let values = values.map(|(cell, column)| Value::from_json(cell, &column.ty, zone));
        writer.row(&values.collect::<std::result::Result<Vec<_>, _>>()?)?;
    }
    writer.finish()
}

fn write_table(
    table: &Source,
    zone: Zone,
    mut writer: TableWriter,
    mut progress: impl FnMut(usize) -> bool,
) -> Result<usize> {
    let columns = writer.columns.clone();
    let mut values = Vec::new();
    for row in &table.rows {
        if writer.rows.is_multiple_of(BATCH) && !progress(writer.rows) {
            return Err(Error::Stopped);
        }
        values.clear();
        for (cell, column) in row.iter().zip(&columns) {
            values.push(match column.ty {
                // A file is only its description here, and JSON cannot become a file again.
                Type::File => Value::Json(cell.to_string().into()),
                // An old record can have more levels than a new one, and it must come out too.
                Type::Json if !cell.is_null() => Value::Json(cell.to_string().into()),
                _ => Value::from_json(cell, &column.ty, zone)?,
            });
        }
        writer.row(&values)?;
    }
    writer.finish()
}

/// Reads a collection in parts, so that a large one does not need much memory. A query gives all
/// its rows in one part.
struct Batches<'s> {
    snapshot: &'s Snapshot,
    query: &'s str,
    options: QueryOptions,
    is_collection: bool,
    last: i64,
    is_done: bool,
}

impl<'s> Batches<'s> {
    fn new(snapshot: &'s Snapshot, export: &'s Export) -> Self {
        let (query, options) = (export.query.trim(), export.options());
        let is_collection = snapshot.catalog().collection(query).is_ok();
        Self { snapshot, query, options, is_collection, last: 0, is_done: false }
    }

    fn next(&mut self) -> Result<QueryResult> {
        let Self { query, last, .. } = self;
        let text = if self.is_collection {
            format!("{query} | where id > {last} | sort id | take {BATCH}")
        } else {
            (*query).to_owned()
        };
        let result = self.snapshot.query(&text, &self.options)?;
        match result.rows.last().map(|row| &row[0]) {
            Some(Value::Int(id)) if self.is_collection && result.rows.len() == BATCH => {
                self.last = *id;
            }
            _ => self.is_done = true,
        }
        Ok(result)
    }

    fn more(&mut self) -> Result<Option<QueryResult>> {
        if self.is_done { Ok(None) } else { self.next().map(Some) }
    }
}

impl Source {
    /// Makes a table from the result of a query.
    pub fn from_result(result: &QueryResult) -> Result<Self> {
        // `customer.name` becomes `customer_name`, as in an import of the file.
        let names = result.columns.iter().map(|column| column.name.as_str());
        let mut table = Self::new(names, Vec::new(), false);
        table.types = result.columns.iter().map(|column| Some(column.ty.clone())).collect();
        table.add_rows(result)?;
        Ok(table)
    }

    fn add_rows(&mut self, result: &QueryResult) -> Result<()> {
        check_size(self.names.len(), self.rows.len() + result.rows.len())?;
        self.rows.extend(result.rows.iter().map(|row| row.iter().map(to_cell).collect()));
        Ok(())
    }
}

impl From<XlsxError> for Error {
    fn from(error: XlsxError) -> Self {
        match error {
            XlsxError::IoError(error) => Self::Io(error),
            other => Self::Content(format!("the Excel file cannot be written: {other}")),
        }
    }
}

#[cfg(test)]
mod tests;
