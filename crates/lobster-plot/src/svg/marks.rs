//! Bars, lines, areas, points and heatmaps with their axes.

use super::canvas::{self, Align, Area, Canvas, path};
use super::{COLORS, GRID, INK, QUIET, TEXT};
use crate::plot::Bars;
use crate::{Amount, Axis, Kind, Shape, scale};

/// The widest bar.
const BAR: f64 = 24.0;
/// The space between two marks that touch.
const GAP: f64 = 2.0;
/// The blue steps of a heatmap, from the lowest to the highest number.
const LOW: [f64; 3] = [204.0, 227.0, 253.0];
const HIGH: [f64; 3] = [14.0, 61.0, 126.0];
/// The middle and the end for negative numbers.
const ZERO: [f64; 3] = [239.0, 239.0, 239.0];
const NEGATIVE: [f64; 3] = [220.0, 60.0, 61.0];

/// Changes numbers to places.
struct Scale {
    from: f64,
    size: f64,
    start: f64,
    length: f64,
}

impl Scale {
    fn new((from, to): (f64, f64), start: f64, length: f64) -> Self {
        // Half of the numbers, so that the largest floats do not become infinite.
        Self {
            from: from / 2.0,
            size: (to / 2.0 - from / 2.0).max(f64::MIN_POSITIVE),
            start,
            length,
        }
    }

    fn at(&self, value: f64) -> f64 {
        self.start + (value / 2.0 - self.from) / self.size * self.length
    }
}

/// The lowest and the highest number.
fn range(values: impl Iterator<Item = f64>) -> (f64, f64) {
    let (low, high) = values.fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(v), b.max(v)));
    if low > high {
        (0.0, 1.0)
    } else if low == high {
        (low.min(0.0), if high > 0.0 { high } else { low.min(0.0) + low.abs().max(1.0) })
    } else {
        (low, high)
    }
}

fn number(value: Option<Amount>) -> f64 {
    value.map_or(0.0, Amount::to_f64)
}

/// The start and the end of each part when all series are on top of each other.
fn stacked(shape: &Shape, is_share: bool) -> Vec<Vec<(f64, f64)>> {
    let mut ends = vec![0.0; shape.groups.len()];
    let sums: Vec<f64> = (0..ends.len())
        .map(|i| shape.series.iter().map(|series| number(series.values[i])).sum())
        .collect();
    let mut part = |(i, value): (usize, &Option<Amount>)| {
        let whole = if is_share && sums[i] > 0.0 { sums[i] / 100.0 } else { 1.0 };
        let start = ends[i];
        ends[i] += number(*value) / whole;
        (start, ends[i])
    };
    shape
        .series
        .iter()
        .map(|series| series.values.iter().enumerate().map(&mut part).collect())
        .collect()
}

pub(super) fn with_axes(canvas: &mut Canvas, shape: &Shape, mut area: Area) {
    let is_share = shape.kind == Kind::Bars(Bars::Share);
    let is_stack = shape.kind.is_whole(shape.series.len() > 1);
    let parts = if is_stack { stacked(shape, is_share) } else { Vec::new() };
    let (low, high) = if !shape.points.is_empty() {
        range(shape.points.iter().map(|(_, y)| y.to_f64()))
    } else if is_share {
        (0.0, 100.0)
    } else {
        // Bars and areas start at zero. A line does too, so two plots are easy to compare.
        let single = shape.series.iter().flat_map(|series| &series.values).flatten();
        let ends = parts.iter().flatten().map(|(_, end)| *end);
        range(single.map(|value| value.to_f64()).chain(ends).chain([0.0]))
    };
    let mut ticks = scale::numbers(low, high, 5);
    if is_share {
        for tick in &mut ticks {
            tick.text.push('%');
        }
    }
    let widest = ticks.iter().map(|tick| canvas::width(&tick.text, TEXT)).fold(0.0, f64::max);
    area.left += widest + 8.0;
    area.top += 8.0;
    area.bottom -= 24.0;
    let y = Scale::new((low, high), area.bottom, -area.height());
    for tick in &ticks {
        let at = y.at(tick.at);
        canvas.line((area.left, at), (area.right, at), GRID);
        let place = (area.left - 8.0, at + 4.0);
        canvas.text(place, TEXT, QUIET, Align::End, &tick.text, widest + 4.0);
    }
    match &shape.kind {
        Kind::Scatter { .. } => points(canvas, shape, &area, &y),
        Kind::Line | Kind::Area | Kind::Progression => lines(canvas, shape, &area, &y, &parts),
        _ => bars(canvas, shape, &area, &y, &parts),
    }
}

/// The names of the groups. When they do not fit, only some of them.
fn names(canvas: &mut Canvas, shape: &Shape, area: &Area, at: impl Fn(usize) -> f64) {
    let count = shape.groups.len().max(1);
    let slot = area.width() / count as f64;
    let longest = shape.groups.iter().map(|group| canvas::width(&group.label, TEXT));
    let wanted = (longest.fold(0.0, f64::max) + 12.0).min(120.0);
    let each = (wanted / slot).ceil().max(1.0) as usize;
    let room = slot * each as f64 - 6.0;
    for (i, group) in shape.groups.iter().enumerate().step_by(each) {
        canvas.text((at(i), area.bottom + 18.0), TEXT, QUIET, Align::Middle, &group.label, room);
    }
}

fn numbers_below(canvas: &mut Canvas, area: &Area, (low, high): (f64, f64), x: &Scale) {
    for tick in scale::numbers(low, high, 6) {
        let place = (x.at(tick.at), area.bottom + 18.0);
        canvas.text(place, TEXT, QUIET, Align::Middle, &tick.text, 80.0);
    }
}

fn bars(canvas: &mut Canvas, shape: &Shape, area: &Area, y: &Scale, parts: &[Vec<(f64, f64)>]) {
    let slot = area.width() / shape.groups.len().max(1) as f64;
    let left = |i: usize| area.left + slot * i as f64;
    let is_steps = matches!(shape.axis, Axis::Steps(_));
    let beside = if parts.is_empty() { shape.series.len().max(1) as f64 } else { 1.0 };
    let gap = if slot / beside > 3.0 * GAP { GAP } else { 0.0 };
    // The steps of a histogram touch, because there is nothing between them.
    let room = if is_steps { slot } else { slot * 0.8 };
    let most = if is_steps { slot } else { BAR };
    let wide = (room / beside).min(most);
    for (s, (series, color)) in shape.series.iter().zip(COLORS).enumerate() {
        for (i, value) in series.values.iter().enumerate() {
            let (start, end) = match (parts.get(s), value) {
                (Some(part), _) => part[i],
                (None, Some(value)) => (0.0, value.to_f64()),
                (None, None) => continue,
            };
            if start == end {
                continue;
            }
            let order = if parts.is_empty() { s as f64 } else { 0.0 };
            let x = left(i) + (slot - wide * beside) / 2.0 + wide * order + gap / 2.0;
            let (top, bottom) = (y.at(start.max(end)), y.at(start.min(end)));
            let space =
                if s > 0 && !parts.is_empty() { gap.min((bottom - top) / 2.0) } else { 0.0 };
            canvas.rect((x, top), (wide - gap, bottom - top - space), color);
        }
    }
    canvas.line((area.left, y.at(0.0)), (area.right, y.at(0.0)), QUIET);
    names(canvas, shape, area, |i| left(i) + slot / 2.0);
}

fn lines(canvas: &mut Canvas, shape: &Shape, area: &Area, y: &Scale, parts: &[Vec<(f64, f64)>]) {
    let count = shape.groups.len();
    let numbers = || shape.groups.iter().filter_map(|group| Some(group.number?.to_f64()));
    let x: Box<dyn Fn(usize) -> f64> = if shape.axis == Axis::Numbers {
        let ends = range(numbers());
        let scale = Scale::new(ends, area.left, area.width());
        numbers_below(canvas, area, ends, &scale);
        let places: Vec<f64> = numbers().map(|number| scale.at(number)).collect();
        Box::new(move |i| places.get(i).copied().unwrap_or_default())
    } else {
        let (left, step) = (area.left, area.width() / count.max(1) as f64);
        let at = move |i: usize| left + step * (i as f64 + 0.5);
        names(canvas, shape, area, at);
        Box::new(at)
    };
    for (s, (series, color)) in shape.series.iter().zip(COLORS).enumerate() {
        // A gap ends a line, and the next number starts a new one.
        let mut runs: Vec<Vec<(usize, f64, f64)>> = vec![Vec::new()];
        for (i, value) in series.values.iter().enumerate() {
            let place = match parts.get(s) {
                Some(part) => Some(part[i]),
                None => value.map(|value| (0.0, value.to_f64())),
            };
            if let Some((start, end)) = place {
                if let Some(run) = runs.last_mut() {
                    run.push((i, start, end));
                }
            } else {
                runs.push(Vec::new());
            }
        }
        for run in runs.iter().filter(|run| !run.is_empty()) {
            let top: Vec<_> = run.iter().map(|(i, _, end)| (x(*i), y.at(*end))).collect();
            if shape.kind == Kind::Area {
                let floor = run.iter().rev().map(|(i, start, _)| (x(*i), y.at(*start)));
                let outline: Vec<_> = top.iter().copied().chain(floor).collect();
                let opacity = if parts.is_empty() { 0.15 } else { 0.7 };
                canvas.fill(&format!("{}Z", path(&outline)), color, opacity);
            }
            canvas.stroke(&path(&top), color);
            if let [only] = top.as_slice() {
                canvas.dot(*only, 4.0, color);
            }
        }
    }
}

fn points(canvas: &mut Canvas, shape: &Shape, area: &Area, y: &Scale) {
    let ends = range(shape.points.iter().map(|(x, _)| x.to_f64()));
    let x = Scale::new(ends, area.left, area.width());
    numbers_below(canvas, area, ends, &x);
    for (a, b) in &shape.points {
        canvas.dot((x.at(a.to_f64()), y.at(b.to_f64())), 4.0, COLORS[0]);
    }
}

/// Darker is higher. With negative numbers, red is below zero and blue is above it.
pub(super) fn heatmap(canvas: &mut Canvas, shape: &Shape, area: &Area) {
    let label = |i: usize| shape.series[i].group.as_ref().map_or("", |group| &*group.label);
    let widest = (0..shape.series.len()).map(|i| canvas::width(label(i), TEXT));
    let side = widest.fold(0.0, f64::max).min(area.width() * 0.3) + 8.0;
    let inner = Area { left: area.left + side, bottom: area.bottom - 46.0, ..*area };
    let wide = inner.width() / shape.groups.len().max(1) as f64;
    let high = inner.height() / shape.series.len().max(1) as f64;
    let gap = if wide > 3.0 * GAP { GAP } else { 0.0 };
    let values = shape.series.iter().flat_map(|series| &series.values).flatten();
    let (least, most) = range(values.map(|value| value.to_f64()));
    let color = |value: f64| {
        if least < 0.0 {
            let end = if value < 0.0 { NEGATIVE } else { HIGH };
            mix(ZERO, end, value.abs() / most.abs().max(least.abs()))
        } else {
            mix(LOW, HIGH, (value - least) / (most - least).max(f64::MIN_POSITIVE))
        }
    };
    for (s, series) in shape.series.iter().enumerate() {
        let top = inner.top + high * s as f64;
        let place = (inner.left - 8.0, top + high / 2.0 + 4.0);
        canvas.text(place, TEXT, INK, Align::End, label(s), side - 8.0);
        for (i, value) in series.values.iter().enumerate() {
            let Some(value) = value else { continue };
            let left = inner.left + wide * i as f64;
            canvas.rect((left, top), (wide - gap, high - GAP), &color(value.to_f64()));
        }
    }
    names(canvas, shape, &inner, |i| inner.left + wide * (i as f64 + 0.5));
    // The colors and their numbers.
    let y = area.bottom - 12.0;
    let mut x = inner.left;
    for i in 0..5 {
        let value = least + (most - least) * f64::from(i) / 4.0;
        canvas.rect((x, y), (12.0, 12.0), &color(value));
        let text = scale::short(value);
        canvas.text((x + 16.0, y + 10.0), TEXT, QUIET, Align::Start, &text, 60.0);
        x += canvas::width(&text, TEXT) + 32.0;
    }
}

fn mix(from: [f64; 3], to: [f64; 3], part: f64) -> String {
    let part = part.clamp(0.0, 1.0);
    let [r, g, b] = [0, 1, 2].map(|i| (from[i] + (to[i] - from[i]) * part).round() as u8);
    format!("#{r:02x}{g:02x}{b:02x}")
}
