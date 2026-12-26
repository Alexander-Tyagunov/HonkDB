//! The shell and the commands that read a database on another computer.

use std::fs;
use std::io::{BufWriter, Write};
use std::process::ExitCode;
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use lobster_core::{Column, QueryResult, Stats, Value, Zone};
use serde::Deserialize;
use serde_json::{Map, Value as Json, json};

use super::client::{Access, Client};
use super::{Export, Place, Task};
use crate::shell::{MAX_ROWS, Source, print_error};
use crate::target::Answered;
use crate::web::files::{type_of, write_table};
use crate::web::upstream::Call;
use crate::{table, term};

/// With steps, all rows are in the memory.
const MOST_WITH_STEPS: u64 = 1 << 30;

pub fn run(place: Place, task: Task<'_>) -> Result<ExitCode> {
    let name = place.host.to_string();
    // A wrong text of the person must not wait for a connection.
    let body = match &task {
        Task::Query { query, max_rows, zone, params } => {
            let params = params.map(serde_json::from_str::<Map<String, Json>>).transpose();
            let params = params.context("--params is not a JSON object")?;
            let mut body = json!({ "query": query, "max_rows": max_rows });
            if let Some(params) = params {
                body["params"] = params.into();
            }
            if let Some(zone) = zone {
                body["zone"] = (*zone).into();
            }
            body.to_string()
        }
        Task::Export(export) => json!({ "query": export.query }).to_string(),
        Task::History(request) => serde_json::to_string(request)?,
        Task::Describe | Task::Shell | Task::Write { .. } => String::new(),
    };
    let mut client = Client::new(Access::open(place)?)?;
    match task {
        Task::Describe => write!(term::out(), "{}", client.get(Call::Describe, b"")?)?,
        Task::History(_) => {
            let text = client.get(Call::History, body.as_bytes())?;
            term::line(format_args!("{}", text.trim_end()))?;
        }
        Task::Write { body } => {
            let is_dry = serde_json::from_slice::<Json>(body)?["dry_run"] == true;
            let answered = client.save_text(Call::Write { is_dry }, body, is_dry)?;
            let text = answered.map_err(|refusal| refusal.error)?;
            term::line(format_args!("{}", text.trim_end()))?;
        }
        Task::Query { .. } => {
            // The same JSON as from the API, also for an error in the query.
            let (text, code) = match client.ask(Call::Query, body.as_bytes())? {
                Ok(text) => (text, ExitCode::SUCCESS),
                Err(refused) => (refused.json, ExitCode::FAILURE),
            };
            term::line(format_args!("{}", text.trim_end()))?;
            return Ok(code);
        }
        Task::Export(export) => write_file(&mut client, &export, &body)?,
        Task::Shell => {
            let zone = zone(&mut client)?;
            term::line(format_args!("Connected to {name}. A change is saved at once."))?;
            crate::shell::run(&mut Remote { client, zone }, &name, &format!("{name}> "))?;
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn write_file(client: &mut Client, export: &Export<'_>, body: &str) -> Result<()> {
    let Export { query, kind, steps, output, create } = *export;
    let zone = zone(client)?;
    let unfinished = Arc::clone(&client.unfinished);
    let most = (!steps.is_empty()).then_some(MOST_WITH_STEPS);
    let lines = client.export(body.as_bytes(), most)?;
    let name = query.split('|').next().unwrap_or_default().trim();
    let Some(path) = output else {
        write_table(lines, BufWriter::new(term::data()), kind, name, steps, zone)?;
        return Ok(());
    };
    let file = {
        let mut unfinished = unfinished.lock().unwrap_or_else(PoisonError::into_inner);
        let file = create(path)?;
        *unfinished = Some(path.to_owned());
        BufWriter::new(file)
    };
    let result = write_table(lines, file, kind, name, steps, zone);
    let mut unfinished = unfinished.lock().unwrap_or_else(PoisonError::into_inner);
    *unfinished = None;
    if result.is_err() {
        // This command made the file, and a part of the data looks like all of it.
        let _ = fs::remove_file(path);
    }
    result?;
    Ok(())
}

pub fn zone(client: &mut Client) -> Result<Zone> {
    #[derive(Deserialize)]
    struct Schema {
        zone: String,
    }
    let schema: Schema = serde_json::from_str(&client.get(Call::Schema, b"")?)
        .context("the database server did not describe the schema")?;
    Ok(Zone::find(&schema.zone)?)
}

struct Remote {
    client: Client,
    zone: Zone,
}

impl Source for Remote {
    fn schema(&mut self) -> Result<String> {
        self.client.get(Call::Describe, b"")
    }

    fn query(&mut self, query: &str) -> Result<()> {
        let body = json!({ "query": query, "max_rows": MAX_ROWS }).to_string();
        match self.client.ask(Call::Query, body.as_bytes())? {
            Ok(text) => {
                let rows: Rows = serde_json::from_str(&text)
                    .context("the database server sent rows in another form")?;
                table::print(&rows.result(self.zone)?, &mut term::out())?;
            }
            Err(refused) => {
                let place = refused.parts.start.zip(refused.parts.end);
                print_error(query, place.map(|(start, end)| start..end), &refused.into_error())?;
            }
        }
        Ok(())
    }

    fn save(&mut self, body: &Json) -> Result<Answered> {
        self.client.save(body)
    }
}

/// An answer of `/v1/query` with all that the shell shows.
#[derive(Deserialize)]
struct Rows {
    columns: Vec<String>,
    types: Vec<String>,
    rows: Vec<Vec<Json>>,
    stats: RowStats,
}

#[derive(Deserialize)]
struct RowStats {
    /// A token of a role does not get this and the next two.
    plan: Option<String>,
    #[serde(default)]
    scanned: u64,
    #[serde(default)]
    elapsed_us: u64,
    truncated: bool,
}

impl Rows {
    fn result(self, zone: Zone) -> Result<QueryResult> {
        let Self { columns, types, rows, stats } = self;
        ensure!(columns.len() == types.len(), "a column has no type");
        let columns = columns.into_iter().zip(&types);
        let columns = columns.map(|(name, ty)| Ok(Column { name, ty: type_of(ty)? }));
        let columns = columns.collect::<Result<Vec<_>>>()?;
        let row = |row: Vec<Json>| {
            ensure!(row.len() == columns.len(), "a row has another number of values");
            let cells = row.iter().zip(&columns);
            let cells =
                cells.map(|(cell, of)| Ok(Value::from_json(cell, &of.ty, zone)?.into_owned()));
            cells.collect::<Result<Vec<_>>>()
        };
        let rows = rows.into_iter().map(row).collect::<Result<_>>()?;
        let stats = Stats {
            is_hidden: stats.plan.is_none(),
            plan: stats.plan.unwrap_or_default(),
            scanned: stats.scanned,
            elapsed: Duration::from_micros(stats.elapsed_us),
            truncated: stats.truncated,
        };
        Ok(QueryResult { columns, rows, stats, versions: None, source: None })
    }
}
