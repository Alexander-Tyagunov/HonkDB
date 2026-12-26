//! The program that keeps the pages up to date.
//!
//! Each chart has a task of its own, so a slow query does not stop the checks of other charts. A page
//! has numbers only while all of this is true, and is empty otherwise:
//!
//! - The owner still wants exactly this chart, and its last day is not over.
//! - The last answer about the token said that it can only read, with the same role.
//! - This answer is not older than [`SILENCE`], and the numbers are late by this time at most.
//!
//! A refusal of the server empties the page at once. Only silence leaves the numbers there, because a
//! short break of the network says nothing about the rights.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, anyhow};
use lobster_core::Timestamp;
use lobster_plot::{REFRESH, empty_live_page, live_page};
use serde_json::json;
use tokio::sync::Semaphore;
use tokio::task::JoinHandle;

use super::commands::{everybody, shape};
use super::definition::{Chart, Charts};
use super::pages::Pages;
use crate::frames::MEMORY;
use crate::frames::clock::{Clock, Moment};
use crate::frames::drawn::{Finished, Wanted};
use crate::frames::pause::{Cost, Pause};
use crate::frames::reader::{Reader, Told};
use crate::frames::results::Nothing;
use crate::frames::store::Id;
use crate::frames::trouble::{Costly, Trouble};
use crate::log;
use crate::serve::stop_signal;
use crate::term::line;
use crate::web::builds::{Builds, Reading};
use crate::web::memory::Memory;
use crate::web::plot_data::Viewer;

/// The time between two looks at a definition.
const LOOK_AGAIN: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 5_000 });
/// The time between two checks of a token.
const CHECK: Duration = Duration::from_millis(if cfg!(test) { 100 } else { 30_000 });
/// The longest time without an answer of the server before a page is empty.
const SILENCE: Duration = Duration::from_secs(3_600);
/// The longest time for all requests and the work of one reading.
const LONGEST: Duration = Duration::from_secs(120);
/// The charts that read at one time.
const READINGS: usize = 2;
/// An empty page looks for numbers after this time.
const EMPTY_MINUTES: u32 = 60;

/// What this program knows about a page.
#[derive(Default)]
struct State {
    /// The numbers on the page. A page of an earlier start of this program does not count.
    shown: Option<Shown>,
    is_empty: bool,
    pause: Pause,
}

struct Shown {
    chart: Chart,
    /// The start of the reading.
    made: Moment,
    /// The version of the schema that the role had.
    schema: String,
    /// The start of the last good look at the token.
    checked: Moment,
}

pub struct Writer {
    charts: Charts,
    pages: Pages,
    memory: Arc<Memory>,
    builds: Arc<Builds>,
    places: Semaphore,
    pub(super) clock: Arc<Clock>,
}

pub fn run(charts: Charts, to: &Path) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .max_blocking_threads(16)
        .build()?;
    let writer = Arc::new(Writer::new(charts, to)?);
    let _lock = writer.pages.lock()?;
    line(format_args!("the pages are in {}. The program opens no port", to.display()))?;
    let result = runtime.block_on(async {
        tokio::select! {
            () = stop_signal() => {}
            () = writer.run() => {}
        }
        line(format_args!("stopped. The pages stay as they are and get no new numbers"))
    });
    runtime.shutdown_timeout(Duration::from_secs(1));
    log::flush();
    Ok(result?)
}

/// What a reading of this chart must give.
pub fn wanted(chart: &Chart, viewer: Viewer) -> Wanted<'_> {
    let Chart { title, shows, kept, is_rounded, .. } = chart;
    Wanted { title, shows, kept: Some(kept), is_rounded: *is_rounded, viewer }
}

impl Writer {
    pub fn new(charts: Charts, to: &Path) -> Result<Self> {
        Ok(Self {
            pages: Pages::open(to, charts.clone())?,
            charts,
            memory: Arc::new(Memory::new(MEMORY)),
            builds: Arc::new(Builds::new()),
            places: Semaphore::new(READINGS),
            clock: Arc::default(),
        })
    }

    /// Starts a task for each new chart, and deletes the pages of charts that are gone.
    pub async fn run(self: &Arc<Self>) {
        let mut tasks: HashMap<Id, JoinHandle<()>> = HashMap::new();
        loop {
            tasks.retain(|_, task| !task.is_finished());
            let own = Arc::clone(self);
            match tokio::task::spawn_blocking(move || own.pages.sweep()).await {
                Ok(Ok(all)) => {
                    for id in all {
                        let start = |id: &Id| tokio::spawn(Arc::clone(self).keep(id.clone()));
                        tasks.entry(id).or_insert_with_key(start);
                    }
                }
                Ok(Err(error)) => log::error(&format!("cannot look at the charts: {error:#}")),
                Err(_) => log::error("the look at the charts stopped"),
            }
            self.clock.wait(LOOK_AGAIN).await;
        }
    }

    /// Keeps one page up to date until its chart is gone.
    async fn keep(self: Arc<Self>, id: Id) {
        let mut state = State::default();
        loop {
            match self.charts.find(&id) {
                Ok(None) => return,
                Ok(Some(chart)) if chart.is_live() => self.step(&id, &chart, &mut state).await,
                Ok(Some(chart)) => self.empty(&id, Some(&chart), &mut state),
                Err(_) => self.empty(&id, None, &mut state),
            }
            self.clock.wait(LOOK_AGAIN).await;
        }
    }

    async fn step(&self, id: &Id, chart: &Chart, state: &mut State) {
        let (now, refresh) = (self.clock.now(), refresh(chart));
        let is_due = |shown: &Shown| now.since(shown.made) >= refresh || shown.chart != *chart;
        // A pause has no version here: each result ends it.
        let can_read = || state.pause.now(0, now).is_none();
        let place = (state.shown.as_ref().is_none_or(is_due) && can_read())
            .then(|| self.places.try_acquire().ok())
            .flatten();
        // Without a place, the token still gets its check.
        if let Some(_place) = place {
            self.renew(id, chart, state).await;
        } else if state.shown.as_ref().is_some_and(|shown| now.since(shown.checked) >= CHECK) {
            self.check(id, chart, state).await;
        }
        let now = self.clock.now();
        let is_good = |shown: &Shown| {
            now.since(shown.checked) < SILENCE && now.since(shown.made) < refresh + SILENCE
        };
        // The last day can end during a reading.
        if !chart.is_live() || !state.shown.as_ref().is_some_and(is_good) {
            self.empty(id, Some(chart), state);
        }
    }

    /// Reads new numbers and writes the page. The caller has a place.
    async fn renew(&self, id: &Id, chart: &Chart, state: &mut State) {
        let (made, at) = (self.clock.now(), Timestamp::now());
        let read = tokio::select! {
            biased;
            () = self.clock.wait(LONGEST) => {
                Err(Trouble::Later(Costly("the reading took too much time".to_owned()).into()))
            }
            read = self.read(id, chart, at) => read,
        };
        match read {
            Ok((schema, page, checked)) => match self.pages.write(id, Some(chart), &page) {
                Ok(true) => {
                    state.shown = Some(Shown { chart: chart.clone(), made, schema, checked });
                    state.is_empty = false;
                    state.pause.end();
                }
                // The next look finds the new definition.
                Ok(false) => {}
                Err(error) => {
                    log::error(&format!("cannot write the page of {id}: {error:#}"));
                    state.pause.fail(0, Nothing::Later, Cost::Small, self.clock.now());
                }
            },
            Err(trouble) => self.fail(id, &trouble, state),
        }
    }

    /// Checks the token, and then reads the data. The moment is the start of the last check.
    async fn read(
        &self,
        id: &Id,
        chart: &Chart,
        at: Timestamp,
    ) -> Result<(String, String, Moment), Trouble> {
        let reader = self.reader(id, chart)?;
        let told = rights(&reader, chart).await?;
        let wanted = wanted(chart, everybody(&chart.names));
        let (finished, _, checked) = Finished::read(&reader, &told, &wanted).await?;
        let (note, minutes) = (note(at, chart.refresh_minutes), chart.refresh_minutes);
        let work =
            move |_held| -> Result<String> { Ok(live_page(shape(&finished)?, &note, minutes)?) };
        let page = reader.place().await?.work(work).await;
        let page = page.map_err(|_| Trouble::Later(anyhow!("the work on a page stopped")))?;
        Ok((told.version, page.map_err(Trouble::Refused)?, checked))
    }

    async fn check(&self, id: &Id, chart: &Chart, state: &mut State) {
        let start = self.clock.now();
        let told = match self.reader(id, chart) {
            Ok(reader) => rights(&reader, chart).await,
            Err(trouble) => Err(trouble),
        };
        match told {
            Ok(told) => match &mut state.shown {
                Some(shown) if shown.schema == told.version => shown.checked = start,
                // The role can have lost a right, so the numbers need a new reading.
                _ => {
                    if let Ok(_place) = self.places.try_acquire() {
                        self.renew(id, chart, state).await;
                    }
                }
            },
            Err(trouble) => self.fail(id, &trouble, state),
        }
    }

    fn reader(&self, id: &Id, chart: &Chart) -> Result<Reader, Trouble> {
        let server = chart.from.server().map_err(Trouble::Refused)?;
        let token = self.charts.token(id).map_err(Trouble::Refused)?;
        let reading = Reading::new(&self.builds, &self.memory);
        // Nothing goes to the server for a chart that changed or is gone.
        let (charts, own, chart) = (self.charts.clone(), id.clone(), chart.clone());
        let may_go = move || {
            chart.is_live() && charts.find(&own).is_ok_and(|now| now.as_ref() == Some(&chart))
        };
        Ok(Reader::new(server, token, reading, Box::new(may_go), Arc::clone(&self.clock)))
    }

    /// Silence leaves the numbers on the page for a time. Each other failure takes them away at once.
    fn fail(&self, id: &Id, trouble: &Trouble, state: &mut State) {
        let why = match trouble {
            Trouble::Later(_) => Nothing::Later,
            Trouble::Refused(_) => Nothing::Refused,
        };
        state.pause.fail(0, why, trouble.cost(), self.clock.now());
        if why == Nothing::Refused && !state.is_empty {
            state.shown = None;
            // The reason can have values of the database, so it is not in the log.
            let message = "the page is empty now. To see the reason, run lobster charts names ID";
            log::line(&json!({ "event": "refused", "chart": id.to_string(), "message": message }));
        }
    }

    fn empty(&self, id: &Id, chart: Option<&Chart>, state: &mut State) {
        state.shown = None;
        if state.is_empty {
            return;
        }
        let page = empty_live_page(EMPTY_MINUTES).map_err(anyhow::Error::from);
        match page.and_then(|page| self.pages.empty(id, chart, &page)) {
            Ok(is_written) => state.is_empty = is_written,
            Err(error) => log::error(&format!("cannot empty the page of {id}: {error:#}")),
        }
    }
}

/// The token and the computed fields must still be the ones that the owner confirmed.
async fn rights(reader: &Reader, chart: &Chart) -> Result<Told, Trouble> {
    let told = reader.rights().await?;
    chart.check(&told.rights).map_err(Trouble::Refused)?;
    chart.kept.check(&chart.shows, &told).map_err(Trouble::Refused)?;
    Ok(told)
}

fn refresh(chart: &Chart) -> Duration {
    Duration::from_secs(u64::from(chart.refresh_minutes) * 60)
}

/// The line below the title: `Numbers from 2026-12-26 14:00 UTC. New numbers: every hour.`
fn note(at: Timestamp, minutes: u32) -> String {
    let at = at.to_string();
    let (day, time) = (at.get(..10).unwrap_or_default(), at.get(11..16).unwrap_or_default());
    let refresh = REFRESH.iter().find(|(own, _)| *own == minutes);
    let refresh = refresh.map_or_else(String::new, |(_, text)| text.to_lowercase());
    format!(
        "Numbers from {day} {time} UTC. New numbers: {refresh}. Small and new groups are in Other, or \
         they are not here."
    )
}
