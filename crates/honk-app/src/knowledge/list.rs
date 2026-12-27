//! The same notes as a table, for a person who cannot use the picture or who wants to compare.

use honk_core::{Type, Value};

use super::*;
use crate::cited::with_codes;
use crate::grid::Grid;

const COLUMNS: [(&str, Type); 6] = [
    ("Note", Type::String),
    ("Text", Type::String),
    ("About", Type::String),
    ("Written by", Type::String),
    ("Links", Type::Int),
    ("Changed", Type::Timestamp),
];
const PLACE: (&str, Type) = ("Place", Type::Int);
/// The most characters of a text in a cell.
const CELL: usize = 160;

/// The column, and `true` from high to low. Without a column, the notes are in the order of their ids.
#[derive(Clone, Default, PartialEq)]
pub(super) struct Order {
    column: Option<usize>,
    is_down: bool,
}

/// The positions of the notes in the table, and what they are for.
#[derive(Default)]
pub(super) struct Rows {
    of: (String, u64, Order),
    all: Vec<usize>,
}

impl Knowledge {
    pub(super) fn show_list(
        &mut self,
        ui: &mut Ui,
        graph: &Graph,
        snapshot: &Snapshot,
    ) -> Option<Action> {
        ui.scope(|ui| {
            ui.set_max_width(560.0);
            self.show_search(ui, graph);
        });
        if let Some(answer) = &self.answer {
            answer.explain(ui);
        }
        ui.add_space(6.0);
        let area = ui.available_rect_before_wrap();
        let aside = if self.selected.is_some() { WIDTH + 14.0 } else { 0.0 };
        let table = Rect::from_min_max(area.min, area.max - vec2(aside, 0.0));
        ui.scope_builder(UiBuilder::new().max_rect(table), |ui| {
            self.show_table(ui, graph, snapshot);
        });
        let place = Rect::from_min_max(pos2(area.right() - WIDTH, area.top()), area.max);
        self.show_selected(ui, place, graph, snapshot)
    }

    fn show_table(&mut self, ui: &mut Ui, graph: &Graph, snapshot: &Snapshot) {
        let place = self.answer.as_ref().map(|_| PLACE);
        self.sort(graph);
        let rows: Vec<usize>;
        let rows = if let Some(answer) = &self.answer {
            rows = answer.found().iter().map(|node| node - graph.first_note).collect();
            &rows
        } else {
            &self.rows.all
        };
        let selected = self.selected.and_then(|node| node.checked_sub(graph.first_note));
        let selected = selected.and_then(|note| rows.iter().position(|row| *row == note));
        let first = usize::from(place.is_some());
        // The panel shows the rest, and the text needs the room.
        let count = if self.selected.is_some() { 3 } else { COLUMNS.len() };
        let columns = place.iter().chain(&COLUMNS[..count]).map(|(name, ty)| (*name, ty)).collect();
        let sorted = self.order.column.map(|i| (COLUMNS[i].0, self.order.is_down));
        let grid = Grid {
            name: "knowledge".into(),
            columns,
            rows: rows.len(),
            selected,
            sorted: sorted.filter(|_| place.is_none()),
        };
        let clicks = grid.show(ui, |ui, row, column| {
            let Some(it) = graph.notes.get(rows[row]) else { return };
            let Some(column) = column.checked_sub(first) else {
                grid::plain(ui, (row + 1).to_string());
                return;
            };
            if column == 0 {
                ui.style_mut().override_font_id = Some(FontId::new(13.5, medium()));
            } else {
                ui.visuals_mut().override_text_color = Some(palette(ui).muted);
            }
            let text = |text: &str| {
                let line = one_line(&start_of(text, CELL));
                with_codes(&line).unwrap_or(line)
            };
            match column {
                0 => grid::plain(ui, text(&it.topic)),
                1 => grid::plain(ui, text(&it.text)),
                2 => grid::plain(ui, it.about.as_deref().unwrap_or("whole database")),
                3 => grid::plain(ui, text(&it.by)),
                4 => {
                    grid::plain(ui, graph.around(graph.first_note + rows[row]).count().to_string());
                }
                _ => {
                    let time = Value::Timestamp(it.updated);
                    grid::cell(ui, snapshot, &time, &Type::Timestamp);
                }
            }
        });
        let mut chosen = clicks.row;
        // The arrow keys go through the table when no other control has them.
        if ui.ctx().memory(|memory| memory.focused().is_none()) {
            let (down, up) =
                ui.input(|i| (i.key_pressed(Key::ArrowDown), i.key_pressed(Key::ArrowUp)));
            if down && !rows.is_empty() {
                chosen = Some(selected.map_or(0, |row| (row + 1).min(rows.len() - 1)));
            } else if up {
                chosen = selected.map(|row| row.saturating_sub(1));
            }
        }
        let chosen = chosen.and_then(|row| rows.get(row)).map(|note| graph.first_note + note);
        if chosen.is_some() {
            self.select(graph, chosen);
        }
        if let Some(column) = clicks.header.and_then(|column| column.checked_sub(first))
            && place.is_none()
        {
            self.order = match &self.order {
                Order { column: Some(now), is_down: false } if *now == column => {
                    Order { column: Some(column), is_down: true }
                }
                Order { column: Some(now), .. } if *now == column => Order::default(),
                _ => Order { column: Some(column), is_down: false },
            };
        }
    }

    /// Makes the rows again only when the search, the notes or the order changed.
    fn sort(&mut self, graph: &Graph) {
        let of = (self.hits_for.0.clone(), self.hits_for.1, self.order.clone());
        if self.rows.of == of {
            return;
        }
        let mut all: Vec<usize> = (0..graph.notes.len()).filter(|at| self.is_hit(*at)).collect();
        let note = |at: &usize| &graph.notes[*at];
        match self.order.column {
            Some(0) => all.sort_by_cached_key(|at| note(at).topic.to_lowercase()),
            Some(1) => all.sort_by_cached_key(|at| note(at).text.to_lowercase()),
            Some(2) => all.sort_by(|a, b| note(a).about.cmp(&note(b).about)),
            Some(3) => all.sort_by(|a, b| note(a).by.cmp(&note(b).by)),
            Some(4) => all.sort_by_cached_key(|at| graph.around(graph.first_note + at).count()),
            Some(_) => all.sort_by_key(|at| note(at).updated),
            None => {}
        }
        if self.order.is_down {
            all.reverse();
        }
        self.rows = Rows { of, all };
    }
}
