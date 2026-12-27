//! The Plot screen: a person selects what a plot shows. `lobster-plot` has the rules.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui::{Align, Layout, ScrollArea, Ui, UiBuilder};
use egui_phosphor::regular as icon;
use lobster_core::{Catalog, Column, Error, InputError, QueryOptions};
use lobster_plot::{Fields, Framed, MAX_ROWS, Numbers, Plot, Shape, Source, Table};

use crate::app::Action;
use crate::data::{Database, Snapshot};
use crate::grid::{self, Grid};
use crate::paint;
use crate::plot_controls as controls;
use crate::share::{Data, Picture, picture_id};
use crate::shot;
use crate::task::{Task, finished};
use crate::theme::{note, palette, title};
use crate::ui::{icon_button, problem};

/// The least height of a plot, in points.
const LEAST_HEIGHT: f32 = 220.0;

/// A plot of a collection or of the result of a query.
pub struct PlotView {
    source: Source,
    /// The columns of a query. A collection has them in the schema.
    columns: Vec<Column>,
    /// `None` until the first frame, which gets a suggestion.
    pub plot: Option<Plot>,
    drawn: Option<Drawn>,
    /// Why there is no plot for these settings.
    pub reason: Option<String>,
    loading: Option<Task<Result<Drawn, String>>>,
    /// Stops the query of settings that changed. No other data depends on it, so `Relaxed` is
    /// enough.
    stop: Arc<AtomicBool>,
    is_stale: bool,
    /// Shows the numbers as a table and not as a picture.
    pub is_table: bool,
}

/// A finished plot.
struct Drawn {
    /// The settings that made it.
    plot: Plot,
    shape: Shape,
    /// The numbers on the screen. The files have a table of their own.
    table: Table<'static>,
    query: String,
}

impl PlotView {
    pub fn of_collection(name: String) -> Self {
        Self::new(Source::Collection(name), Vec::new())
    }

    /// A plot of a collection with settings that are there already.
    pub fn with(plot: Plot) -> Self {
        let mut view = Self::new(plot.source.clone(), Vec::new());
        view.plot = Some(plot);
        view
    }

    /// A plot of the rows of a query. `columns` are the columns of its result.
    pub fn of_query(query: String, columns: Vec<Column>) -> Self {
        Self::new(Source::Query(query), columns)
    }

    fn new(source: Source, columns: Vec<Column>) -> Self {
        Self {
            source,
            columns,
            plot: None,
            drawn: None,
            reason: None,
            loading: None,
            stop: Arc::default(),
            is_stale: true,
            is_table: false,
        }
    }

    pub fn is_of(&self, source: &Source) -> bool {
        self.source == *source
    }

    /// Takes the settings of an earlier plot when the columns are the same.
    pub fn with_settings_of(mut self, earlier: &Self) -> Self {
        if self.columns == earlier.columns {
            let source = self.source.clone();
            self.plot = earlier.plot.clone().map(|plot| Plot { source, ..plot });
            self.is_table = earlier.is_table;
        }
        self
    }

    /// Reads the data again after a change.
    pub fn reload(&mut self) {
        self.is_stale = true;
    }

    #[cfg(test)]
    pub fn is_ready(&self) -> bool {
        !self.is_stale && self.loading.is_none()
    }

    #[cfg(test)]
    pub fn shape(&self) -> Option<&Shape> {
        self.drawn.as_ref().map(|drawn| &drawn.shape)
    }

    pub fn show(&mut self, ui: &mut Ui, db: &Database, snapshot: &Snapshot) -> Option<Action> {
        let catalog = snapshot.catalog();
        let fields = match fields(catalog, &self.source, &self.columns) {
            Ok(fields) => fields,
            Err(error) => {
                problem(ui, &error.to_string());
                return None;
            }
        };
        let source = &self.source;
        let plot = self.plot.get_or_insert_with(|| lobster_plot::suggest(source.clone(), &fields));
        let before = plot.clone();
        controls::show(ui, plot, &lobster_plot::columns(&fields));
        if self.is_stale || *plot != before {
            let plot = plot.clone();
            let checked = lobster_plot::check(&plot, &fields);
            self.start(ui, db, plot, checked);
        }
        match finished(&mut self.loading) {
            Some(Ok(drawn)) => (self.drawn, self.reason) = (Some(drawn), None),
            Some(Err(reason)) => self.reason = Some(reason),
            None => {}
        }
        ui.add_space(6.0);
        if let Some(reason) = &self.reason {
            ui.label(title("This plot does not fit the data", 16.0));
            problem(ui, reason);
            return None;
        }
        let Some(drawn) = &self.drawn else {
            ui.spinner();
            return None;
        };
        let id = picture_id(&drawn.shape.title, &drawn.query);
        let is_loading = self.loading.is_some();
        if self.is_table {
            return shot::frame(ui, id, |ui| {
                let action = show_head(ui, drawn, &mut self.is_table, is_loading);
                ui.add_space(8.0);
                show_table(ui, snapshot, &drawn.table);
                action
            });
        }
        // A low window scrolls, or a part of the plot could never be on the screen.
        let room = ui.available_height();
        let scroll = ScrollArea::vertical().id_salt("plot").auto_shrink([false, false]);
        let shown = scroll.show(ui, |ui| {
            shot::frame(ui, id, |ui| {
                let action = show_head(ui, drawn, &mut self.is_table, is_loading);
                ui.add_space(8.0);
                let height = (room - ui.min_rect().height() - 1.0).max(LEAST_HEIGHT);
                paint::show(ui, &drawn.shape, &drawn.query, height);
                action
            })
        });
        shown.inner
    }

    fn start(&mut self, ui: &Ui, db: &Database, plot: Plot, checked: Result<(), InputError>) {
        self.is_stale = false;
        self.stop.store(true, Ordering::Relaxed);
        self.loading = None;
        if let Err(error) = checked {
            self.reason = Some(error.to_string());
            return;
        }
        self.reason = None;
        self.stop = Arc::default();
        let (db, columns, stop) = (db.clone(), self.columns.clone(), Arc::clone(&self.stop));
        self.loading = Some(Task::start(ui.ctx(), move || {
            load(&db, &plot, &columns, stop).map_err(|error| error.to_string())
        }));
    }
}

impl Drop for PlotView {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn fields<'a>(
    catalog: &'a Catalog,
    source: &Source,
    columns: &[Column],
) -> Result<Fields<'a>, InputError> {
    match source {
        Source::Collection(name) => Fields::of_collection(catalog, name),
        Source::Query(_) => Ok(Fields::of_query(catalog, columns.to_vec())),
    }
}

/// Reads a plot from the newest data.
fn load(
    db: &Database,
    plot: &Plot,
    columns: &[Column],
    stop: Arc<AtomicBool>,
) -> Result<Drawn, Error> {
    let snapshot = db.read()?;
    let fields = fields(snapshot.catalog(), &plot.source, columns)?;
    let options =
        QueryOptions { max_rows: MAX_ROWS, cancel: Some(stop), ..QueryOptions::default() };
    let (query, shape) = read(&snapshot, plot, &fields, &options)?;
    let table = shape.table(Numbers::Exact).into_owned();
    Ok(Drawn { plot: plot.clone(), shape, table, query })
}

/// Reads a plot, and returns its query too. `options` must have `max_rows` of [`MAX_ROWS`].
pub fn read(
    snapshot: &Snapshot,
    plot: &Plot,
    fields: &Fields<'_>,
    options: &QueryOptions,
) -> Result<(String, Shape), Error> {
    let first = lobster_plot::first_query(plot, fields)?;
    let first = first.map(|text| snapshot.query(&text, options)).transpose()?;
    let query = lobster_plot::query(plot, fields, first.as_ref())?;
    let answer = snapshot.query(&query, options)?;
    let shape = lobster_plot::shape(plot, fields, first.as_ref(), &answer)?;
    Ok((query, shape))
}

/// The title of the plot, and what a person can do with it.
fn show_head(ui: &mut Ui, drawn: &Drawn, is_table: &mut bool, is_loading: bool) -> Option<Action> {
    let mut action = None;
    let head = ui.horizontal(|ui| {
        ui.set_min_height(32.0);
        ui.set_max_width(ui.available_width() - 120.0);
        ui.label(title(&drawn.shape.title, 20.0));
        if is_loading {
            ui.spinner();
        }
    });
    let id = picture_id(&drawn.shape.title, &drawn.query);
    if shot::is_of(ui.ctx(), id) {
        return None;
    }
    let mut corner = head.response.rect;
    corner.max.x = ui.max_rect().right();
    ui.scope_builder(UiBuilder::new().max_rect(corner), |ui| {
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            if icon_button(ui, icon::TERMINAL_WINDOW, "Open as a query").clicked() {
                action = Some(Action::Query(drawn.query.clone()));
            }
            let (sign, name) = if *is_table {
                (icon::CHART_BAR, "Show the plot")
            } else {
                (icon::TABLE, "Show the numbers")
            };
            if icon_button(ui, sign, name).clicked() {
                *is_table = !*is_table;
            }
            if icon_button(ui, icon::EXPORT, "Export this chart").clicked() {
                // A picture has the plot, and a table has a file type of its own.
                *is_table = false;
                let (title, data) = (drawn.shape.title.clone(), Data::Flat(drawn.shape.clone()));
                let shows = Some(Framed::Plot { plot: drawn.plot.clone(), has_blocks: false });
                let picture = Picture { id, title, data, note: None, shows };
                action = Some(Action::Share(Box::new(picture)));
            }
        });
    });
    action
}

fn show_table(ui: &mut Ui, snapshot: &Snapshot, table: &Table<'_>) {
    if table.rows.is_empty() {
        ui.label(note("No data", palette(ui)));
        return;
    }
    let grid = Grid {
        name: "plot numbers".into(),
        columns: table.columns.iter().map(|c| (c.name.as_str(), &c.ty)).collect(),
        rows: table.rows.len(),
        selected: None,
        sorted: None,
    };
    grid.show(ui, |ui, row, column| {
        grid::cell(ui, snapshot, &table.rows[row][column], &table.columns[column].ty);
    });
}
