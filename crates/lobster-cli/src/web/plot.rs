//! The plots of the page. `lobster-plot` has the rules, and this module gives it the data.
//!
//! The queries of a plot go out as those of `/api/query`: with the token of the person, the same
//! checks of the session and the same limits. The names in a plot come from the schema that this
//! person may see, so a hidden collection is the same as a missing one.

use std::sync::Arc;

use hyper::StatusCode;
use lobster_core::{Catalog, Column, InputError, QueryResult, Stats, Type, Value, Zone};
use lobster_plot::{Control, Fields, MAX_ROWS, Plot, Shape, Source};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value as Json, json};

use super::api::{App, From, JSON, broken, defect, not_valid, object};
use super::builds::{self, MOST, Reading};
use super::files::{Schema, type_of};
use super::people::Work;
use super::plot_files::{Chart, FileKind, refused};
use super::plot_form::{self as form, Settings, Shown};
use super::route::{Reply, Step};
use super::upstream::Call;

/// The sizes of a picture on a screen, in pixels.
const WIDTH: (f64, f64) = (240.0, 4_000.0);
const HEIGHT: (f64, f64) = (160.0, 2_000.0);
/// Two queries of one plot can see different data when somebody writes between them.
const TRIES: usize = 3;

#[derive(Deserialize)]
#[serde(tag = "act", rename_all = "snake_case")]
enum Job {
    /// The picture, its numbers and the choices for its settings.
    Draw(Draw),
    /// One file of a plot, or what a person sees before the export.
    Files(Whole),
    /// The same for a chart that the page selected itself.
    Shown(Shown),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Draw {
    of: Of,
    plot: Option<Settings>,
    /// What the person selected now.
    change: Option<Selected>,
    size: (f64, f64),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Whole {
    of: Of,
    plot: Settings,
    file: Option<FileKind>,
    /// The state of the numbers that the person saw.
    state: Option<String>,
    /// The person asks for the newest numbers. The answer has the picture and the file of one reading.
    #[serde(default)]
    is_new: bool,
}

/// Where the rows come from.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Of {
    Collection(String),
    Query(String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selected {
    control: String,
    choice: String,
}

/// All that the answer for a drawing needs.
struct Drawing {
    plot: Plot,
    controls: Vec<Control>,
    size: (f64, f64),
    /// The query and its numbers, or the reason why there are none.
    made: Result<(String, Shape), InputError>,
}

impl Drawing {
    fn answer(self) -> Json {
        let mut answer = json!({
            "plot": Settings::of(&self.plot),
            "controls": form::controls(&self.controls),
        });
        // The person sees the reason next to the settings, and can change them.
        match self.made {
            Err(error) => answer["refusal"] = form::refusal(&error),
            Ok((query, shape)) => {
                answer["title"] = shape.title.as_str().into();
                answer["query"] = query.into();
                answer["picture"] = form::drawing(&shape, self.size, false);
                answer["table"] = form::table(&shape);
            }
        }
        answer
    }
}

/// The data that a plot can use.
struct Known {
    catalog: Catalog,
    columns: Vec<Column>,
    zone: Zone,
}

impl Known {
    fn fields(&self) -> Fields<'_> {
        Fields::of_query(&self.catalog, self.columns.clone())
    }
}

impl App {
    pub async fn plot(&self, from: &From, body: &[u8]) -> Step<Reply> {
        let job: Job = serde_json::from_value(object(body)?).map_err(|_| not_valid())?;
        let reading = Reading::new(&self.builds, &self.memory);
        match job {
            Job::Draw(job) => {
                let count = self.builds.draw(&from.signed.name)?;
                let drawing = self.draw(from, &reading, job).await?;
                self.build(from, &reading, count, move || Ok(drawing.answer())).await
            }
            Job::Files(Whole { of, plot, file, state, is_new }) => {
                let count = self.builds.export(&from.signed.name)?;
                let plot = plot.plot(of.into())?;
                let known = Arc::new(self.known(from, &reading, &plot.source).await?);
                let shape = self.shape(from, &reading, &plot, &known).await?;
                let (_, shape) = shape.map_err(|error| refused(&error))?;
                let chart = Chart { shape, zone: known.zone, is_solid: false };
                let work = move || match file {
                    Some(file) if is_new => chart.renewed(file),
                    _ => chart.answer(file, state.as_deref()),
                };
                self.build(from, &reading, count, work).await
            }
            Job::Shown(mut shown) => {
                let count = self.builds.export(&from.signed.name)?;
                let zone = Zone::find(&shown.zone).map_err(|_| not_valid())?;
                let (file, state, is_solid) = (shown.file, shown.state.take(), shown.is_solid);
                let work = move || {
                    let chart = Chart { shape: shown.shape()?, zone, is_solid };
                    chart.answer(file, state.as_deref())
                };
                self.build(from, &reading, count, work).await
            }
        }
    }

    /// Makes an answer in the place of its rows. It counts for its person until the work ends.
    async fn build(
        &self,
        from: &From,
        reading: &Reading,
        count: Work,
        work: impl FnOnce() -> Step<Json> + Send + 'static,
    ) -> Step<Reply> {
        let work = move || {
            let _count = count;
            builds::json(&work()?, MOST).map_err(|error| refused(&error))
        };
        let built = reading.place().await?.run(work).await?;
        // The work and the places for it can take some time.
        if !self.is_still_signed(&from.headers, &from.signed) {
            return Err(Reply::signed_out());
        }
        Ok(Reply {
            held: Some(Box::new((built.held, None))),
            ..Reply::new(StatusCode::OK, JSON, built.body)
        })
    }

    async fn draw(&self, from: &From, reading: &Reading, job: Draw) -> Step<Drawing> {
        let source: Source = job.of.into();
        let settings = job.plot.map(|plot| plot.plot(source.clone())).transpose()?;
        let known = Arc::new(self.known(from, reading, &source).await?);
        let fields = known.fields();
        let columns = lobster_plot::columns(&fields);
        let mut plot = settings.unwrap_or_else(|| lobster_plot::suggest(source, &fields));
        if let Some(Selected { control, choice }) = job.change {
            let mut controls = lobster_plot::controls(&plot, &columns).into_iter();
            let found = controls.find(|own| own.name == control);
            let found = found.and_then(|own| own.choices.into_iter().find(|c| c.text == choice));
            let Some(found) = found else {
                let error = InputError::new(format!("'{choice}' is not there any more"));
                return Err(refused(&error.hint("load the page again")));
            };
            plot = found.change.apply(&plot, &columns);
        }
        let size = (job.size.0.clamp(WIDTH.0, WIDTH.1), job.size.1.clamp(HEIGHT.0, HEIGHT.1));
        let made = self.shape(from, reading, &plot, &known).await?;
        let controls = lobster_plot::controls(&plot, &columns);
        Ok(Drawing { plot, controls, size, made })
    }

    /// What this person can see of a source.
    async fn known(&self, from: &From, reading: &Reading, source: &Source) -> Step<Known> {
        let schema: Schema = self.answer(Call::Schema, from, b"").await?;
        let catalog = schema.catalog().map_err(|error| defect(&error.into()))?;
        let zone = Zone::find(&schema.zone).map_err(|error| defect(&error.into()))?;
        let columns = match source {
            Source::Collection(name) => {
                let fields = Fields::of_collection(&catalog, name).map_err(|e| refused(&e))?;
                let mut columns = fields.columns().to_vec();
                let own = schema.collections.iter().filter(|part| part.name == *name);
                for field in own.flat_map(|part| &part.computed) {
                    let ty = type_of(&field.ty).map_err(|error| defect(&error.into()))?;
                    columns.push(Column { name: field.name.clone(), ty });
                }
                columns
            }
            Source::Query(_) => {
                let query = lobster_plot::columns_query(source).map_err(|e| refused(&e))?;
                self.ask_rows(from, reading, &query, zone).await?.columns
            }
        };
        Ok(Known { catalog, columns, zone })
    }

    /// The query of a plot and its finished numbers, or the reason why there are none.
    async fn shape(
        &self,
        from: &From,
        reading: &Reading,
        plot: &Plot,
        known: &Arc<Known>,
    ) -> Step<Result<(String, Shape), InputError>> {
        let first = match lobster_plot::first_query(plot, &known.fields()) {
            Ok(first) => first,
            Err(error) => return Ok(Err(error)),
        };
        let mut before = match &first {
            Some(query) => Some(self.ask_rows(from, reading, query, known.zone).await?),
            None => None,
        };
        let mut tries = 1;
        loop {
            let query = match lobster_plot::query(plot, &known.fields(), before.as_ref()) {
                Ok(query) => query,
                Err(error) => return Ok(Err(error)),
            };
            let answer = self.ask_rows(from, reading, &query, known.zone).await?;
            // The rows go away with this work.
            let (own, data, first_rows) = (plot.clone(), Arc::clone(known), before.clone());
            let work =
                move || lobster_plot::shape(&own, &data.fields(), first_rows.as_ref(), &answer);
            let shape = reading.lend(work).await?;
            let (Err(error), Some(first)) = (&shape, &first) else {
                return Ok(shape.map(|shape| (query, shape)));
            };
            let after = self.ask_rows(from, reading, first, known.zone).await?;
            let is_same = before.as_ref().is_some_and(|before| before.rows == after.rows);
            if is_same || tries == TRIES {
                return Ok(Err(error.clone()));
            }
            tries += 1;
            before = Some(after);
        }
    }

    async fn ask_rows(
        &self,
        from: &From,
        reading: &Reading,
        query: &str,
        zone: Zone,
    ) -> Step<QueryResult> {
        let body = json!({ "query": query, "max_rows": MAX_ROWS }).to_string();
        reading.pause();
        let reply = self.call_in(reading.room(), Call::Query, from, body.as_bytes()).await?;
        let Reply { body, held: Some(held), .. } = reply else {
            return Err(broken("an answer has no place in the memory"));
        };
        let rows = move || open::<Rows>(&body)?.result(zone).map_err(|error| defect(&error));
        reading.open(held.0, rows).await?
    }

    /// The same request as `/api/query`, with the answer for this program.
    async fn answer<T>(&self, call: Call, from: &From, body: &[u8]) -> Step<T>
    where
        T: DeserializeOwned + Send + 'static,
    {
        let Reply { body, held, .. } = self.call(call, from, body).await?;
        // The answer keeps its memory until it is open, also when the client goes away.
        let work = move || {
            let _held = held;
            open(&body)
        };
        let task = tokio::task::spawn_blocking(work).await;
        task.map_err(|_| broken("the work on an answer stopped"))?
    }
}

fn open<T: DeserializeOwned>(body: &[u8]) -> Step<T> {
    serde_json::from_slice(body).map_err(|_| broken("the database server answered in another form"))
}

impl std::convert::From<Of> for Source {
    fn from(of: Of) -> Self {
        match of {
            Of::Collection(name) => Self::Collection(name),
            Of::Query(text) => Self::Query(text),
        }
    }
}

/// An answer of `/v1/query`.
#[derive(Deserialize)]
struct Rows {
    columns: Vec<String>,
    types: Vec<String>,
    rows: Vec<Vec<Json>>,
    stats: RowStats,
}

#[derive(Deserialize)]
struct RowStats {
    truncated: bool,
}

impl Rows {
    fn result(self, zone: Zone) -> anyhow::Result<QueryResult> {
        anyhow::ensure!(self.columns.len() == self.types.len(), "a column has no type");
        let types: Vec<Type> = self.types.iter().map(|ty| type_of(ty)).collect::<Result<_, _>>()?;
        let row = |row: &Vec<Json>| -> anyhow::Result<Vec<Value<'static>>> {
            anyhow::ensure!(row.len() == types.len(), "a row has another number of values");
            let cells = row.iter().zip(self.types.iter().zip(&types));
            cells.map(|(json, (name, ty))| cell(json, name, ty, zone)).collect()
        };
        let rows = self.rows.iter().map(row).collect::<anyhow::Result<_>>()?;
        let columns = self.columns.into_iter().zip(types);
        let columns = columns.map(|(name, ty)| Column { name, ty }).collect();
        let stats = Stats { truncated: self.stats.truncated, ..Stats::default() };
        Ok(QueryResult { columns, rows, stats, versions: None })
    }
}

/// The value of a cell. Of a file, a plot can use only the name, so all other members stay out, also
/// one that a later server adds.
fn cell(json: &Json, name: &str, ty: &Type, zone: Zone) -> anyhow::Result<Value<'static>> {
    if name == "file" {
        let name = json.get("name").and_then(Json::as_str);
        return Ok(name.map_or(Value::Null, |name| Value::Str(name.to_owned().into())));
    }
    Ok(Value::from_json(json, ty, zone)?.into_owned())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    /// A later server sends the hash of the content too.
    #[test]
    fn a_file_in_an_answer_has_only_its_name() {
        let file = |hash: &str| {
            json!({ "name": "scan.pdf", "type": "application/pdf", "size": 7_301,
                "sha256": hash.repeat(32), "added_later": "marker" })
        };
        let answer = json!({
            "columns": ["photo", "n"], "types": ["file", "int"], "stats": { "truncated": false },
            "rows": [[file("ab"), "1"], [file("cd"), "1"], [null, "1"], [{ "size": 1 }, "1"]],
        });
        let rows: Rows = serde_json::from_value(answer).unwrap();
        let rows = rows.result(Zone::UTC).unwrap().rows;
        let names: Vec<_> = rows.iter().map(|row| row[0].clone()).collect();
        let name = || Value::Str("scan.pdf".into());
        // The hash does not tell two files with one name apart.
        assert_eq!(names, [name(), name(), Value::Null, Value::Null]);
        let text = format!("{rows:?}");
        for hidden in ["abab", "cdcd", "marker", "7301", "application"] {
            assert!(!text.contains(hidden), "{hidden}: {text}");
        }
    }
}
