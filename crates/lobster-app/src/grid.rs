//! Tables and cells that the views share.

use eframe::egui::{Align, Label, Layout, RichText, ScrollArea, Sense, Ui};
use egui_extras::{Column, TableBuilder};
use lobster_core::{QueryResult, Snapshot, Type, Value};

use crate::app::Action;
use crate::theme::palette;

pub const ROW_HEIGHT: f32 = 28.0;
const HEADER_HEIGHT: f32 = 34.0;

/// Returns `true` for types that align to the right.
pub fn is_number(ty: &Type) -> bool {
    matches!(ty, Type::Int | Type::Float | Type::Decimal)
}

/// The text of a value. Null is empty.
pub fn text(value: &Value<'_>) -> String {
    if value.is_null() { String::new() } else { value.to_string() }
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
        let name = text(&record.value(&field.name).ok()?);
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
        (Type::Int | Type::Decimal, value) => plain(ui, text(value)),
        (_, value) => plain(ui, text(value).replace('\n', " ")),
    }
    action
}

fn plain(ui: &mut Ui, text: impl Into<RichText>) {
    // A click on the text must select the row.
    ui.add(Label::new(text.into()).truncate().selectable(false).sense(Sense::empty()));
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
    /// Shows the table. `add_cell` gets the row and the column.
    pub fn show(self, ui: &mut Ui, mut add_cell: impl FnMut(&mut Ui, usize, usize)) -> GridClicks {
        let mut clicks = GridClicks::default();
        let muted = palette(ui).muted;
        ScrollArea::horizontal().id_salt((&self.name, "sideways")).show(ui, |ui| {
            let mut table = TableBuilder::new(ui)
                .id_salt(&self.name)
                .striped(true)
                .sense(Sense::click())
                .auto_shrink([false, false]);
            for (name, ty) in &self.columns {
                let width = match ty {
                    _ if *name == "id" => 80.0,
                    Type::String | Type::Json | Type::Link(_) => 160.0,
                    _ => 110.0,
                };
                table =
                    table.column(Column::initial(width).at_least(60.0).clip(true).resizable(true));
            }
            table
                .header(HEADER_HEIGHT, |mut header| {
                    for (i, (name, ty)) in self.columns.iter().enumerate() {
                        let (_, response) = header.col(|ui| {
                            ui.with_layout(cell_layout(ty), |ui| {
                                let arrow = match self.sorted {
                                    Some((sorted, true)) if sorted == *name => " ⏷",
                                    Some((sorted, false)) if sorted == *name => " ⏶",
                                    _ => "",
                                };
                                plain(ui, RichText::new(format!("{name}{arrow}")).color(muted));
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
