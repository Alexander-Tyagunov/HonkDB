//! Tables and cells that the views share.

use eframe::egui::{Align, Frame, Label, Layout, RichText, ScrollArea, Sense, Stroke, Ui, vec2};
use egui_extras::{Column, TableBuilder};
use egui_phosphor::regular as icon;
use lobster_core::{ID, QueryResult, Snapshot, Type, Value, Zone};

use crate::app::Action;
use crate::theme::{icons, note, palette};

pub const ROW_HEIGHT: f32 = 34.0;
const HEADER_HEIGHT: f32 = 38.0;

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

/// The time zone in which the app shows the database.
pub fn zone(snapshot: &Snapshot) -> Zone {
    snapshot.catalog().zone().unwrap_or(Zone::UTC)
}

/// Adds separators to the digits: `31500` becomes `31,500`.
pub fn with_separators(number: &str) -> String {
    let (sign, rest) = number.strip_prefix('-').map_or(("", number), |rest| ("-", rest));
    let (whole, fraction) = rest.split_at(rest.find('.').unwrap_or(rest.len()));
    let mut out = String::from(sign);
    for (i, digit) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out + fraction
}

/// A name for a record: its `name` or `title`, or its first field when that is text, or its id.
/// Another text field, for example a status, does not identify the record.
pub fn record_name(snapshot: &Snapshot, collection: &str, id: i64) -> String {
    let name = || {
        let schema = snapshot.catalog().collection(collection).ok()?;
        let named = schema.fields.iter().find(|f| ["name", "title"].contains(&f.name.as_str()));
        let field = named.or(schema.fields.first()).filter(|f| f.ty == Type::String)?;
        let record = snapshot.get(collection, u64::try_from(id).ok()?).ok()??;
        let name = text(&record.value(&field.name).ok()?, zone(snapshot));
        (!name.is_empty()).then_some(name)
    };
    name().unwrap_or_else(|| format!("{collection} {id}"))
}

/// Shows one value. A link shows the name of its record, and a click opens the record.
pub fn cell(ui: &mut Ui, snapshot: &Snapshot, value: &Value<'_>, ty: &Type) -> Option<Action> {
    let mut action = None;
    match (ty, value) {
        (Type::Link(target), Value::Int(id)) => {
            let name = record_name(snapshot, target, *id);
            if ui.link(name).on_hover_text(format!("{target} {id}")).clicked()
                && let Ok(id) = u64::try_from(*id)
            {
                action = Some(Action::ShowRecord { collection: target.clone(), id });
            }
        }
        (Type::Money(_), Value::Decimal(_)) => plain(ui, with_separators(&value.show(ty))),
        (Type::Int | Type::Decimal, value) => plain(ui, text(value, zone(snapshot))),
        (_, value) => plain(ui, text(value, zone(snapshot)).replace('\n', " ")),
    }
    action
}

pub fn plain(ui: &mut Ui, text: impl Into<RichText>) {
    // A click on the text must select the row.
    ui.add(Label::new(text.into()).truncate().selectable(false).sense(Sense::empty()));
}

/// A picture for a type.
fn type_icon(ty: &Type) -> &'static str {
    match ty {
        Type::Int | Type::Float | Type::Decimal => icon::HASH,
        Type::String => icon::TEXT_AA,
        Type::Date => icon::CALENDAR_BLANK,
        Type::Timestamp => icon::CLOCK,
        Type::Appointment => icon::CALENDAR_CHECK,
        Type::Bool => icon::TOGGLE_LEFT,
        Type::Json => icon::BRACKETS_CURLY,
        Type::File => icon::PAPERCLIP,
        Type::Link(_) => icon::LINK_SIMPLE,
        Type::Choice(_) => icon::LIST_BULLETS,
        Type::Money(_) => icon::MONEY,
    }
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
        // The smallest width and the best width.
        let limits = |(name, ty): &(&str, &Type)| match ty {
            _ if *name == ID => (48.0, 64.0),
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
            return limits.into_iter().map(|(_, width)| width * room / best).collect();
        }
        let part = ((room - least) / (best - least).max(1.0)).max(0.0);
        limits.into_iter().map(|(least, best)| least + (best - least) * part).collect()
    }

    pub fn show(self, ui: &mut Ui, add_cell: impl FnMut(&mut Ui, usize, usize)) -> GridClicks {
        let frame = Frame::new();
        frame.show(ui, |ui| self.show_table(ui, add_cell)).inner
    }

    fn show_table(
        self,
        ui: &mut Ui,
        mut add_cell: impl FnMut(&mut Ui, usize, usize),
    ) -> GridClicks {
        let mut clicks = GridClicks::default();
        let p = palette(ui);
        let widths = self.widths(ui.available_width());
        // The widths fit the panel. A new width of the panel makes them again.
        let salt = (&self.name, (ui.available_width() / 24.0) as i32);
        ScrollArea::horizontal().id_salt((&self.name, "sideways")).show(ui, |ui| {
            // Quiet lines: a column shows its edge only when the pointer can move it.
            ui.visuals_mut().widgets.noninteractive.bg_stroke = Stroke::NONE;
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
                            ui.with_layout(cell_layout(ty), |ui| {
                                let (arrow, ink) = match self.sorted {
                                    Some((sorted, true)) if sorted == *name => {
                                        (icon::ARROW_DOWN, p.live)
                                    }
                                    Some((sorted, false)) if sorted == *name => {
                                        (icon::ARROW_UP, p.live)
                                    }
                                    _ => (type_icon(ty), p.muted),
                                };
                                plain(
                                    ui,
                                    RichText::new(arrow).family(icons()).size(14.0).color(ink),
                                );
                                plain(ui, note(*name, p));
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
                                let line = Stroke::new(1.0, p.line.gamma_multiply(0.5));
                                let area = ui.max_rect().expand2(vec2(12.0, 0.0));
                                let painter = ui.painter().with_clip_rect(area);
                                painter.hline(area.x_range(), area.bottom() - 0.5, line);
                                ui.with_layout(cell_layout(ty), |ui| add_cell(ui, index, i));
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

/// Shows the rows of a query.
pub fn result(ui: &mut Ui, snapshot: &Snapshot, result: &QueryResult) -> Option<Action> {
    let mut action = None;
    let grid = Grid {
        name: "result".into(),
        columns: result.columns.iter().map(|c| (c.name.as_str(), &c.ty)).collect(),
        rows: result.rows.len(),
        selected: None,
        sorted: None,
    };
    grid.show(ui, |ui, row, column| {
        let clicked = cell(ui, snapshot, &result.rows[row][column], &result.columns[column].ty);
        action = action.take().or(clicked);
    });
    action
}
