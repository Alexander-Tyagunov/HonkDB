//! The first chart of the Charts page, drawn flat: one lane of bars for each name, all with one scale.
//!
//! No bar hides another one, and equal heights are equal numbers in all lanes.

use eframe::egui::{
    Align2, CornerRadius, CursorIcon, FontId, Id, Rect, Sense, Stroke, Ui, pos2, vec2,
};

use crate::app::Action;
use crate::charts::or_empty;
use crate::relief::Table;
use crate::scale::{exact, short};
use crate::theme::{appear, medium, note, palette, strong, title};

const NAMES: f32 = 132.0;
const TOTALS: f32 = 76.0;
const BOTTOM: f32 = 26.0;
/// The room over the highest bar, for its number.
const TOP: f32 = 18.0;
const GAP: f32 = 12.0;

/// The height for a number of lanes.
pub fn height(lanes: usize) -> f32 {
    let lane = (430.0 / lanes as f32).clamp(66.0, 108.0);
    lane * lanes as f32 + TOP + BOTTOM
}

/// Draws the table. A click on a bar shows its records.
pub fn show(ui: &mut Ui, table: &Table) -> Option<Action> {
    let (columns, rows) = (table.values[0].len(), table.names.len());
    let size = vec2(ui.available_width(), height(rows));
    let (area, response) = ui.allocate_exact_size(size, Sense::click());
    if !ui.is_rect_visible(area) {
        return None;
    }
    let p = palette(ui);
    let painter = ui.painter();
    let grow = appear(ui.ctx(), Id::unique(("lanes", &table.query)), 0.5);
    let plot = Rect::from_min_max(area.min + vec2(NAMES, TOP), area.max - vec2(TOTALS, BOTTOM));
    let lane = plot.height() / rows as f32;
    let width = plot.width() / columns as f32;
    let full = lane - GAP;
    let max = table.values[table.highest.0][table.highest.1].max(f64::EPSILON);
    let floor = |row: usize| plot.top() + lane * (row + 1) as f32;
    let pointed = response.hover_pos().filter(|at| plot.contains(*at)).map(|at| {
        let row = ((at.y - plot.top()) / lane) as usize;
        let column = ((at.x - plot.left()) / width) as usize;
        (row.min(rows - 1), column.min(columns - 1))
    });
    if let Some((_, column)) = pointed {
        let left = plot.left() + width * column as f32;
        let band = Rect::from_min_max(pos2(left, area.top()), pos2(left + width, plot.bottom()));
        painter.rect_filled(band, 4.0, p.live.gamma_multiply(0.10));
    }
    let small = FontId::proportional(11.5);
    // One line for each lane is enough, at the highest round number.
    let level = table.scale(max).pop();
    for (row, (name, values)) in table.names.iter().zip(&table.values).enumerate() {
        let floor = floor(row);
        if let Some(tick) = &level {
            let y = floor - (tick.at / max) as f32 * full;
            painter.hline(plot.x_range(), y, Stroke::new(1.0, p.line.gamma_multiply(0.6)));
            let at = pos2(plot.left() - 8.0, y);
            painter.text(at, Align2::RIGHT_CENTER, &tick.text, small.clone(), p.muted);
        }
        painter.hline(plot.x_range(), floor, Stroke::new(1.0, p.muted.gamma_multiply(0.6)));
        let clip = Rect::from_min_max(
            pos2(area.left(), floor - lane),
            pos2(plot.left() - 42.0, floor + 4.0),
        );
        let is_pointed = pointed.is_some_and(|(r, _)| r == row);
        let font = FontId::new(13.5, if is_pointed { strong() } else { medium() });
        let at = pos2(area.left(), floor - 9.0);
        let names = painter.with_clip_rect(clip.intersect(ui.clip_rect()));
        names.text(at, Align2::LEFT_CENTER, or_empty(name), font, p.ink);
        for (column, value) in values.iter().enumerate() {
            let tall = (value / max) as f32 * full * grow;
            let left = plot.left() + width * column as f32;
            let gap = (width * 0.16).clamp(1.0, 5.0);
            let bar = Rect::from_min_max(
                pos2(left + gap / 2.0, floor - tall),
                pos2(left + width - gap / 2.0, floor),
            );
            let is_highest = (row, column) == table.highest;
            let ink = if is_highest { p.hot } else { p.mark };
            let corner = CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 };
            painter.rect_filled(bar, corner, ink);
            let is_shown = pointed.map_or(is_highest && grow >= 1.0, |(_, c)| c == column);
            if is_shown {
                let half =
                    painter.layout_no_wrap(short(*value), FontId::new(12.0, strong()), p.ink);
                let wide = half.size();
                let center =
                    bar.center().x.clamp(plot.left() + wide.x / 2.0, plot.right() - wide.x / 2.0);
                let place = pos2(center - wide.x / 2.0, bar.top() - wide.y - 1.0);
                let plate = Rect::from_min_size(place, wide).expand2(vec2(3.0, 0.0));
                painter.rect_filled(plate, 3.0, p.base.gamma_multiply(0.85));
                painter.galley(place, half, p.ink);
            }
        }
        let sum: f64 = values.iter().sum();
        let at = pos2(area.right(), floor - 9.0);
        painter.text(at, Align2::RIGHT_CENTER, short(sum), FontId::new(13.5, strong()), p.ink);
    }
    let at = pos2(area.right(), area.top() + 2.0);
    painter.text(at, Align2::RIGHT_TOP, "Total", small.clone(), p.muted);
    for (at, text) in table.marks(columns, (plot.width() / 84.0) as usize) {
        let x = plot.left() + width * at;
        painter.text(
            pos2(x, plot.bottom() + 8.0),
            Align2::CENTER_TOP,
            text,
            small.clone(),
            p.muted,
        );
    }
    let (row, column) = pointed?;
    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    response.clone().on_hover_ui_at_pointer(|ui| {
        ui.label(title(exact(table.values[row][column]), 18.0));
        ui.label(format!("{}, {}", or_empty(&table.names[row]), table.column_name(column)));
        ui.label(note("Click to see these records", palette(ui)));
    });
    response.clicked().then(|| table.browse(row, column))
}
