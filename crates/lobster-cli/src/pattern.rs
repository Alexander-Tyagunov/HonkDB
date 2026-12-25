//! The tester of patterns: it explains a pattern, tries values, and tries it on a field.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use anyhow::Result;
use lobster_core::{Fit, InputError, Pattern, QueryOptions, Snapshot};
use serde::Deserialize;
use serde_json::{Value as Json, json};

use crate::owner::AccessArgs;
use crate::term;

/// The most values of one request, and their most bytes together. A slow pattern needs a second for
/// 256 KiB.
const MAX_VALUES: usize = 20;
const MAX_BYTES: usize = 64 << 10;
/// The most records in the answer whose value does not fit.
const MAX_EXAMPLES: usize = 20;

/// Explain a regular expression, and try it on texts or on a field of a database
#[derive(clap::Args)]
pub struct Args {
    /// The pattern, for example '[A-Z]{2}-\d+'. The complete text must fit
    pattern: String,
    /// Texts to try. Write -- before a text that starts with -
    values: Vec<String>,
    /// Try it on a field of this database. It changes nothing
    #[arg(long, requires = "field")]
    db: Option<PathBuf>,
    /// The field, for example customers.phone
    #[arg(long, requires = "db")]
    field: Option<String>,
    /// Print JSON
    #[arg(long)]
    json: bool,
    #[command(flatten)]
    access: AccessArgs,
}

/// A request to the tester.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pattern: String,
    #[serde(default)]
    values: Vec<String>,
    column: Option<Column>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Column {
    collection: String,
    field: String,
}

impl Request {
    /// The answer as JSON. `view` gives the records that the client can see.
    pub fn answer(
        &self,
        view: impl FnOnce() -> lobster_core::Result<Snapshot>,
        options: &QueryOptions,
    ) -> lobster_core::Result<Json> {
        let start = Instant::now();
        let bytes = self.values.iter().map(String::len).fold(0, usize::saturating_add);
        if self.values.len() > MAX_VALUES || bytes > MAX_BYTES {
            let error =
                format!("one request can try {MAX_VALUES} texts with {} KiB", MAX_BYTES >> 10);
            return Err(InputError::new(error).into());
        }
        let pattern = Pattern::new(&self.pattern)?;
        let parts = pattern.explain().into_iter().map(|part| {
            let (start, end) = (part.range.start, part.range.end);
            json!({ "start": start, "end": end, "level": part.level, "text": part.text })
        });
        let mut answer = json!({ "parts": parts.collect::<Vec<_>>() });
        let values = self.values.iter().map(|value| Ok(fit(pattern.test(value)?)));
        answer["values"] = values.collect::<lobster_core::Result<Vec<_>>>()?.into();
        let Some(Column { collection, field }) = &self.column else { return Ok(answer) };
        // All of the work before is a part of the limit too.
        let view = view()?;
        let timeout = options.timeout.map(|limit| limit.saturating_sub(start.elapsed()));
        let options = QueryOptions { timeout, ..options.clone() };
        let trial = view.try_pattern(collection, field, &pattern, MAX_EXAMPLES, &options)?;
        let examples = trial.examples.into_iter().map(|example| {
            let mut json = fit(example.fit);
            json["id"] = example.id.to_string().into();
            json["value"] = example.value.into();
            json["cut"] = example.is_cut.into();
            json
        });
        let source = view.catalog().collection(collection)?;
        let is_required = source.fields[source.field(field)?].required;
        answer["column"] = json!({
            "fits": trial.fits,
            "breaks": trial.breaks,
            "empty": trial.empty,
            "examples": examples.collect::<Vec<_>>(),
            "condition": pattern.condition(field, is_required),
        });
        Ok(answer)
    }
}

/// `stops_at` is missing when more must follow.
fn fit(fit: Fit) -> Json {
    match fit {
        Fit::Fits => json!({ "fits": true }),
        Fit::StopsAt(at) => json!({ "fits": false, "stops_at": at }),
        Fit::EndsEarly => json!({ "fits": false }),
    }
}

pub fn run(args: Args) -> Result<ExitCode> {
    let Args { pattern, values, db, field, json, access } = args;
    let column = field.map(|field| {
        let (collection, field) = field.split_once('.').ok_or_else(|| {
            InputError::new("the field needs its collection").hint("for example customers.phone")
        })?;
        Ok::<_, InputError>(Column { collection: collection.into(), field: field.into() })
    });
    let request = Request { pattern, values, column: column.transpose()? };
    let db = db.map(|db| crate::open(&db)).transpose()?;
    let view = || match &db {
        Some(db) => db.read_as(access.access().as_ref()),
        None => Err(InputError::new("there is no database").into()),
    };
    let answer = match request.answer(view, &QueryOptions::default()) {
        Ok(answer) => answer,
        Err(lobster_core::Error::Input(error)) if json => {
            term::line(format_args!("{}", crate::error_json(&error)))?;
            return Ok(ExitCode::FAILURE);
        }
        Err(lobster_core::Error::Input(error)) => {
            term::line(format_args!("  {}", request.pattern))?;
            if let Some(span) = &error.span {
                mark(&request.pattern, span.start, span.end)?;
            }
            return Err(error.into());
        }
        Err(error) => return Err(error.into()),
    };
    if json {
        term::line(format_args!("{answer}"))?;
    } else {
        print(&request, &answer)?;
    }
    let is_bad = |json: &Json| json["fits"] == false;
    let all_fit = !answer["values"].as_array().is_some_and(|all| all.iter().any(is_bad))
        && answer["column"]["breaks"].as_u64().unwrap_or(0) == 0;
    Ok(if all_fit { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

/// Marks a part of the text in the line above.
fn mark(text: &str, start: usize, end: usize) -> Result<()> {
    let count = |part: Option<&str>| part.map_or(0, |part| part.chars().count());
    let (before, inside) = (count(text.get(..start)), count(text.get(start..end)).max(1));
    Ok(term::line(format_args!("  {}{}", " ".repeat(before), "^".repeat(inside)))?)
}

fn print(request: &Request, answer: &Json) -> Result<()> {
    let list = |json: &Json| json.as_array().cloned().unwrap_or_default();
    let number = |json: &Json| json.as_u64().unwrap_or(0) as usize;
    for part in list(&answer["parts"]) {
        let source = request.pattern.get(number(&part["start"])..number(&part["end"]));
        let indent = "  ".repeat(number(&part["level"]));
        let text = part["text"].as_str().unwrap_or_default();
        term::line(format_args!("  {indent}{:<16} {text}", source.unwrap_or_default()))?;
    }
    let show = |value: &str, result: &Json| {
        if result["fits"] == true {
            term::line(format_args!("fits: {value}"))
        } else if let Some(at) = result["stops_at"].as_u64() {
            let at = value.get(..at as usize).map_or(0, |start| start.chars().count()) + 1;
            term::line(format_args!("does not fit from character {at}: {value}"))
        } else {
            term::line(format_args!("ends too early: {value}"))
        }
    };
    for (value, result) in request.values.iter().zip(list(&answer["values"])) {
        show(value, &result)?;
    }
    let column = &answer["column"];
    if column.is_null() {
        return Ok(());
    }
    let (fits, breaks, empty) = (&column["fits"], &column["breaks"], &column["empty"]);
    term::line(format_args!("{fits} values fit, {breaks} do not, and {empty} are empty"))?;
    for example in list(&column["examples"]) {
        term::line(format_args!("id {}:", example["id"].as_str().unwrap_or_default()))?;
        show(example["value"].as_str().unwrap_or_default(), &example)?;
    }
    term::line(format_args!("as a check: {}", column["condition"].as_str().unwrap_or_default()))?;
    Ok(())
}
