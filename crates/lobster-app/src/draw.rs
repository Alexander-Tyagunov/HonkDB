//! The drawing of the charts.

use eframe::egui::{
    Align2, Color32, CornerRadius, FontId, Id, Mesh, Painter, Pos2, Rect, Response, Sense, Shape,
    Stroke, Ui, Vec2, pos2, vec2,
};

use crate::charts::{Chart, Kind, Time, or_empty, percent};
use crate::scale::{self, exact, month_name, month_short, month_step, short};
use crate::theme::{Palette, appear, note, palette, title};

const LEFT: f32 = 46.0;
const BOTTOM: f32 = 24.0;

/// Draws a chart. The movement at the start shows from where the values grow.
pub fn draw(ui: &mut Ui, chart: &Chart, height: f32) {
    let grow = appear(ui.ctx(), Id::unique(("grow", &chart.query)), 0.5);
    let size = vec2(ui.available_width(), height);
    let (area, response) = ui.allocate_exact_size(size, Sense::hover());
    if !ui.is_rect_visible(area) {
        return;
    }
    match &chart.kind {
        Kind::Bars { bars, total } => draw_bars(ui, area, &response, bars, *total, grow),
        Kind::Time(time) => draw_time(ui, area, &response, time, grow),
        Kind::Histogram { start, step, counts, median } => {
            draw_histogram(ui, area, &response, (*start, *step), counts, *median, grow);
        }
        Kind::Heat { names, first, rows } => {
            draw_heat(ui, area, &response, names, *first, rows, grow);
        }
    }
}

fn axis_font() -> FontId {
    FontId::proportional(11.5)
}

fn tip(response: &Response, name: &str, value: &str, more: &str) {
    response.clone().on_hover_ui_at_pointer(|ui| {
        let p = palette(ui);
        ui.label(note(name, p));
        ui.label(title(value, 16.0));
        if !more.is_empty() {
            ui.label(note(more, p));
        }
    });
}

/// The quiet lines behind a chart. Returns the place for the marks and the scale up.
fn levels(
    painter: &Painter,
    area: Rect,
    values: &mut dyn Iterator<Item = f64>,
    p: &Palette,
) -> (Rect, impl Fn(f64) -> f32 + use<>) {
    let (low, high) = values.fold((0.0_f64, 0.0_f64), |(a, b), v| (a.min(v), b.max(v)));
    let high = if high > low { high + (high - low) * 0.06 } else { low + 1.0 };
    let plot = Rect::from_min_max(area.min + vec2(LEFT, 8.0), area.max - vec2(8.0, BOTTOM));
    let y = move |v: f64| plot.bottom() - ((v - low) / (high - low)) as f32 * plot.height();
    for tick in scale::numbers(low, high, 4) {
        let at = y(tick.at);
        let color = if tick.at == 0.0 { p.muted.gamma_multiply(0.6) } else { p.line };
        painter.hline(plot.x_range(), at, Stroke::new(1.0, color));
        let text = pos2(plot.left() - 10.0, at);
        painter.text(text, Align2::RIGHT_CENTER, tick.text, axis_font(), p.muted);
    }
    (plot, y)
}

fn draw_time(ui: &Ui, area: Rect, response: &Response, time: &Time, grow: f32) {
    let p = palette(ui);
    let painter = ui.painter();
    let (plot, y) = levels(painter, area, &mut time.values.iter().copied(), p);
    let last = time.values.len() - 1;
    let x = |i: usize| plot.left() + plot.width() * i as f32 / last as f32;
    let at: Vec<Pos2> = time.values.iter().enumerate().map(|(i, v)| pos2(x(i), y(*v))).collect();

    let step = month_step(last as i64, (plot.width() / 78.0) as usize);
    for i in 0..=last {
        let month = time.first + i as i64;
        if month % step != 0 {
            continue;
        }
        let text = if step >= 12 { (month / 12).to_string() } else { month_name(month) };
        let align = if i == 0 {
            Align2::LEFT_TOP
        } else if i == last {
            Align2::RIGHT_TOP
        } else {
            Align2::CENTER_TOP
        };
        painter.text(pos2(x(i), plot.bottom() + 8.0), align, text, axis_font(), p.muted);
    }

    // The line comes from the left.
    let shown =
        Rect::from_min_max(area.min, pos2(plot.left() + plot.width() * grow + 6.0, area.bottom()));
    let marks = painter.with_clip_rect(shown.intersect(ui.clip_rect()));
    let mut wash = Mesh::default();
    let zero = y(0.0);
    let full = plot.height().max(1.0);
    for (i, point) in at.iter().enumerate() {
        let strength = 0.05 + 0.27 * (zero - point.y).abs() / full;
        wash.colored_vertex(*point, p.live.gamma_multiply(strength));
        wash.colored_vertex(pos2(point.x, zero), p.live.gamma_multiply(0.02));
        if i > 0 {
            let v = i as u32 * 2;
            wash.add_triangle(v - 2, v - 1, v);
            wash.add_triangle(v - 1, v, v + 1);
        }
    }
    marks.add(Shape::mesh(wash));
    let from = usize::from(time.partial[0]);
    let to = last - usize::from(time.partial[1]);
    if p.is_dark && from < to {
        marks.add(Shape::line(
            at[from..=to].to_vec(),
            Stroke::new(7.0, p.live.gamma_multiply(0.12)),
        ));
    }
    let line = Stroke::new(2.0, p.live);
    if from < to {
        marks.add(Shape::line(at[from..=to].to_vec(), line));
    }
    for (is_partial, pair) in
        [(time.partial[0], [at[0], at[1]]), (time.partial[1], [at[last - 1], at[last]])]
    {
        if is_partial {
            marks.extend(Shape::dashed_line(&pair, line, 4.0, 4.0));
        }
    }

    let Some(pointer) = response.hover_pos() else { return };
    let i = ((pointer.x - plot.left()) / plot.width() * last as f32).round().clamp(0.0, last as f32)
        as usize;
    painter.vline(at[i].x, plot.y_range(), Stroke::new(1.0, p.muted.gamma_multiply(0.7)));
    painter.circle(at[i], 5.0, p.live, Stroke::new(2.0, p.raised));
    let is_part = (i == 0 && time.partial[0]) || (i == last && time.partial[1]);
    let more = if is_part { "Only a part of this month has data".into() } else { change(time, i) };
    tip(response, &month_name(time.first + i as i64), &exact(time.values[i]), &more);
}

/// The change from the month before.
fn change(time: &Time, i: usize) -> String {
    let before = i.checked_sub(1).filter(|b| *b > 0 || !time.partial[0]).map(|b| time.values[b]);
    before.filter(|b| *b > 0.0).map_or_else(String::new, |before| {
        let part = time.values[i] / before - 1.0;
        let sign = if part >= 0.0 { "+" } else { "" };
        format!("{sign}{} from the month before", percent(part))
    })
}

/// Bars from left to right, with the name before and the number after each bar.
fn draw_bars(
    ui: &Ui,
    area: Rect,
    response: &Response,
    bars: &[(String, f64)],
    total: f64,
    grow: f32,
) {
    let p = palette(ui);
    let max = bars.iter().map(|(_, value)| value.abs()).fold(0.0, f64::max);
    if max <= 0.0 {
        return;
    }
    let font = FontId::proportional(13.0);
    let left = area.left() + (area.width() * 0.34).min(180.0);
    let full = area.right() - left - 62.0;
    let line = (area.height() / bars.len() as f32).min(34.0);
    let names = Rect::from_x_y_ranges(area.left()..=left - 12.0, area.y_range());
    let names = ui.painter().with_clip_rect(names.intersect(ui.clip_rect()));
    let pointed = response.hover_pos().map(|at| ((at.y - area.top()) / line) as usize);
    for (i, (name, value)) in bars.iter().enumerate() {
        let y = area.top() + line * (i as f32 + 0.5);
        let is_quiet = pointed.is_some_and(|at| at != i && at < bars.len());
        names.text(pos2(area.left(), y), Align2::LEFT_CENTER, or_empty(name), font.clone(), p.ink);
        let height = (line * 0.5).min(14.0);
        // The empty part shows the size of the first bar.
        let track = Rect::from_min_size(pos2(left, y - height / 2.0), vec2(full, height));
        ui.painter().rect_filled(track, 4.0, p.line.gamma_multiply(0.35));
        let width = full * (value.abs() / max) as f32 * grow;
        let bar = Rect::from_min_size(track.min, vec2(width.max(1.0), height));
        let color = if *value < 0.0 { p.series[1] } else { p.series[0] };
        let color = if is_quiet { color.gamma_multiply(0.45) } else { color };
        let radius = CornerRadius { nw: 0, sw: 0, ne: 4, se: 4 };
        ui.painter().rect_filled(bar, radius, color);
        let at = pos2(area.right(), y);
        ui.painter().text(at, Align2::RIGHT_CENTER, short(*value), font.clone(), p.ink);
    }
    if let Some((name, value)) = pointed.and_then(|i| bars.get(i)) {
        let is_share = total > 0.0 && *value >= 0.0;
        let more = if is_share {
            format!("{} of the total", percent(value / total))
        } else {
            String::new()
        };
        tip(response, or_empty(name), &exact(*value), &more);
    }
}

fn draw_histogram(
    ui: &Ui,
    area: Rect,
    response: &Response,
    (start, step): (f64, f64),
    counts: &[u32],
    median: f64,
    grow: f32,
) {
    let p = palette(ui);
    let painter = ui.painter();
    let (plot, y) = levels(painter, area, &mut counts.iter().map(|c| f64::from(*c)), p);
    let end = start + step * counts.len() as f64;
    let x = |v: f64| plot.left() + ((v - start) / (end - start)) as f32 * plot.width();
    let width = plot.width() / counts.len() as f32;
    let pointed = response.hover_pos().filter(|at| plot.x_range().contains(at.x));
    let pointed = pointed.map(|at| ((at.x - plot.left()) / width) as usize);
    for (i, count) in counts.iter().enumerate().filter(|(_, count)| **count > 0) {
        let left = plot.left() + width * i as f32;
        let height = (plot.bottom() - y(f64::from(*count))) * grow;
        let bar = Rect::from_min_max(
            pos2(left + 1.0, plot.bottom() - height.max(1.0)),
            pos2(left + width - 1.0, plot.bottom()),
        );
        let is_quiet = pointed.is_some_and(|at| at != i);
        let color = if is_quiet { p.series[0].gamma_multiply(0.45) } else { p.series[0] };
        painter.rect_filled(bar, CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 }, color);
    }
    for tick in scale::numbers(start, end, (plot.width() / 80.0) as usize) {
        let at = pos2(x(tick.at), plot.bottom() + 8.0);
        painter.text(at, Align2::CENTER_TOP, tick.text, axis_font(), p.muted);
    }
    let at = x(median);
    let line = [pos2(at, plot.top()), pos2(at, plot.bottom())];
    painter.extend(Shape::dashed_line(&line, Stroke::new(1.5, p.muted), 6.0, 4.0));
    let is_left = at < plot.center().x;
    let (shift, align) = if is_left { (8.0, Align2::LEFT_TOP) } else { (-8.0, Align2::RIGHT_TOP) };
    let text = format!("Median {}", short(median));
    painter.text(pos2(at + shift, plot.top()), align, text, axis_font(), p.ink);
    if let Some((i, count)) = pointed.and_then(|i| Some((i, counts.get(i)?))) {
        let from = start + i as f64 * step;
        let name = format!("{} to {}", exact(from), exact(from + step));
        let all: u32 = counts.iter().sum();
        let share = format!("{} of the records", percent(f64::from(*count) / f64::from(all)));
        tip(response, &name, &exact(f64::from(*count)), &share);
    }
}

fn draw_heat(
    ui: &Ui,
    area: Rect,
    response: &Response,
    names: &[String],
    first: i64,
    rows: &[Vec<f64>],
    grow: f32,
) {
    let p = palette(ui);
    let painter = ui.painter();
    let left = area.left() + (area.width() * 0.2).min(110.0);
    let plot = Rect::from_min_max(pos2(left, area.top()), area.max - vec2(0.0, BOTTOM));
    let columns = rows[0].len();
    let cell = vec2(plot.width() / columns as f32, (plot.height() / rows.len() as f32).min(38.0));
    let max = rows.iter().flatten().copied().fold(0.0, f64::max).max(f64::EPSILON);
    let clip = Rect::from_x_y_ranges(area.left()..=left - 8.0, area.y_range());
    let labels = painter.with_clip_rect(clip.intersect(ui.clip_rect()));
    let place = |row: usize, column: usize| {
        let at = plot.min + vec2(column as f32 * cell.x, row as f32 * cell.y);
        Rect::from_min_size(at, cell).shrink(1.0)
    };
    for (r, row) in rows.iter().enumerate() {
        let at = pos2(area.left(), place(r, 0).center().y);
        let font = FontId::proportional(13.0);
        labels.text(at, Align2::LEFT_CENTER, or_empty(&names[r]), font, p.ink);
        for (c, value) in row.iter().enumerate() {
            // The columns come from left to right.
            let on = (grow * (columns as f32 + 6.0) - c as f32).clamp(0.0, 6.0) / 6.0;
            let color = shade(p, value / max).gamma_multiply(on);
            painter.rect_filled(place(r, c), 4.0, color);
        }
    }
    let bottom = place(rows.len() - 1, 0).bottom() + 8.0;
    let every = month_step(columns as i64, (plot.width() / 46.0) as usize);
    for c in 0..columns {
        let month = first + c as i64;
        if month % every == 0 {
            let at = pos2(place(0, c).center().x, bottom);
            let text =
                if month % 12 == 0 { (month / 12).to_string() } else { month_short(month).into() };
            painter.text(at, Align2::CENTER_TOP, text, axis_font(), p.muted);
        }
    }
    let Some(pointer) = response.hover_pos() else { return };
    let at: Vec2 = (pointer - plot.min) / cell;
    if at.x < 0.0 || at.y < 0.0 {
        return;
    }
    let (r, c) = (at.y as usize, at.x as usize);
    if let Some(value) = rows.get(r).and_then(|row| row.get(c)) {
        let ring = Stroke::new(1.5, p.ink);
        painter.rect_stroke(place(r, c), 4.0, ring, eframe::egui::StrokeKind::Outside);
        let name = format!("{}, {}", or_empty(&names[r]), month_name(first + c as i64));
        tip(response, &name, &exact(*value), "");
    }
}

/// The color of a part of the highest value.
fn shade(p: &Palette, part: f64) -> Color32 {
    p.scale[0].lerp_to_gamma(p.scale[1], part.clamp(0.0, 1.0) as f32)
}
