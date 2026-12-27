//! The drawing of the charts.

use eframe::egui::{
    Align2, Color32, CornerRadius, FontId, Id, Mesh, Painter, Pos2, Rect, Response, Sense, Shape,
    Stroke, Ui, pos2, vec2,
};

use crate::charts::{Chart, Kind, Time, or_empty, percent};
use crate::insights::{at_part, signed, signed_number};
use crate::scale::{self, exact, month_name, month_step, short};
use crate::theme::{Palette, appear, note, palette, strong, title};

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
        Kind::Changes { bars, net } => draw_changes(ui, area, &response, bars, *net, grow),
        Kind::Columns { bars, answer } => draw_columns(ui, area, &response, bars, *answer, grow),
        Kind::Share { points, of } => draw_share(ui, area, &response, points, of, grow),
        Kind::Histogram { start, step, counts, middle } => {
            draw_histogram(ui, area, &response, (*start, *step), counts, *middle, grow);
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
        wash.colored_vertex(*point, p.ink.gamma_multiply(strength * 0.55));
        wash.colored_vertex(pos2(point.x, zero), Color32::TRANSPARENT);
        if i > 0 {
            let v = i as u32 * 2;
            wash.add_triangle(v - 2, v - 1, v);
            wash.add_triangle(v - 1, v, v + 1);
        }
    }
    marks.add(Shape::mesh(wash));
    let from = usize::from(time.partial[0]);
    let to = last - usize::from(time.partial[1]);
    let line = Stroke::new(1.75, p.ink);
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

    if grow >= 1.0
        && let Some(best) = time.highest()
    {
        painter.circle(at[best], 5.0, p.hot, Stroke::new(2.0, p.base));
        let is_right = at[best].x > plot.center().x;
        let (shift, align) =
            if is_right { (-10.0, Align2::RIGHT_CENTER) } else { (10.0, Align2::LEFT_CENTER) };
        let text = short(time.values[best]);
        painter.text(at[best] + vec2(shift, -6.0), align, text, FontId::new(13.0, strong()), p.ink);
    }
    let Some(pointer) = response.hover_pos() else { return };
    let i = ((pointer.x - plot.left()) / plot.width() * last as f32).round().clamp(0.0, last as f32)
        as usize;
    painter.vline(at[i].x, plot.y_range(), Stroke::new(1.0, p.muted.gamma_multiply(0.7)));
    painter.circle(at[i], 4.0, p.ink, Stroke::new(2.0, p.base));
    let is_part = (i == 0 && time.partial[0]) || (i == last && time.partial[1]);
    let more = if is_part { "Only a part of this month has data".into() } else { change(time, i) };
    tip(response, &month_name(time.first + i as i64), &exact(time.values[i]), &more);
}

/// The change from the month before, and from the same month one year before.
fn change(time: &Time, i: usize) -> String {
    let ends = [(1, "the month before"), (12, "one year before")];
    let lines = ends.into_iter().filter_map(|(back, name)| {
        let before = i.checked_sub(back).filter(|b| *b > 0 || !time.partial[0])?;
        let before = Some(time.values[before]).filter(|v| *v > 0.0)?;
        Some(format!("{} from {name}", signed(time.values[i] / before - 1.0)))
    });
    lines.collect::<Vec<_>>().join("\n")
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
        let height = (line * 0.5).min(17.0);
        let track = Rect::from_min_size(pos2(left, y - height / 2.0), vec2(full, height));
        let width = full * (value.abs() / max) as f32 * grow;
        let bar = Rect::from_min_size(track.min, vec2(width.max(1.0), height));
        // The first bar is the answer.
        let color = if i == 0 { p.hot } else { p.mark };
        let color = if is_quiet { color.gamma_multiply(0.55) } else { color };
        ui.painter().rect_filled(bar, CornerRadius::same(3), color);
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
        tip(response, &or_empty(name), &exact(*value), &more);
    }
}

/// Bars from a line in the middle: a rise goes to the right, and a fall to the left.
fn draw_changes(
    ui: &Ui,
    area: Rect,
    response: &Response,
    bars: &[(String, f64)],
    net: f64,
    grow: f32,
) {
    let p = palette(ui);
    let ends = bars.iter().fold((0.0_f64, 0.0_f64), |(a, b), (_, v)| (a.min(*v), b.max(*v)));
    let size = ends.1 - ends.0;
    if size <= 0.0 {
        return;
    }
    const NUMBER: f32 = 60.0;
    let font = FontId::proportional(13.0);
    let left = area.left() + (area.width() * 0.3).min(160.0);
    // A number stands after its bar, so each used side needs room for one.
    let from = left + if ends.0 < 0.0 { NUMBER } else { 0.0 };
    let to = area.right() - if ends.1 > 0.0 { NUMBER } else { 0.0 };
    let x = |v: f64| from + ((v - ends.0) / size) as f32 * (to - from);
    let line = (area.height() / bars.len() as f32).min(34.0);
    let names = Rect::from_x_y_ranges(area.left()..=left - 12.0, area.y_range());
    let names = ui.painter().with_clip_rect(names.intersect(ui.clip_rect()));
    let pointed = response.hover_pos().map(|at| ((at.y - area.top()) / line) as usize);
    for (i, (name, value)) in bars.iter().enumerate() {
        let y = area.top() + line * (i as f32 + 0.5);
        names.text(pos2(area.left(), y), Align2::LEFT_CENTER, or_empty(name), font.clone(), p.ink);
        let height = (line * 0.5).min(17.0);
        let end = x(0.0) + (x(*value) - x(0.0)) * grow;
        let bar = Rect::from_two_pos(pos2(x(0.0), y - height / 2.0), pos2(end, y + height / 2.0));
        let color = if i == 0 { p.hot } else { p.mark };
        let is_quiet = pointed.is_some_and(|at| at != i && at < bars.len());
        let color = if is_quiet { color.gamma_multiply(0.55) } else { color };
        ui.painter().rect_filled(bar, CornerRadius::same(3), color);
        let (shift, align) =
            if *value < 0.0 { (-8.0, Align2::RIGHT_CENTER) } else { (8.0, Align2::LEFT_CENTER) };
        let at = pos2(end + shift, y);
        ui.painter().text(at, align, signed_number(*value), font.clone(), p.ink);
    }
    let zero = Stroke::new(1.0, p.muted.gamma_multiply(0.6));
    let bottom = area.top() + line * bars.len() as f32;
    ui.painter().vline(x(0.0), area.top()..=bottom, zero);
    if let Some((name, value)) = pointed.and_then(|i| bars.get(i)) {
        let more = format!("The change of all is {}", signed_number(net));
        tip(response, &or_empty(name), &signed_number(*value), &more);
    }
}

/// One column for each day of the week.
fn draw_columns(
    ui: &Ui,
    area: Rect,
    response: &Response,
    bars: &[(String, f64)],
    answer: usize,
    grow: f32,
) {
    let p = palette(ui);
    let painter = ui.painter();
    let (plot, y) = levels(painter, area, &mut bars.iter().map(|b| b.1), p);
    let width = plot.width() / bars.len() as f32;
    let pointed = response.hover_pos().filter(|at| plot.x_range().contains(at.x));
    let pointed = pointed.map(|at| ((at.x - plot.left()) / width) as usize);
    for (i, (name, value)) in bars.iter().enumerate() {
        let center = plot.left() + width * (i as f32 + 0.5);
        let half = (width * 0.3).min(16.0);
        let top = plot.bottom() - (plot.bottom() - y(*value)) * grow;
        let bar = Rect::from_min_max(pos2(center - half, top), pos2(center + half, plot.bottom()));
        let color = if i == answer { p.hot } else { p.mark };
        let is_quiet = pointed.is_some_and(|at| at != i);
        let color = if is_quiet { color.gamma_multiply(0.55) } else { color };
        painter.rect_filled(bar, CornerRadius::same(3), color);
        let short_name: String = name.chars().take(3).collect();
        let at = pos2(center, plot.bottom() + 8.0);
        painter.text(at, Align2::CENTER_TOP, short_name, axis_font(), p.muted);
    }
    if let Some((name, value)) = pointed.and_then(|i| bars.get(i)) {
        tip(response, name, &exact(*value), "mean of one day");
    }
}

/// A curve that goes up fast when a few make most of the total. The dashed line is an equal share.
fn draw_share(
    ui: &Ui,
    area: Rect,
    response: &Response,
    points: &[(f64, f64)],
    of: &str,
    grow: f32,
) {
    let p = palette(ui);
    let painter = ui.painter();
    let plot = Rect::from_min_max(area.min + vec2(LEFT, 8.0), area.max - vec2(16.0, BOTTOM));
    let place = |(part, share): (f64, f64)| {
        pos2(plot.left() + part as f32 * plot.width(), plot.bottom() - share as f32 * plot.height())
    };
    for part in [0.0, 0.25, 0.5, 0.75, 1.0] {
        let color = if part == 0.0 { p.muted.gamma_multiply(0.6) } else { p.line };
        let y = place((0.0, part)).y;
        painter.hline(plot.x_range(), y, Stroke::new(1.0, color));
        let text = format!("{:.0}%", part * 100.0);
        let at = pos2(plot.left() - 10.0, y);
        painter.text(at, Align2::RIGHT_CENTER, &text, axis_font(), p.muted);
        let at = pos2(place((part, 0.0)).x, plot.bottom() + 8.0);
        painter.text(at, Align2::CENTER_TOP, &text, axis_font(), p.muted);
    }
    let equal = [place((0.0, 0.0)), place((1.0, 1.0))];
    painter.extend(Shape::dashed_line(&equal, Stroke::new(1.0, p.muted), 4.0, 4.0));
    let shown = Rect::from_min_max(
        area.min,
        pos2(plot.left() + (plot.width() + 8.0) * grow, area.bottom()),
    );
    let marks = painter.with_clip_rect(shown.intersect(ui.clip_rect()));
    let line = points.iter().map(|point| place(*point)).collect();
    marks.add(Shape::line(line, Stroke::new(1.75, p.ink)));
    if grow >= 1.0 {
        let share = at_part(points, 0.2);
        let at = place((0.2, share));
        painter.vline(at.x, at.y..=plot.bottom(), Stroke::new(1.0, p.hot.gamma_multiply(0.6)));
        painter.circle(at, 5.0, p.hot, Stroke::new(2.0, p.base));
        // Above the curve is the free side. The line of an equal share is below it.
        let text = at + vec2(-10.0, -6.0);
        let font = FontId::new(13.0, strong());
        painter.text(text, Align2::RIGHT_BOTTOM, percent(share), font, p.ink);
    }
    let Some(pointer) = response.hover_pos().filter(|at| plot.x_range().contains(at.x)) else {
        return;
    };
    let part = f64::from((pointer.x - plot.left()) / plot.width());
    let share = at_part(points, part);
    let at = place((part, share));
    painter.vline(at.x, plot.y_range(), Stroke::new(1.0, p.muted.gamma_multiply(0.7)));
    painter.circle(at, 4.0, p.ink, Stroke::new(2.0, p.base));
    let name = format!("The top {} of {of}", percent(part));
    tip(response, &name, &percent(share), "of the total");
}

fn draw_histogram(
    ui: &Ui,
    area: Rect,
    response: &Response,
    (start, step): (f64, f64),
    counts: &[u32],
    (low, high): (f64, f64),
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
        let center = start + step * (i as f64 + 0.5);
        // The steps with half of the records are lighter. Hot is only for one highest thing.
        let color = if center >= low && center <= high { p.ink } else { p.mark };
        let color = if is_quiet { color.gamma_multiply(0.55) } else { color };
        painter.rect_filled(bar, CornerRadius::same(3), color);
    }
    for tick in scale::numbers(start, end, (plot.width() / 80.0) as usize) {
        let at = pos2(x(tick.at), plot.bottom() + 8.0);
        painter.text(at, Align2::CENTER_TOP, tick.text, axis_font(), p.muted);
    }
    if let Some((i, count)) = pointed.and_then(|i| Some((i, counts.get(i)?))) {
        let from = start + i as f64 * step;
        let name = format!("{} to {}", exact(from), exact(from + step));
        // The server of a cloud database can send any numbers, so the sum is not a `u32`.
        let all: f64 = counts.iter().map(|count| f64::from(*count)).sum();
        let share = format!("{} of the records", percent(f64::from(*count) / all));
        tip(response, &name, &exact(f64::from(*count)), &share);
    }
}
