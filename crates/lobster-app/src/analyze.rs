//! One click shows the charts of a collection.

use eframe::egui::{Align, ComboBox, FontId, Layout, Margin, RichText, ScrollArea, Ui, UiBuilder, vec2};
use egui_phosphor::regular as icon;
use lobster_core::{Collection, Database, Snapshot, Type};

use crate::app::Action;
use crate::charts::{self, Chart, Fact, Kind, Measure, Page};
use crate::draw;
use crate::grid::is_number;
use crate::task::{Task, finished};
use crate::theme::{display, note, palette, title};
use crate::ui::{card, icon_button};

/// The sum of a field with such a name says nothing.
const NOT_ADDITIVE: [&str; 9] =
    ["price", "rate", "age", "year", "percent", "score", "lat", "lon", "zip"];
const GAP: f32 = 14.0;
/// The room for the scroll bar.
const BAR: f32 = 16.0;
const HEIGHT: f32 = 236.0;

pub struct Analysis {
    pub collection: String,
    /// `None` until the first frame, which selects a field from the schema.
    measure: Option<Measure>,
    page: Page,
    loading: Option<Task<Page>>,
}

impl Analysis {
    pub fn new(collection: &str) -> Self {
        let collection = collection.to_owned();
        Self { collection, measure: None, page: Page::default(), loading: None }
    }

    #[cfg(test)]
    pub fn is_ready(&self) -> bool {
        self.measure.is_some() && self.loading.is_none()
    }

    pub fn show(&mut self, ui: &mut Ui, db: &Database, snapshot: &Snapshot) -> Option<Action> {
        let schema = snapshot.catalog().collection(&self.collection).ok()?;
        if self.measure.is_none() {
            self.load(ui, db, first_measure(schema));
        }
        if let Some(page) = finished(&mut self.loading) {
            self.page = page;
        }
        self.show_measures(ui, db, schema);
        ui.add_space(4.0);
        let mut action = None;
        // The bar is in the margin of the window, and not over the charts.
        let mut area = ui.available_rect_before_wrap();
        area.max.x += BAR;
        let margin = Margin { right: BAR as i8, ..Margin::ZERO };
        let scroll = ScrollArea::vertical().auto_shrink([false, false]).content_margin(margin);
        let mut page = ui.new_child(UiBuilder::new().max_rect(area));
        scroll.show(&mut page, |ui| {
            // The shadow of a card must not be cut at the edge.
            ui.add_space(2.0);
            show_facts(ui, &self.page.facts);
            let charts = &self.page.charts;
            if charts.is_empty() && self.loading.is_none() {
                ui.label("There is nothing to chart yet. Add dates, numbers, links or categories.");
            }
            let is_wide = |chart: &&Chart| matches!(chart.kind, Kind::Time(_));
            for chart in charts.iter().filter(is_wide) {
                action = action.take().or(show_chart(ui, chart));
                ui.add_space(GAP);
            }
            let others: Vec<&Chart> = charts.iter().filter(|c| !is_wide(c)).collect();
            let columns = if ui.available_width() > 720.0 { 2 } else { 1 };
            for pair in others.chunks(columns) {
                let width = (ui.available_width() - GAP * (columns - 1) as f32) / columns as f32;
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
        action
    }

    fn show_measures(&mut self, ui: &mut Ui, db: &Database, schema: &Collection) {
        let Some(current) = self.measure.clone() else { return };
        let mut chosen = current.clone();
        ui.horizontal(|ui| {
            ui.label(note("Measure", palette(ui)));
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
            let Ok(snapshot) = db.read() else { return Page::default() };
            let Ok(schema) = snapshot.catalog().collection(&collection) else {
                return Page::default();
            };
            charts::select(&snapshot, schema, &measure)
        }));
    }
}

/// The numbers at the top, in one line without boxes, so that they read as one sentence.
fn show_facts(ui: &mut Ui, facts: &[Fact]) {
    if facts.is_empty() {
        return;
    }
    let p = palette(ui);
    let width = ui.available_width() / facts.len() as f32;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for fact in facts {
            ui.allocate_ui(vec2(width, 0.0), |ui| {
                ui.vertical(|ui| {
                    ui.set_width(width - 12.0);
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.label(note(&fact.name, p));
                    ui.label(RichText::new(&fact.value).font(FontId::new(30.0, display())));
                    ui.label(note(&fact.note, p));
                });
            });
        }
    });
    ui.add_space(18.0);
}

fn show_chart(ui: &mut Ui, chart: &Chart) -> Option<Action> {
    let mut action = None;
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        let p = palette(ui);
        let head = ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.set_max_width(ui.available_width() - 40.0);
            ui.label(title(&chart.title, 15.0));
            ui.label(note(&chart.what, p));
        });
        let mut corner = head.response.rect;
        corner.max.x = ui.max_rect().right();
        ui.scope_builder(UiBuilder::new().max_rect(corner), |ui| {
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                let open = icon_button(ui, icon::TERMINAL_WINDOW, "Open as a query");
                if open.clicked() {
                    action = Some(Action::Query(chart.query.clone()));
                }
            });
        });
        ui.add_space(8.0);
        draw::draw(ui, chart, HEIGHT);
    });
    action
}

/// The sum of the first amount, or the number of records.
fn first_measure(schema: &Collection) -> Measure {
    let is_additive = |name: &str| !NOT_ADDITIVE.iter().any(|word| name.contains(word));
    let number = [Type::Decimal, Type::Float, Type::Int]
        .into_iter()
        .find_map(|ty| schema.fields.iter().find(|f| f.ty == ty && is_additive(&f.name)));
    number.map_or(Measure::Count, |field| Measure::Sum(field.name.clone()))
}
