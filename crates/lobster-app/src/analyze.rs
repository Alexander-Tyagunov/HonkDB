//! One click shows the charts of a collection.

use eframe::egui::{Align, Layout, Margin, ScrollArea, Ui, UiBuilder, vec2};
use egui_phosphor::regular as icon;
use lobster_core::{Collection, Type};
use lobster_plot::{Plot, short_name};

use crate::app::Action;
use crate::charts::{self, Chart, Fact, Kind, Measure, Page};
use crate::data::{Database, Snapshot};
use crate::draw;
use crate::files;
use crate::grid::is_number;
use crate::lanes;
use crate::mascot;
use crate::relief::{Look, Table};
use crate::share::{Data, Picture, picture_id};
use crate::shot;
use crate::space::Space;
use crate::task::{Task, finished};
use crate::theme::{note, palette, title};
use crate::ui::{fade_top, icon_button, picker, problem, tabs};

/// The sum of a field with such a name says nothing.
const NOT_ADDITIVE: [&str; 9] =
    ["price", "rate", "age", "year", "percent", "score", "lat", "lon", "zip"];
const GAP: f32 = 40.0;
/// The room for the scroll bar.
const BAR: f32 = 16.0;
const HEIGHT: f32 = 236.0;
/// The line with the measure and the numbers.
const FACTS: f32 = 48.0;
const NO_PLOT: &str = "No kind of plot can show this chart, so you cannot open it as a plot or make a live \
    frame from it.";

/// How the page shows the data.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Flat,
    /// The first chart as lit blocks.
    Blocks,
    /// Each record as a point.
    Records,
}

pub struct Analysis {
    pub collection: String,
    pub mode: Mode,
    /// `None` when the collection has no number and no date.
    pub space: Option<Space>,
    /// `None` until the first frame, which selects a field from the schema.
    pub measure: Option<Measure>,
    page: Page,
    look: Look,
    /// The first load also makes the space.
    loading: Option<Task<Loaded>>,
    error: Option<String>,
}

type Loaded = Result<(Page, Option<Space>), String>;

impl Analysis {
    pub fn new(schema: &Collection) -> Self {
        Self {
            collection: schema.name.clone(),
            mode: Mode::Flat,
            space: None,
            measure: None,
            page: Page::default(),
            look: Look::default(),
            loading: None,
            error: None,
        }
    }

    #[cfg(test)]
    pub fn is_ready(&self) -> bool {
        let is_space_ready = self.space.as_ref().is_none_or(Space::is_ready);
        self.measure.is_some()
            && self.loading.is_none()
            && (self.mode != Mode::Records || is_space_ready)
    }

    pub fn show(&mut self, ui: &mut Ui, db: &Database, snapshot: &Snapshot) -> Option<Action> {
        let schema = snapshot.catalog().collection(&self.collection).ok()?;
        if self.measure.is_none() {
            self.load(ui, db, first_measure(schema));
        }
        match finished(&mut self.loading) {
            Some(Ok((page, space))) => {
                (self.page, self.error) = (page, None);
                self.space = self.space.take().or(space);
            }
            Some(Err(error)) => (self.page, self.error) = (Page::default(), Some(error)),
            None => {}
        }
        self.show_measures(ui, db, schema);
        ui.add_space(4.0);
        if let Some(error) = &self.error {
            problem(ui, error);
            return None;
        }
        match (self.mode, &self.page.table, &mut self.space) {
            (Mode::Blocks, Some(table), _) => {
                return shot::frame(ui, picture_id(&table.title, &table.query), |ui| {
                    let data = || Data::Solid(files::of_table(table));
                    let head = Head::of_table(table);
                    let action = show_head(ui, 17.0, head, data);
                    let height = ui.available_height().max(240.0);
                    action.or(table.show_blocks(ui, &mut self.look, height))
                });
            }
            (Mode::Records, _, Some(space)) => {
                return shot::frame(ui, space.picture_id(), |ui| space.show(ui, db, snapshot));
            }
            _ => {}
        }
        let mut action = None;
        // The bar is in the margin of the window, and not over the charts.
        let mut area = ui.available_rect_before_wrap();
        area.max.x += BAR;
        let margin = Margin { right: BAR as i8, ..Margin::ZERO };
        let scroll = ScrollArea::vertical().auto_shrink([false, false]).content_margin(margin);
        let mut page = ui.new_child(UiBuilder::new().max_rect(area));
        let ui_height = area.height();
        let shown = scroll.show(&mut page, |ui| {
            ui.add_space(2.0);
            if let Some(table) = &self.page.table {
                action = shot::frame(ui, picture_id(&table.title, &table.query), |ui| {
                    let data = || Data::Flat(files::of_table(table));
                    let head = Head::of_table(table);
                    let action = show_head(ui, 17.0, head, data);
                    ui.add_space(8.0);
                    action.or(lanes::show(ui, table))
                });
                ui.add_space(GAP);
            }
            let charts = &self.page.charts;
            if charts.is_empty() && self.page.table.is_none() && self.loading.is_none() {
                ui.vertical_centered(|ui| {
                    ui.add_space(ui_height * 0.12);
                    mascot::show(ui, 200.0);
                    ui.label(title("Nothing to chart yet", 22.0));
                    ui.label("Add a field with dates, numbers, links or categories.");
                });
            }
            let is_wide = |chart: &&Chart| matches!(chart.kind, Kind::Time(_));
            for chart in charts.iter().filter(is_wide) {
                action = action.take().or(show_chart(ui, chart));
                ui.add_space(GAP);
            }
            let others: Vec<&Chart> = charts.iter().filter(|c| !is_wide(c)).collect();
            let columns = if ui.available_width() > 720.0 { 2 } else { 1 };
            for pair in others.chunks(columns) {
                // A chart without a neighbor gets the full width.
                let count = pair.len() as f32;
                let width = (ui.available_width() - GAP * (count - 1.0)) / count;
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = GAP;
                    for chart in pair {
                        ui.allocate_ui(vec2(width, 0.0), |ui| {
                            ui.vertical(|ui| action = action.take().or(show_chart(ui, chart)));
                        });
                    }
                });
                ui.add_space(GAP);
            }
        });
        let edge = area.expand2(vec2(24.0, 0.0));
        // The first chart of the page could be under it in a picture.
        if !shot::is_on(ui.ctx()) {
            fade_top(&page, edge, shown.state.clamped_offset().y);
        }
        action
    }

    /// What the charts measure, the numbers of the collection, and the forms of the first chart.
    fn show_measures(&mut self, ui: &mut Ui, db: &Database, schema: &Collection) {
        let Some(current) = self.measure.clone() else { return };
        let mut chosen = current.clone();
        ui.horizontal(|ui| {
            ui.set_height(FACTS);
            if self.mode == Mode::Records {
                let text = "Each point is a record. Its place comes from its fields";
                ui.label(note(text, palette(ui)));
            } else {
                picker("measure").selected_text(chosen.name()).show_ui(ui, |ui| {
                    ui.selectable_value(&mut chosen, Measure::Count, Measure::Count.name());
                    for field in schema.fields.iter().filter(|f| is_number(&f.ty)) {
                        let sum = Measure::Sum(field.name.clone());
                        let name = sum.name();
                        ui.selectable_value(&mut chosen, sum, name);
                    }
                });
            }
            if self.loading.is_some() {
                ui.spinner();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let mut modes = vec![(Mode::Flat, "", "Flat")];
                if self.page.table.is_some() {
                    modes.push((Mode::Blocks, "", "3D blocks"));
                }
                if self.space.is_some() {
                    modes.push((Mode::Records, "", "3D records"));
                }
                // Without a choice there is nothing to select.
                if modes.len() > 1 {
                    tabs(ui, "modes", &modes, &mut self.mode);
                }
                if self.mode == Mode::Flat {
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        show_facts(ui, &self.page.facts);
                    });
                }
            });
        });
        ui.separator();
        if chosen != current {
            self.load(ui, db, chosen);
        }
    }

    fn load(&mut self, ui: &Ui, db: &Database, measure: Measure) {
        let (db, collection) = (db.clone(), self.collection.clone());
        self.measure = Some(measure.clone());
        let is_new = self.space.is_none();
        self.loading = Some(Task::start(ui.ctx(), move || {
            let Ok(snapshot) = db.read() else { return Ok(Default::default()) };
            let Ok(schema) = snapshot.catalog().collection(&collection) else {
                return Ok(Default::default());
            };
            let space = if is_new { Space::new(&snapshot, schema) } else { None };
            Ok((charts::select(&snapshot, schema, &measure), space))
        }));
    }
}

/// The numbers of the collection, as many as fit. The pointer shows what each one means.
fn show_facts(ui: &mut Ui, facts: &[Fact]) {
    let p = palette(ui);
    ui.spacing_mut().item_spacing.x = 28.0;
    ui.add_space(8.0);
    for fact in facts {
        if ui.available_width() < 130.0 {
            return;
        }
        let shown = ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add_space(4.0);
            ui.label(note(&fact.name, p));
            ui.label(title(&fact.value, 18.0));
        });
        shown.response.on_hover_text(&fact.note);
    }
}

/// What stands over a chart.
#[derive(Clone, Copy)]
struct Head<'a> {
    title: &'a str,
    what: &'a str,
    query: &'a str,
    plot: Option<&'a Plot>,
}

impl<'a> Head<'a> {
    fn of_table(table: &'a Table) -> Self {
        let Table { title, what, query, plot, .. } = table;
        Self { title, what, query, plot: plot.as_ref() }
    }

    fn of_chart(chart: &'a Chart) -> Self {
        let Chart { title, what, query, plot, .. } = chart;
        Self { title, what, query, plot: plot.as_ref() }
    }
}

/// The answer, what it is about, and the ways to its query, to the Plot page and to a file. `data`
/// gives the numbers for a file, after a click.
fn show_head(
    ui: &mut Ui,
    size: f32,
    head: Head<'_>,
    data: impl FnOnce() -> Data,
) -> Option<Action> {
    let Head { title: text, what, query, plot } = head;
    let p = palette(ui);
    let head = ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.set_max_width(ui.available_width() - 120.0);
        // The title is in the picture of a chart too, so it is the one of the other files.
        ui.label(title(short_name(text), size));
        ui.label(note(what, p));
    });
    let id = picture_id(text, query);
    if shot::is_of(ui.ctx(), id) {
        return None;
    }
    let mut corner = head.response.rect;
    corner.max.x = ui.max_rect().right();
    let mut action = None;
    ui.scope_builder(UiBuilder::new().max_rect(corner), |ui| {
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if icon_button(ui, icon::TERMINAL_WINDOW, "Open as a query").clicked() {
                action = Some(Action::Query(query.to_owned()));
            }
            if icon_button(ui, icon::EXPORT, "Export this chart").clicked() {
                let note = plot.is_none().then_some(NO_PLOT);
                let (title, data) = (text.to_owned(), data());
                let picture = Picture { id, title, data, note, shows: None };
                action = Some(Action::Share(Box::new(picture)));
            }
            if let Some(plot) = plot
                && icon_button(ui, icon::CHART_PIE_SLICE, "Open as a plot").clicked()
            {
                action = Some(Action::Plot(Box::new(plot.clone())));
            }
        });
    });
    action
}

/// Space separates the charts, and not boxes.
fn show_chart(ui: &mut Ui, chart: &Chart) -> Option<Action> {
    shot::frame(ui, picture_id(&chart.title, &chart.query), |ui| {
        let action =
            show_head(ui, 16.0, Head::of_chart(chart), || Data::Flat(files::of_chart(chart)));
        ui.add_space(14.0);
        draw::draw(ui, chart, HEIGHT);
        action
    })
}

/// The sum of the first amount, or the number of records.
fn first_measure(schema: &Collection) -> Measure {
    let is_additive = |name: &str| !NOT_ADDITIVE.iter().any(|word| name.contains(word));
    let kinds: [fn(&Type) -> bool; 4] = [
        |ty| matches!(ty, Type::Money(_)),
        |ty| *ty == Type::Decimal,
        |ty| *ty == Type::Float,
        |ty| *ty == Type::Int,
    ];
    let number = kinds
        .into_iter()
        .find_map(|is_kind| schema.fields.iter().find(|f| is_kind(&f.ty) && is_additive(&f.name)));
    number.map_or(Measure::Count, |field| Measure::Sum(field.name.clone()))
}
