//! The process that reads and writes files for `lobster web`.
//!
//! An uploaded file can come from anybody, and its reader is a lot of code. So it runs in a process of
//! its own, which lives for one request. This process gets no environment, no token and no name of
//! a file: only an open file or a pipe. The system stops it when it needs too much time.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::process::ExitCode;

use lobster_core::{Catalog, Choices, Column, Field, ID, Type, Zone, ZoneSetting};
use lobster_import::{
    Error, Existing, FileKind, Limits, Recipe, Result, Step, Tab, TabRecipe, TableWriter, Target,
    cell_text, read_tabs_of, suggest, write_rows,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};

use super::limits::{Stop, limit};
use super::{role_limits, user};

/// Smaller than for the own files of a person: several people can use the web server.
pub const LIMITS: Limits =
    Limits { file: 64 << 20, unpacked: 512 << 20, cells: 5_000_000, text: 256 << 20 };
/// The largest file that an export writes.
#[cfg(unix)]
pub const MOST_EXPORT: u64 = 256 << 20;
/// The file and this text about it are in one file, so the text needs an end.
const MOST_JOB: u64 = 128 << 20;
const MOST_TABS: usize = 100;
/// What a preview shows. The page shows no more than this, and the steps run on all rows.
const FIRST_ROWS: usize = 12;
const SHOWN_ROWS: usize = 30;
const SHOWN_CHARS: usize = 200;
/// The most bytes of cells in all previews of one answer.
const SHOWN_BYTES: usize = 2 << 20;
/// What a person can do about a column without a field.
const NO_NEW_FIELDS: &str = "The web app cannot add fields. Drop the column, or ask the person who \
                             runs the server to import the file with the command lobster import.";

/// What the process does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Work {
    /// The standard input is a file with a [`ReadJob`] at its end.
    Read,
    /// The standard input is a line with a [`WriteJob`], and then the lines of `/v1/export`.
    Write,
}

impl Work {
    pub fn name(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
        }
    }
}

/// Reads an uploaded file.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReadJob {
    /// The name without its extension. It is only a name for a tab, and never a path.
    pub name: String,
    pub extension: String,
    pub schema: Schema,
    /// Without a recipe, the answer has a suggestion.
    pub recipe: Option<String>,
    /// With this, the answer has the changes that import the file.
    pub existing: Option<Records>,
}

/// The records that an import must know, see [`Existing`].
#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Records {
    pub last_ids: HashMap<String, u64>,
    pub keys: Vec<Keys>,
}

/// The values of one field.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Keys {
    pub collection: String,
    pub field: String,
    /// The id and the value of each record.
    pub rows: Vec<(String, Json)>,
}

/// Writes the rows of a query as a file.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WriteJob {
    /// The extension of the file.
    pub kind: String,
    /// The name of the sheet in Excel.
    pub name: String,
    pub steps: Vec<String>,
    pub zone: String,
}

/// The parts of `/v1/schema` that an import needs.
#[derive(Clone, Deserialize, Serialize)]
pub struct Schema {
    pub zone: String,
    pub caller: Caller,
    pub collections: Vec<Part>,
}

/// Who asks.
#[derive(Clone, Deserialize, Serialize)]
pub struct Caller {
    /// What the account can do: `read`, or more.
    pub role: String,
    /// The role of the database, which limits what an import can do.
    pub database_role: Option<String>,
}

/// A collection.
#[derive(Clone, Deserialize, Serialize)]
pub struct Part {
    pub name: String,
    pub access: String,
    pub fields: Vec<FieldPart>,
    /// The file process does not need them.
    #[serde(default, skip_serializing)]
    pub computed: Vec<ComputedPart>,
}

/// A computed field, without its expression.
#[derive(Clone, Deserialize)]
pub struct ComputedPart {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: String,
}

/// A field.
#[derive(Clone, Deserialize, Serialize)]
pub struct FieldPart {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    choices: Option<Vec<String>>,
    #[serde(default)]
    indexed: bool,
    #[serde(default)]
    required: bool,
    #[serde(default)]
    unique: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    default: Option<Json>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    default_expression: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    auto: Option<String>,
}

impl Part {
    /// The names of the fields that have files.
    pub fn files(&self) -> impl Iterator<Item = &str> {
        self.fields.iter().filter(|field| field.ty == "file").map(|field| field.name.as_str())
    }
}

impl Schema {
    /// A person with a role of the database cannot choose ids or change the structure.
    pub fn has_role(&self) -> bool {
        self.caller.database_role.is_some()
    }

    /// Says if this person can change any record. Without a role of the database, a person who can write
    /// can also make the first collection.
    pub fn can_write(&self) -> bool {
        self.caller.role != "read"
            && (!self.has_role() || self.collections.iter().any(|part| part.access == "write"))
    }

    /// The schema without the fields that have a type this program does not know. Who needs one of them
    /// then gets the error for a field that is not there.
    #[cfg(unix)]
    pub fn without_unknown_types(mut self) -> Self {
        for part in &mut self.collections {
            part.fields.retain(|field| field.field().is_ok());
            part.computed.retain(|field| type_of(&field.ty).is_ok());
        }
        self
    }

    /// All that the person may see, without the expressions of computed fields.
    pub fn catalog(&self) -> Result<Catalog> {
        let mut catalog = Catalog::default();
        for (number, part) in self.collections.iter().enumerate() {
            let fields = part.fields.iter().map(FieldPart::field).collect::<Result<Vec<_>>>()?;
            let collection = json!({ "number": number, "name": part.name, "fields": fields });
            catalog.collections.push(serde_json::from_value(collection)?);
        }
        catalog.zone = Some(ZoneSetting { name: self.zone.clone(), rules: String::new() });
        Ok(catalog)
    }
}

impl FieldPart {
    fn field(&self) -> Result<Field> {
        let ty = match &self.choices {
            Some(names) => Type::Choice(Choices::new(names.iter().map(String::as_str))?),
            None => self.ty.parse()?,
        };
        let mut field = Field::new(self.name.clone(), ty);
        (field.indexed, field.required, field.unique) = (self.indexed, self.required, self.unique);
        field.default.clone_from(&self.default);
        field.default_expression.clone_from(&self.default_expression);
        field.auto.clone_from(&self.auto);
        Ok(field)
    }
}

/// Runs one job. An error goes to the standard error as one line of JSON.
pub fn run(work: Work) -> ExitCode {
    run_with(work, |work| {
        user::check_process()?;
        limit(work)
    })
}

/// With an error of `prepare`, the process ends before it reads anything.
pub fn run_with(
    work: Work,
    prepare: impl FnOnce(Work) -> std::result::Result<(), Stop>,
) -> ExitCode {
    if let Err(stop) = prepare(work) {
        return ExitCode::from(stop.code());
    }
    // The library for old Excel files can panic at a damaged one. The text of a panic is not JSON.
    std::panic::set_hook(Box::new(|_| {}));
    LIMITS.set();
    let result = match work {
        Work::Read => standard_input()
            .map_err(Error::from)
            .and_then(|file| read(file, &mut BufWriter::new(io::stdout().lock()))),
        Work::Write => {
            standard_output().map_err(Error::from).and_then(|file| write(io::stdin().lock(), file))
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{}", explain(&error));
            ExitCode::FAILURE
        }
    }
}

/// The message and the hint for the person.
pub fn explain(error: &Error) -> Json {
    let mut hint = None;
    let mut inner = error;
    loop {
        match inner {
            Error::Step { cause, .. } | Error::Recipe { cause, .. } | Error::Tab { cause, .. } => {
                inner = cause;
            }
            Error::Database(lobster_core::Error::Input(error))
            | Error::Record { cause: lobster_core::Error::Input(error), .. } => {
                hint = error.hint.clone();
                break;
            }
            _ => break,
        }
    }
    // The text of an error ends with its hint. The page shows them apart.
    let text = error.to_string();
    let end = hint.as_ref().map(|hint| format!(" ({hint})")).unwrap_or_default();
    json!({ "message": text.strip_suffix(&end).unwrap_or(&text), "hint": hint })
}

#[cfg(unix)]
fn standard_input() -> io::Result<File> {
    use std::os::fd::AsFd;
    Ok(io::stdin().as_fd().try_clone_to_owned()?.into())
}

#[cfg(unix)]
fn standard_output() -> io::Result<File> {
    use std::os::fd::AsFd;
    Ok(io::stdout().as_fd().try_clone_to_owned()?.into())
}

#[cfg(not(unix))]
fn standard_input() -> io::Result<File> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(not(unix))]
fn standard_output() -> io::Result<File> {
    Err(io::ErrorKind::Unsupported.into())
}

/// Adds a job to the end of an uploaded file, with its length in the last 8 bytes.
pub fn add_job(file: &mut File, job: &ReadJob) -> io::Result<()> {
    let start = file.seek(SeekFrom::End(0))?;
    let mut out = BufWriter::new(&mut *file);
    serde_json::to_writer(&mut out, job)?;
    out.flush()?;
    drop(out);
    let size = file.stream_position()? - start;
    file.write_all(&size.to_le_bytes())?;
    file.rewind()
}

/// Reads the job at the end of the file. The number is the size of the uploaded bytes before it.
///
/// The job stays there: the system ends this process when it changes the size of a file.
fn read_job(file: &mut File) -> io::Result<(ReadJob, u64)> {
    let wrong = || io::Error::from(io::ErrorKind::InvalidData);
    let end = file.metadata()?.len().checked_sub(8).ok_or_else(wrong)?;
    file.seek(SeekFrom::Start(end))?;
    let mut size = [0; 8];
    file.read_exact(&mut size)?;
    let size = u64::from_le_bytes(size);
    let start = end.checked_sub(size).filter(|_| size <= MOST_JOB).ok_or_else(wrong)?;
    file.seek(SeekFrom::Start(start))?;
    let job = serde_json::from_reader(BufReader::new((&mut *file).take(size)))?;
    Ok((job, start))
}

/// Writes a preview of the file, or the changes that import it.
pub fn read(mut file: File, out: &mut impl Write) -> Result<()> {
    let (job, size) = read_job(&mut file)?;
    let tabs = read_tabs_of(lobster_import::Part::new(file, size)?, &job.name, &job.extension)?;
    if tabs.len() > MOST_TABS {
        let error = format!("the file has more than {MOST_TABS} sheets, split it first");
        return Err(Error::Content(error));
    }
    let catalog = job.schema.catalog()?;
    let recipe = job.recipe.as_deref().map(Recipe::read).transpose()?;
    match (recipe, job.existing) {
        (Some(recipe), Some(records)) => {
            changes(&tabs, &catalog, &recipe, &records, job.schema.has_role(), out)?;
        }
        (recipe, _) => {
            let answer = preview(&tabs, &catalog, recipe, job.schema.has_role())?;
            writeln!(out, "{answer}")?;
        }
    }
    Ok(out.flush()?)
}

/// Each change is a line. The last line has the numbers and the changes of the schema, so a reader
/// knows that nothing is missing.
pub fn changes(
    tabs: &[Tab],
    catalog: &Catalog,
    recipe: &Recipe,
    records: &Records,
    has_role: bool,
    out: &mut impl Write,
) -> Result<()> {
    let mut existing = Existing::new(recipe);
    if has_role {
        existing.let_server_give_ids();
    }
    for (collection, id) in &records.last_ids {
        existing.set_last_id(collection, *id);
    }
    for Keys { collection, field, rows } in &records.keys {
        for (id, key) in rows {
            let id = id.parse().map_err(|_| Error::Content("an id is not a number".into()))?;
            existing.add(catalog, collection, field, id, key)?;
        }
    }
    let tables = recipe.tables(tabs, catalog.zone()?)?;
    let mut write = |line: &str| Ok(writeln!(out, "{line}")?);
    let done = recipe.changes(catalog, existing, tables, &mut write)?;
    let into = done.tabs.iter().map(|tab| json!({ "into": tab.into, "records": tab.records }));
    let end = json!({
        "end": true, "schema": done.schema, "inserted": done.inserted, "updated": done.updated,
        "tabs": into.collect::<Json>(),
    });
    Ok(writeln!(out, "{end}")?)
}

fn preview(
    tabs: &[Tab],
    catalog: &Catalog,
    recipe: Option<Recipe>,
    has_role: bool,
) -> Result<Json> {
    let mut answer = json!({});
    let recipe = match recipe {
        Some(recipe) => recipe,
        None => {
            let found = suggest(tabs, catalog)?;
            let notes = found.notes.iter().map(|note| {
                let text = match &note.problem {
                    // The web app refuses the line that the text of the note gives.
                    Some(problem) => format!("{problem} {NO_NEW_FIELDS}"),
                    None => note.text.clone(),
                };
                json!({ "tab": note.tab, "text": text })
            });
            answer["notes"] = notes.collect();
            let offers = found.offers.iter().map(|offer| {
                json!({ "tab": offer.tab, "column": offer.column, "step": offer.step.to_string() })
            });
            answer["offers"] = offers.collect();
            found.recipe
        }
    };
    let mut limits =
        if has_role { role_limits::find(&recipe, tabs, catalog) } else { HashMap::new() };
    let mut left = SHOWN_BYTES;
    let shown = tabs.iter().map(|tab| {
        // The recipe of a file with one tab does not name it.
        let is_for = |of: &&TabRecipe| of.tab == tab.name || of.tab.is_empty() && tabs.len() == 1;
        let of = recipe.tabs.iter().find(is_for);
        let line = TabRecipe { tab: tab.name.clone(), ..TabRecipe::default() }.to_string();
        json!({
            "name": tab.name,
            // The first line of this tab in a recipe.
            "line": line.lines().next(),
            "header": tab.header,
            "rows": tab.len(),
            "first": rows(tab.first_rows(FIRST_ROWS), &mut left),
            "recipe": of.map(parts),
            "table": of.map(|of| table(of, tabs, catalog, &mut left)),
            "limits": of.and_then(|of| limits.remove(&of.tab)).unwrap_or_default(),
        })
    });
    answer["tabs"] = shown.collect();
    answer["recipe"] = recipe.to_string().into();
    Ok(answer)
}

/// The lines of a recipe, which the page shows and changes one by one.
fn parts(of: &TabRecipe) -> Json {
    let only = |of: TabRecipe| -> Vec<String> {
        // The last line is the collection, which is empty here.
        let text = of.to_string();
        let lines = text.lines().filter(|line| !line.starts_with("into"));
        lines.map(str::to_owned).collect()
    };
    json!({
        "header": of.header,
        "steps": of.steps.iter().map(Step::to_string).collect::<Vec<_>>(),
        "links": only(TabRecipe { links: of.links.clone(), ..TabRecipe::default() }),
        "indexes": of.indexes,
        "update_by": of.update_by,
        "into": of.into,
    })
}

/// The table after all steps. An error is part of the preview: the person can change the step.
fn table(of: &TabRecipe, tabs: &[Tab], catalog: &Catalog, left: &mut usize) -> Json {
    let zone = catalog.zone().unwrap_or(Zone::UTC);
    let table = match of.table(tabs, zone) {
        Ok(table) => table,
        Err(error) => return json!({ "error": explain(&error) }),
    };
    let known = catalog.collection(&of.into).ok();
    let plan = lobster_import::Plan::new(&table, &of.into, catalog);
    let columns = table.names.iter().zip(&plan.targets).enumerate().map(|(i, (name, target))| {
        let link = of.links.iter().find(|link| link.column == *name);
        let (field, ty) = match (target, link) {
            (Target::Field(field), Some(link)) => (field.name.clone(), format!("link {}", link.to)),
            (Target::Field(field), None) => (field.name.clone(), field.ty.short_name()),
            _ => (ID.to_owned(), "id".to_owned()),
        };
        let is_missing = matches!(target, Target::Field(field)
            if known.is_some_and(|known| known.field(&field.name).is_err()));
        json!({
            "name": name, "field": field, "type": ty, "found": table.detect_type(i).short_name(),
            "is_missing": is_missing,
        })
    });
    let shown = &table.rows[..table.rows.len().min(SHOWN_ROWS)];
    json!({
        "is_new": known.is_none(),
        "count": table.rows.len(),
        "columns": columns.collect::<Json>(),
        "rows": rows(shown, left),
    })
}

/// The start of each cell as text. The page shows them as text too.
fn rows(from: &[Vec<Json>], left: &mut usize) -> Json {
    let mut rows = Vec::new();
    for row in from {
        let cells = row.iter().map(|cell| match cell {
            Json::Null => Json::Null,
            cell => {
                let text = cell_text(cell);
                match text.char_indices().nth(SHOWN_CHARS) {
                    Some((end, _)) => format!("{}…", &text[..end]).into(),
                    None => text.into(),
                }
            }
        });
        let cells: Vec<Json> = cells.collect();
        let size = cells.iter().map(|cell| 8 + cell.as_str().map_or(0, str::len)).sum();
        let Some(rest) = left.checked_sub(size) else { break };
        *left = rest;
        rows.push(Json::from(cells));
    }
    rows.into()
}

/// Does a [`WriteJob`].
pub fn write(mut lines: impl BufRead, out: File) -> Result<()> {
    let mut line = String::new();
    lines.read_line(&mut line)?;
    let job: WriteJob = serde_json::from_str(&line)?;
    let kind: FileKind = job.kind.parse()?;
    let steps = job.steps.iter().map(|step| Step::read(step)).collect::<Result<Vec<_>>>()?;
    let zone = Zone::find(&job.zone)?;
    write_table(lines, BufWriter::new(out), kind, &job.name, &steps, zone).map(drop)
}

/// Writes a file from the lines of `/v1/export`. `name` is the name of the sheet in Excel.
pub fn write_table(
    mut lines: impl BufRead,
    out: impl Write + Send + 'static,
    kind: FileKind,
    name: &str,
    steps: &[Step],
    zone: Zone,
) -> Result<usize> {
    let mut line = String::new();
    #[derive(Deserialize)]
    struct Head {
        columns: Vec<String>,
        types: Vec<String>,
    }
    lines.read_line(&mut line)?;
    let head: Head = serde_json::from_str(&line)?;
    if head.columns.len() != head.types.len() {
        return Err(cut());
    }
    let columns = head.columns.into_iter().zip(&head.types);
    let columns = columns.map(|(name, ty)| Ok(Column { name, ty: type_of(ty)? }));
    let columns = columns.collect::<Result<Vec<_>>>()?;
    let rows = Rows { lines, line, count: 0, is_done: false };
    let start = |columns| TableWriter::new(out, kind, name, columns);
    write_rows(columns, rows, steps, zone, start)
}

/// The server does not send the list of a choice, and sends only the description of a file.
pub fn type_of(name: &str) -> Result<Type> {
    Ok(match name {
        "choice" => Type::String,
        "file" => Type::Json,
        other => other.parse()?,
    })
}

fn cut() -> Error {
    Error::Content("the database server did not send all rows, try again".into())
}

/// The rows of an export. Without the last line, some of them are missing, and there must be no file
/// that looks complete.
struct Rows<L> {
    lines: L,
    line: String,
    count: u64,
    is_done: bool,
}

impl<L: BufRead> Rows<L> {
    fn read(&mut self) -> Result<Option<Vec<Json>>> {
        self.line.clear();
        self.lines.read_line(&mut self.line)?;
        match serde_json::from_str(&self.line).map_err(|_| cut())? {
            Json::Array(row) => {
                self.count += 1;
                Ok(Some(row))
            }
            Json::Object(end) if end.get("end") == Some(&Json::Bool(true)) => {
                let is_same = end.get("rows").and_then(Json::as_u64) == Some(self.count);
                if is_same { Ok(None) } else { Err(cut()) }
            }
            Json::Object(end) => {
                let message = end.get("error").and_then(|error| error.get("message"));
                let message = message.and_then(Json::as_str).ok_or_else(cut)?;
                Err(Error::Content(message.to_owned()))
            }
            _ => Err(cut()),
        }
    }
}

impl<L: BufRead> Iterator for Rows<L> {
    type Item = Result<Vec<Json>>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.is_done {
            return None;
        }
        let row = self.read().transpose();
        self.is_done = !matches!(row, Some(Ok(_)));
        row
    }
}
