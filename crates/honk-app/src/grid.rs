//! Tables and cells that the views share.

use std::borrow::Cow;

use eframe::egui::{
    Align, Color32, Label, Layout, Rangef, Rect, RichText, ScrollArea, Sense, Stroke, TextStyle,
    Ui, vec2,
};
use egui_extras::{Column, TableBuilder};
use egui_phosphor::regular as icon;
use honk_core::{ID, QueryResult, Type, Value, Zone};
use honk_plot::name_field;
pub use honk_plot::scale::with_separators;

use crate::app::Action;
use crate::data::Snapshot;
use crate::theme::{icons, note, palette};

pub const ROW_HEIGHT: f32 = 36.0;
/// The plate of a row is wider than its line.
const ROW_EDGE: f32 = 10.0;
const HEADER_HEIGHT: f32 = 30.0;

/// The most characters of a text in one line. No line of a window has a place for more.
const LINE: usize = 500;
/// The most characters of a text at first. A longer one makes each frame slow.
pub const LONG: usize = 10_000;
/// A table with more columns builds only the cells on the screen. A smaller one builds all of them, so that a
/// screen reader finds them.
const MANY_COLUMNS: usize = 100;

/// Returns `true` for types that align to the right.
pub fn is_number(ty: &Type) -> bool {
    matches!(ty, Type::Int | Type::Float | Type::Decimal | Type::Money(_))
}

/// The text of a value. Null is empty, and a time is a local time with its offset.
pub fn text(value: &Value<'_>, zone: Zone) -> String {
    match value {
        Value::Null => String::new(),
        Value::Timestamp(at) => zone.show(*at).replacen('T', " ", 1),
        Value::Appointment(at) => {
            at.to_string().replacen('T', " ", 1).replace('[', " ").replace(']', "")
        }
        value => value.to_string(),
    }
}

/// The start of a text, with a sign when that is not all.
pub fn start_of(text: &str, most: usize) -> Cow<'_, str> {
    match text.char_indices().nth(most) {
        Some((end, _)) => format!("{}…", &text[..end]).into(),
        None => text.into(),
    }
}

/// The start of a text for one line.
pub fn one_line(text: &str) -> String {
    start_of(text, LINE).replace('\n', " ")
}

/// The text of a value for one line.
pub fn line(value: &Value<'_>, zone: Zone) -> String {
    match value {
        Value::Str(text) | Value::Json(text) => one_line(text),
        value => text(value, zone),
    }
}

/// The time zone in which the app shows the database.
pub fn zone(snapshot: &Snapshot) -> Zone {
    snapshot.catalog().zone().unwrap_or(Zone::UTC)
}

/// A name for a record: the text of its [`name_field`], or its id.
pub fn record_name(snapshot: &Snapshot, collection: &str, id: i64) -> String {
    let name = || {
        let field = name_field(snapshot.catalog().collection(collection).ok()?)?;
        let record = snapshot.get(collection, u64::try_from(id).ok()?).ok()??;
        let name = line(&record.value(&field.name).ok()?, zone(snapshot));
        (!name.is_empty()).then_some(name)
    };
    name().unwrap_or_else(|| format!("{collection} {id}"))
}

/// The name of a record and its collection. A record without a name has the collection in its name.
pub fn name_in(name: &str, collection: &str, id: u64) -> String {
    if name == format!("{collection} {id}") {
        return name.to_owned();
    }
    format!("{name} in {collection}")
}

/// Shows one value. A link shows the name of its record, and a click opens the record.
pub fn cell(ui: &mut Ui, snapshot: &Snapshot, value: &Value<'_>, ty: &Type) -> Option<Action> {
    cell_in(ui, snapshot, zone(snapshot), (value, ty))
}

/// The same with the times in another zone.
fn cell_in(
    ui: &mut Ui,
    snapshot: &Snapshot,
    zone: Zone,
    (value, ty): (&Value<'_>, &Type),
) -> Option<Action> {
    let mut action = None;
    match (ty, value) {
        (Type::Link(target), Value::Int(id)) => {
            let name = RichText::new(record_name(snapshot, target, *id)).color(palette(ui).ink);
            if ui.link(name).on_hover_text(format!("{target} {id}")).clicked()
                && let Ok(id) = u64::try_from(*id)
            {
                action = Some(Action::ShowRecord { collection: target.clone(), id });
            }
        }
        (_, Value::Choice(place, name)) => {
            dot(ui, *place);
            plain(ui, name.as_ref());
        }
        (Type::Money(_), Value::Decimal(_)) => plain(ui, with_separators(&value.show(ty))),
        (_, value) => plain(ui, line(value, zone)),
    }
    action
}

/// A dot with the color of a choice. The colors start again after the last one.
pub fn dot(ui: &mut Ui, place: u16) {
    let dots = palette(ui).dots;
    // As high as the text after it, so that both have one middle.
    let height = ui.text_style_height(&TextStyle::Body);
    let (area, _) = ui.allocate_exact_size(vec2(7.0, height), Sense::empty());
    ui.painter().circle_filled(area.center(), 3.5, dots[usize::from(place) % dots.len()]);
}

pub fn plain(ui: &mut Ui, text: impl Into<RichText>) {
    // A click on the text must select the row.
    ui.add(Label::new(text.into()).truncate().selectable(false).sense(Sense::empty()));
}

/// A small sign after or before a text.
fn sign(ui: &mut Ui, icon: &str) {
    let ink = palette(ui).muted;
    plain(ui, RichText::new(icon).family(icons()).size(13.0).color(ink));
}

/// The layout of a column.
pub fn cell_layout(ty: &Type) -> Layout {
    if is_number(ty) {
        Layout::right_to_left(Align::Center)
    } else {
        Layout::left_to_right(Align::Center)
    }
}

/// A table that builds only the rows on the screen.
pub struct Grid<'a> {
    /// Makes the scroll position of each table its own.
    pub name: String,
    /// The columns: name and type.
    pub columns: Vec<(&'a str, &'a Type)>,
    pub rows: usize,
    pub selected: Option<usize>,
    /// The sorted column. `true` means from high to low.
    pub sorted: Option<(&'a str, bool)>,
}

/// A click in a [`Grid`].
#[derive(Default)]
pub struct GridClicks {
    pub header: Option<usize>,
    pub row: Option<usize>,
}

impl Grid<'_> {
    /// The widths of the columns. They fill the panel, and get smaller to fit in a narrow one.
    /// The result is wider than the panel only when all columns have their smallest width.
    fn widths(&self, available: f32) -> Vec<f32> {
        /// The space between two columns.
        const GAP: f32 = 24.0;
        const ID_WIDTH: f32 = 52.0;
        // The smallest width and the best width.
        let limits = |(name, ty): &(&str, &Type)| match ty {
            _ if *name == ID => (48.0, ID_WIDTH),
            Type::Timestamp => (170.0, 200.0),
            Type::Appointment => (210.0, 250.0),
            Type::Bool => (60.0, 80.0),
            Type::String | Type::Json | Type::File | Type::Link(_) => (90.0, 150.0),
            _ => (84.0, 104.0),
        };
        let limits: Vec<(f32, f32)> = self.columns.iter().map(limits).collect();
        let room = available - self.columns.len() as f32 * GAP - 8.0;
        let least: f32 = limits.iter().map(|l| l.0).sum();
        let best: f32 = limits.iter().map(|l| l.1).sum();
        if room >= best {
            // The column of the ids keeps its width, because its texts are short.
            let fixed = if self.columns.first().is_some_and(|(name, _)| *name == ID) {
                ID_WIDTH
            } else {
                0.0
            };
            let grow = (room - fixed) / (best - fixed).max(1.0);
            let width = |(i, (_, width)): (usize, (f32, f32))| {
                if i == 0 && fixed > 0.0 { width } else { width * grow }
            };
            return limits.into_iter().enumerate().map(width).collect();
        }
        let part = ((room - least) / (best - least).max(1.0)).max(0.0);
        limits.into_iter().map(|(least, best)| least + (best - least) * part).collect()
    }

    pub fn show(self, ui: &mut Ui, mut add_cell: impl FnMut(&mut Ui, usize, usize)) -> GridClicks {
        let mut clicks = GridClicks::default();
        let p = palette(ui);
        let widths = self.widths(ui.available_width());
        let line = ui.available_rect_before_wrap().x_range();
        let has_many = self.columns.len() > MANY_COLUMNS;
        let is_seen = |ui: &Ui| !has_many || ui.is_rect_visible(ui.max_rect());
        // The widths fit the panel. A new width of the panel makes them again.
        let salt = (&self.name, (ui.available_width() / 24.0) as i32);
        ScrollArea::horizontal().id_salt((&self.name, "sideways")).show(ui, |ui| {
            // Quiet lines: a column shows its edge only when the pointer can move it.
            ui.visuals_mut().widgets.noninteractive.bg_stroke = Stroke::NONE;
            // `show_row` paints one plate for the whole row.
            ui.visuals_mut().selection.bg_fill = Color32::TRANSPARENT;
            ui.visuals_mut().selection.stroke.color = p.ink;
            ui.visuals_mut().table.hovered_row_fill = Some(Color32::TRANSPARENT);
            let mut table = TableBuilder::new(ui)
                .id_salt(salt)
                .striped(false)
                .sense(Sense::click())
                .auto_shrink([false, false]);
            for width in widths {
                table =
                    table.column(Column::initial(width).at_least(48.0).clip(true).resizable(true));
            }
            table
                .header(HEADER_HEIGHT, |mut header| {
                    for (i, (name, ty)) in self.columns.iter().enumerate() {
                        let (_, response) = header.col(|ui| {
                            if !is_seen(ui) {
                                return;
                            }
                            ui.with_layout(cell_layout(ty), |ui| {
                                let arrow = self.sorted.filter(|(sorted, _)| sorted == name);
                                let arrow = arrow.map(|(_, down)| match down {
                                    true => icon::ARROW_DOWN,
                                    false => icon::ARROW_UP,
                                });
                                // The arrow is on the right side of the name in both layouts.
                                let is_right = is_number(ty);
                                if let Some(arrow) = arrow.filter(|_| is_right) {
                                    sign(ui, arrow);
                                }
                                plain(ui, note(start_of(name, LINE), p));
                                if let Some(arrow) = arrow.filter(|_| !is_right) {
                                    sign(ui, arrow);
                                }
                            });
                        });
                        if response.on_hover_text(ty.to_string()).clicked() {
                            clicks.header = Some(i);
                        }
                    }
                })
                .body(|body| {
                    body.rows(ROW_HEIGHT, self.rows, |mut row| {
                        let index = row.index();
                        row.set_selected(self.selected == Some(index));
                        for (i, (_, ty)) in self.columns.iter().enumerate() {
                            row.col(|ui| {
                                if i == 0 {
                                    show_row(ui, line, self.selected == Some(index));
                                }
                                if is_seen(ui) {
                                    ui.with_layout(cell_layout(ty), |ui| add_cell(ui, index, i));
                                }
                            });
                        }
                        if row.response().clicked() {
                            clicks.row = Some(index);
                        }
                    });
                });
        });
        clicks
    }
}

/// Paints the plate and the line of a row, before the text of its cells.
fn show_row(ui: &Ui, line: Rangef, is_selected: bool) {
    let p = palette(ui);
    let row = Rect::from_x_y_ranges(line, ui.max_rect().y_range());
    // A row can be partly outside of the table.
    let seen = Rect::from_x_y_ranges(line.expand(ROW_EDGE), ui.clip_rect().y_range());
    let mut painter = ui.painter().clone();
    // The first cell paints for all cells of the row.
    painter.set_clip_rect(seen);
    let is_pointed = ui.ctx().rect_contains_pointer(ui.layer_id(), row.intersect(seen));
    if is_selected || is_pointed {
        let strength = if is_selected { 0.075 } else { 0.035 };
        let plate = row.expand2(vec2(ROW_EDGE, 0.0));
        painter.rect_filled(plate, 8.0, p.ink.gamma_multiply(strength));
    } else {
        let ink = p.ink.gamma_multiply(0.06);
        painter.hline(row.x_range(), row.bottom() - 0.5, Stroke::new(1.0, ink));
    }
}

/// Shows the rows of a query. Its times are in `zone`.
pub fn result(
    ui: &mut Ui,
    snapshot: &Snapshot,
    zone: Zone,
    result: &QueryResult,
) -> Option<Action> {
    let mut action = None;
    let grid = Grid {
        name: "result".into(),
        columns: result.columns.iter().map(|c| (c.name.as_str(), &c.ty)).collect(),
        rows: result.rows.len(),
        selected: None,
        sorted: None,
    };
    grid.show(ui, |ui, row, column| {
        let clicked =
            cell_in(ui, snapshot, zone, (&result.rows[row][column], &result.columns[column].ty));
        action = action.take().or(clicked);
    });
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_has_only_the_start_of_a_long_text() {
        let line = |text: &str| line(&Value::Str(text.into()), Zone::UTC);
        assert_eq!(line("ä\nb"), "ä b");
        let most = "ä".repeat(LINE);
        assert_eq!(line(&most), most);
        assert_eq!(line(&format!("{most}b")), format!("{most}…"));
    }

    #[test]
    fn a_table_with_many_columns_builds_only_the_ones_on_the_screen() {
        for (count, builds_all) in [(MANY_COLUMNS, true), (2000, false)] {
            let mut built = 0;
            let mut grid = |ui: &mut Ui| {
                crate::theme::install(ui.ctx());
                let columns = vec![("name", &Type::Int); count];
                let grid =
                    Grid { name: "a".into(), columns, rows: 1, selected: None, sorted: None };
                built = 0;
                grid.show(ui, |_, _, _| built += 1);
            };
            let ctx = eframe::egui::Context::default();
            for _ in 0..3 {
                ctx.run_ui(Default::default(), &mut grid).textures_delta.clear();
            }
            assert_eq!(built == count, builds_all, "{built} of {count}");
            assert!(built > 0);
        }
    }
}
