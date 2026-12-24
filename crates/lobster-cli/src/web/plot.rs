//! The plots of the page. `lobster-plot` has the rules, and this module gives it the data.
//!
//! The queries of a plot go out as those of `/api/query`: with the token of the person, the same
//! checks of the session and the same limits. The names in a plot come from the schema that this
//! person may see, so a hidden collection is the same as a missing one.

use hyper::StatusCode;
use lobster_core::{InputError, QueryResult, Zone};
use lobster_plot::{MAX_ROWS, Numbers, Plot, Shape, Source};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value as Json, json};

use super::api::{App, From, JSON, broken, defect, not_valid, object};
use super::files::Schema;
use super::plot_data::{self, Ask, Failed, Known, Rows, Viewer};
use super::plot_form::{self as form, Settings, Shown};
use super::route::{Reply, Step};
use super::upstream::Call;

/// The sizes of a picture on a screen, in pixels.
const WIDTH: (f64, f64) = (240.0, 4_000.0);
const HEIGHT: (f64, f64) = (160.0, 2_000.0);
/// The size of an SVG file. A program can show it larger without a loss.
const SVG: (u32, u32) = (960, 540);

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

/// Sends the queries of a plot for a person.
struct Asker<'a> {
    app: &'a App,
    from: &'a From,
}

impl Ask for Asker<'_> {
    type Error = Reply;

    async fn ask(&self, query: &str, zone: Zone) -> Step<QueryResult> {
        let body = plot_data::body(query, MAX_ROWS);
        let answer: Rows = self.app.read(Call::Query, self.from, body.as_bytes()).await?;
        answer.result(zone).map_err(|error| defect(&error))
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
        Known::read(&Asker { app: self, from }, &schema, source).await.map_err(reply)
    }

    /// The query of a plot and its finished numbers, or the reason why there are none.
    async fn shape(
        &self,
        from: &From,
        plot: &Plot,
        known: &Known,
    ) -> Step<Result<(String, Shape), InputError>> {
        match known.shape(&Asker { app: self, from }, plot, Viewer::Own).await {
            Ok(done) => Ok(Ok(done)),
            Err(Failed::Refused(error)) => Ok(Err(error)),
            Err(failed) => Err(reply(failed)),
        }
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

fn reply(failed: Failed<Reply>) -> Reply {
    match failed {
        Failed::Asked(reply) => reply,
        Failed::Refused(error) => refused(&error),
        Failed::Broken(error) => defect(&error),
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
    }))
}

/// The settings or the source do not fit the data of the person.
fn refused(error: &InputError) -> Reply {
    let status = StatusCode::UNPROCESSABLE_ENTITY;
    let mut body = json!({ "error": form::refusal(error) });
    body["error"]["code"] = "plot_refused".into();
    Reply { body: body.to_string().into(), ..Reply::error(status, "") }
}
