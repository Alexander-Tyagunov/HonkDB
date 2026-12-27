//! The plots of the page. `lobster-plot` has the rules, and this module gives it the data.
//!
//! The queries of a plot go out as those of `/api/query`: with the token of the person, the same
//! checks of the session and the same limits. The names in a plot come from the schema that this
//! person may see, so a hidden collection is the same as a missing one.

use std::sync::Arc;

use hyper::StatusCode;
use lobster_core::{InputError, QueryResult, Zone};
use lobster_plot::{Control, MAX_ROWS, Plot, Shape, Source};
use lobster_views::Settings;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value as Json, json};

use super::api::{App, From, JSON, broken, defect, not_valid, object};
use super::builds::{self, MOST, Reading};
use super::files::Schema;
use super::people::Work;
use super::plot_data::{self, Ask, Failed, Known, Rows, Viewer};
use super::plot_files::{Chart, FileKind, refused};
use super::plot_form::{self as form, Of, Shown};
use super::route::{Reply, Step};
use super::upstream::Call;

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

/// Sends the queries of a plot for a person.
struct Asker<'a> {
    app: &'a App,
    from: &'a From,
    reading: Reading,
}

impl Ask for Asker<'_> {
    type Error = Reply;

    async fn ask(&self, query: &str, zone: Zone) -> Step<QueryResult> {
        let body = plot_data::body(query, MAX_ROWS);
        self.reading.pause();
        let room = self.reading.room();
        let reply = self.app.call_in(room, Call::Query, self.from, body.as_bytes()).await?;
        let Reply { body, held: Some(held), .. } = reply else {
            return Err(broken("an answer has no place in the memory"));
        };
        let rows = move || open::<Rows>(&body)?.result(zone).map_err(|error| defect(&error));
        self.reading.open(held.0, rows).await?
    }

    async fn work<T: Send + 'static>(&self, work: impl FnOnce() -> T + Send + 'static) -> Step<T> {
        self.reading.lend(work).await
    }
}

impl App {
    pub async fn plot(&self, from: &From, body: &[u8]) -> Step<Reply> {
        let job: Job = serde_json::from_value(object(body)?).map_err(|_| not_valid())?;
        let ask = Asker { app: self, from, reading: Reading::new(&self.builds, &self.memory) };
        match job {
            Job::Draw(job) => {
                let count = self.builds.draw(&from.signed.name)?;
                let drawing = ask.draw(job).await?;
                ask.build(count, move || Ok(drawing.answer())).await
            }
            Job::Files(Whole { of, plot, file, state, is_new }) => {
                let count = self.builds.export(&from.signed.name)?;
                let plot = plot.plot(of.into()).ok_or_else(not_valid)?;
                let known = Arc::new(ask.known(&plot.source).await?);
                let (_, shape) =
                    ask.shape(&plot, &known).await?.map_err(|error| refused(&error))?;
                let chart = Chart { shape, zone: known.zone, is_solid: false };
                let work = move || match file {
                    Some(file) if is_new => chart.renewed(file),
                    _ => chart.answer(file, state.as_deref()),
                };
                ask.build(count, work).await
            }
            Job::Shown(mut shown) => {
                let count = self.builds.export(&from.signed.name)?;
                let zone = Zone::find(&shown.zone).map_err(|_| not_valid())?;
                let (file, state, is_solid) = (shown.file, shown.state.take(), shown.is_solid);
                let work = move || {
                    let chart = Chart { shape: shown.shape()?, zone, is_solid };
                    chart.answer(file, state.as_deref())
                };
                ask.build(count, work).await
            }
        }
    }
}

impl Asker<'_> {
    /// Makes an answer in the place of its rows. It counts for its person until the work ends.
    async fn build(
        &self,
        count: Work,
        work: impl FnOnce() -> Step<Json> + Send + 'static,
    ) -> Step<Reply> {
        let work = move || {
            let _count = count;
            builds::json(&work()?, MOST).map_err(|error| refused(&error))
        };
        let built = self.reading.place().await?.run(work).await?;
        // The work and the places for it can take some time.
        if !self.app.is_still_signed(&self.from.headers, &self.from.signed) {
            return Err(Reply::signed_out());
        }
        Ok(Reply {
            held: Some(Box::new((built.held, None))),
            ..Reply::new(StatusCode::OK, JSON, built.body)
        })
    }

    async fn draw(&self, job: Draw) -> Step<Drawing> {
        let source: Source = job.of.into();
        let settings =
            job.plot.map(|plot| plot.plot(source.clone()).ok_or_else(not_valid)).transpose()?;
        let known = Arc::new(self.known(&source).await?);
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
        let made = self.shape(&plot, &known).await?;
        let controls = lobster_plot::controls(&plot, &columns);
        Ok(Drawing { plot, controls, size: form::fit(job.size), made })
    }

    /// What this person can see of a source.
    async fn known(&self, source: &Source) -> Step<Known> {
        let Reply { body, held, .. } = self.app.call(Call::Schema, self.from, b"").await?;
        // The answer keeps its memory until it is open, also when the client goes away.
        let work = move || {
            let _held = held;
            open::<Schema>(&body)
        };
        let schema = tokio::task::spawn_blocking(work).await;
        let schema = schema.map_err(|_| broken("the work on an answer stopped"))??;
        Known::read(self, &schema, source).await.map_err(reply)
    }

    /// The query of a plot and its finished numbers, or the reason why there are none.
    async fn shape(
        &self,
        plot: &Plot,
        known: &Arc<Known>,
    ) -> Step<Result<(String, Shape), InputError>> {
        match known.shape(self, plot, Viewer::Own).await {
            Ok(done) => Ok(Ok(done)),
            Err(Failed::Refused(error)) => Ok(Err(error)),
            Err(failed) => Err(reply(failed)),
        }
    }
}

/// Opens an answer of the database server.
fn open<T: DeserializeOwned>(body: &[u8]) -> Step<T> {
    serde_json::from_slice(body).map_err(|_| broken("the database server answered in another form"))
}

fn reply(failed: Failed<Reply>) -> Reply {
    match failed {
        Failed::Asked(reply) => reply,
        Failed::Refused(error) => refused(&error),
        Failed::Broken(error) => defect(&error),
    }
}
