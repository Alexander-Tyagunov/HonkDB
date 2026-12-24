//! The plots of the page. `lobster-plot` has the rules, and this module gives it the data.
//!
//! The queries of a plot go out as those of `/api/query`: with the token of the person, the same
//! checks of the session and the same limits. The names in a plot come from the schema that this
//! person may see, so a hidden collection is the same as a missing one.

use hyper::StatusCode;
use lobster_core::{Catalog, Column, InputError, QueryResult, Stats, Type, Value, Zone};
use lobster_plot::{Fields, MAX_ROWS, Numbers, Plot, Shape, Source};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value as Json, json};

use super::api::{App, From, JSON, broken, defect, not_valid, object};
use super::files::{Schema, type_of};
use super::plot_form::{self as form, Settings, Shown};
use super::route::{Reply, Step};
use super::upstream::Call;

/// The sizes of a picture on a screen, in pixels.
const WIDTH: (f64, f64) = (240.0, 4_000.0);
const HEIGHT: (f64, f64) = (160.0, 2_000.0);
/// The size of an SVG file. A program can show it larger without a loss.
const SVG: (u32, u32) = (960, 540);
/// Two queries of one plot can see different data when somebody writes between them.
const TRIES: usize = 3;

#[derive(Deserialize)]
#[serde(tag = "act", rename_all = "snake_case")]
enum Job {
    /// The picture, its numbers and the choices for its settings.
    Draw(Draw),
    /// The files of a plot.
    Files(Whole),
    /// The files of a chart that the page selected itself.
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
        let answer = match job {
            Job::Draw(job) => self.draw(from, job).await?,
            Job::Files(Whole { of, plot }) => {
                let plot = plot.plot(of.into())?;
                let known = self.known(from, &plot.source).await?;
                let (_, shape) = self.shape(from, &plot, &known).await?.map_err(|e| refused(&e))?;
                files(&shape, known.zone)?
            }
            Job::Shown(shown) => {
                let zone = Zone::find(&shown.zone).map_err(|_| not_valid())?;
                let shape = shown.shape()?;
                let mut files = files(&shape, zone)?;
                // The page asks for this one from the 3D view.
                if let Some(html) = lobster_plot::solid_page(&shape, zone.today()) {
                    let embed = lobster_plot::solid_embed_code(&shape);
                    files["solid"] = json!({ "html": html, "embed": embed });
                }
                files
            }
        };
        let text = answer.to_string();
        let held = self.memory.answer(text.len()).await.ok_or_else(Reply::busy)?;
        // The place in the memory can take some time.
        if !self.is_still_signed(&from.headers, &from.signed) {
            return Err(Reply::signed_out());
        }
        Ok(Reply { held: Some(held), ..Reply::new(StatusCode::OK, JSON, text) })
    }

    async fn draw(&self, from: &From, job: Draw) -> Step<Json> {
        let source: Source = job.of.into();
        let settings = job.plot.map(|plot| plot.plot(source.clone())).transpose()?;
        let known = self.known(from, &source).await?;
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
        let mut answer = json!({
            "plot": Settings::of(&plot),
            "controls": form::controls(&lobster_plot::controls(&plot, &columns)),
        });
        // The person sees the reason next to the settings, and can change them.
        match self.shape(from, &plot, &known).await? {
            Err(error) => answer["refusal"] = form::refusal(&error),
            Ok((query, shape)) => {
                let size =
                    (job.size.0.clamp(WIDTH.0, WIDTH.1), job.size.1.clamp(HEIGHT.0, HEIGHT.1));
                answer["title"] = shape.title.as_str().into();
                answer["query"] = query.into();
                answer["picture"] = form::drawing(&shape, size, false);
                answer["table"] = form::table(&shape);
            }
        }
        Ok(answer)
    }

    /// What this person can see of a source.
    async fn known(&self, from: &From, source: &Source) -> Step<Known> {
        let schema: Schema = self.read(Call::Schema, from, b"").await?;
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
                self.ask_rows(from, &query, zone).await?.columns
            }
        };
        Ok(Known { catalog, columns, zone })
    }

    /// The query of a plot and its finished numbers, or the reason why there are none.
    async fn shape(
        &self,
        from: &From,
        plot: &Plot,
        known: &Known,
    ) -> Step<Result<(String, Shape), InputError>> {
        let first = match lobster_plot::first_query(plot, &known.fields()) {
            Ok(first) => first,
            Err(error) => return Ok(Err(error)),
        };
        let mut before = match &first {
            Some(query) => Some(self.ask_rows(from, query, known.zone).await?),
            None => None,
        };
        let mut tries = 1;
        loop {
            let query = match lobster_plot::query(plot, &known.fields(), before.as_ref()) {
                Ok(query) => query,
                Err(error) => return Ok(Err(error)),
            };
            let answer = self.ask_rows(from, &query, known.zone).await?;
            let shape = lobster_plot::shape(plot, &known.fields(), before.as_ref(), &answer);
            let (Err(error), Some(first)) = (&shape, &first) else {
                return Ok(shape.map(|shape| (query, shape)));
            };
            let after = self.ask_rows(from, first, known.zone).await?;
            let is_same = before.as_ref().is_some_and(|before| before.rows == after.rows);
            if is_same || tries == TRIES {
                return Ok(Err(error.clone()));
            }
            tries += 1;
            before = Some(after);
        }
    }

    async fn ask_rows(&self, from: &From, query: &str, zone: Zone) -> Step<QueryResult> {
        let body = json!({ "query": query, "max_rows": MAX_ROWS }).to_string();
        let answer: Rows = self.read(Call::Query, from, body.as_bytes()).await?;
        answer.result(zone).map_err(|error| defect(&error))
    }

    /// The same request as `/api/query`, with the answer for this program.
    async fn read<T: DeserializeOwned>(&self, call: Call, from: &From, body: &[u8]) -> Step<T> {
        let reply = self.call(call, from, body).await?;
        serde_json::from_slice(&reply.body)
            .map_err(|_| broken("the database server answered in another form"))
    }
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
            let value = |(json, ty)| Ok(Value::from_json(json, ty, zone)?.into_owned());
            row.iter().zip(&types).map(value).collect()
        };
        let rows = self.rows.iter().map(row).collect::<anyhow::Result<_>>()?;
        let columns = self.columns.into_iter().zip(types);
        let columns = columns.map(|(name, ty)| Column { name, ty }).collect();
        let stats = Stats { truncated: self.stats.truncated, ..Stats::default() };
        Ok(QueryResult { columns, rows, stats, versions: None })
    }
}

/// All files of a chart, so that they have the same numbers. The page saves one of them, and paints
/// the PNG file from `picture`, which it also shows before the export.
fn files(shape: &Shape, zone: Zone) -> Step<Json> {
    let csv = |numbers| shape.table(numbers).csv().map_err(|error| defect(&error.into()));
    let columns = shape.table(Numbers::Shown).columns;
    let name = |end: &str| lobster_plot::file_name(&shape.title, end);
    Ok(json!({
        "title": shape.title,
        // The names of all fields in the files, for the person to read before the export.
        "fields": columns.iter().map(|column| column.name.as_str()).collect::<Json>(),
        "names": { "png": name("png"), "svg": name("svg"), "html": name("html"), "csv": name("csv") },
        "picture": form::drawing(shape, (f64::from(SVG.0), f64::from(SVG.1)), true),
        "svg": lobster_plot::svg(shape, SVG.0, SVG.1),
        "html": lobster_plot::page(shape, zone.today()),
        "embed": lobster_plot::embed_code(shape),
        "csv": { "shown": csv(Numbers::Shown)?, "exact": csv(Numbers::Exact)? },
        "note": Numbers::Exact.note(),
        "warning": shape.warning(),
    }))
}

/// The settings or the source do not fit the data of the person.
fn refused(error: &InputError) -> Reply {
    let status = StatusCode::UNPROCESSABLE_ENTITY;
    let mut body = json!({ "error": form::refusal(error) });
    body["error"]["code"] = "plot_refused".into();
    Reply { body: body.to_string().into(), ..Reply::error(status, "") }
}
