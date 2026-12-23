//! One click shows the charts of a collection and its records in 3D.

use eframe::egui::{ComboBox, ScrollArea, Ui};
use lobster_core::{Collection, Database, Snapshot, Type};

use crate::app::Action;
use crate::charts::{self, Chart, Measure};
use crate::grid::is_number;
use crate::scatter::Scatter;
use crate::task::{Task, finished};
use crate::theme::{palette, title};

/// The sum of a field with such a name says nothing.
const NOT_ADDITIVE: [&str; 9] =
    ["price", "rate", "age", "year", "percent", "score", "lat", "lon", "zip"];

pub struct Analysis {
    collection: String,
    /// `None` until the first frame, which selects a field from the schema.
    measure: Option<Measure>,
    charts: Vec<Chart>,
    loading: Option<Task<Vec<Chart>>>,
    scatter: Option<Scatter>,
}

impl Analysis {
    pub fn new(collection: &str) -> Self {
        Self {
            collection: collection.to_owned(),
            measure: None,
            charts: Vec::new(),
            loading: None,
            scatter: None,
        }
    }

    #[cfg(test)]
    pub fn is_ready(&self) -> bool {
        let scatter = self.scatter.as_ref().is_none_or(Scatter::is_ready);
        self.measure.is_some() && self.loading.is_none() && scatter
    }

    pub fn show(&mut self, ui: &mut Ui, db: &Database, snapshot: &Snapshot) -> Option<Action> {
        let schema = snapshot.catalog().collection(&self.collection).ok()?;
        if self.measure.is_none() {
            self.scatter = Scatter::new(snapshot, schema);
            self.load(ui, db, first_measure(schema));
        }
        if let Some(charts) = finished(&mut self.loading) {
            self.charts = charts;
        }
        self.show_measures(ui, db, schema);
        ui.add_space(8.0);
        let mut action = None;
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if self.charts.is_empty() && self.loading.is_none() {
                ui.label("There is nothing to chart yet. Add dates, numbers, links or categories.");
            }
            let columns = if ui.available_width() > 760.0 { 2 } else { 1 };
            for pair in self.charts.chunks(columns) {
                ui.columns(columns, |uis| {
                    for (ui, chart) in uis.iter_mut().zip(pair) {
                        ui.label(title(&chart.title, 15.5));
                        charts::draw(ui, chart);
                        if ui.link("Open as a query").on_hover_text(&chart.query).clicked() {
                            action = Some(Action::Query(chart.query.clone()));
                        }
                        ui.add_space(18.0);
                    }
                });
            }
            if let Some(scatter) = &mut self.scatter {
                scatter.show(ui, db);
            }
        });
        action
    }

    fn show_measures(&mut self, ui: &mut Ui, db: &Database, schema: &Collection) {
        let Some(current) = self.measure.clone() else { return };
        let mut chosen = current.clone();
        ui.horizontal(|ui| {
            ui.colored_label(palette(ui).muted, "Measure");
            ComboBox::from_id_salt("measure").selected_text(chosen.name()).show_ui(ui, |ui| {
                ui.selectable_value(&mut chosen, Measure::Count, Measure::Count.name());
                for field in schema.fields.iter().filter(|f| is_number(&f.ty)) {
                    let sum = Measure::Sum(field.name.clone());
                    let name = sum.name();
                    ui.selectable_value(&mut chosen, sum, name);
                }
            });
            if self.loading.is_some() {
                ui.spinner();
            }
        });
        if chosen != current {
            self.load(ui, db, chosen);
        }
    }

    fn load(&mut self, ui: &Ui, db: &Database, measure: Measure) {
        let (db, collection) = (db.clone(), self.collection.clone());
        self.measure = Some(measure.clone());
        self.loading = Some(Task::start(ui.ctx(), move || {
            let Ok(snapshot) = db.read() else { return Vec::new() };
            let Ok(schema) = snapshot.catalog().collection(&collection) else { return Vec::new() };
            charts::select(&snapshot, schema, &measure)
        }));
    }
}

/// The sum of the first amount, or the number of records.
fn first_measure(schema: &Collection) -> Measure {
    let is_additive = |name: &str| !NOT_ADDITIVE.iter().any(|word| name.contains(word));
    let number = [Type::Decimal, Type::Float, Type::Int]
        .into_iter()
        .find_map(|ty| schema.fields.iter().find(|f| f.ty == ty && is_additive(&f.name)));
    number.map_or(Measure::Count, |field| Measure::Sum(field.name.clone()))
}
