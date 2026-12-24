//! Bars, lines, areas and points, with their axes.

use lobster_core::Type;

use super::{Align, Area, Mark, Paint, Picture, Place, Point, Scale, Spot, TEXT, number, range};
use crate::plot::Bars;
use crate::scale::Tick;
use crate::{Amount, Axis, Kind, Shape, scale};

/// The widest bar.
const BAR: f64 = 56.0;
/// The space between two marks that touch.
pub(super) const GAP: f64 = 2.0;
const DOT: f64 = 4.0;
/// With more points than this, the edges of the dots would hide the points under them.
const FEW: usize = 200;
/// The length of a dash, and of the space after it.
const DASH: f64 = 4.0;

/// The line to a group with only a part of its days. It looks like a fall, and it is not one.
fn dashes((x, y): Point, (to_x, to_y): Point) -> impl Iterator<Item = Vec<Point>> {
    let length = (to_x - x).hypot(to_y - y).max(f64::MIN_POSITIVE);
    let at = move |far: f64| {
        let part = (far / length).min(1.0);
        (x + (to_x - x) * part, y + (to_y - y) * part)
    };
    let starts = (0..(length / (2.0 * DASH)).ceil() as usize).map(|i| i as f64 * 2.0 * DASH);
    starts.map(move |from| vec![at(from), at(from + DASH)])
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

/// The numbers of an axis. There is no half of a record, so whole numbers have only whole steps.
fn numbers(low: f64, high: f64, most: usize, is_whole: bool) -> Vec<Tick> {
    let mut ticks = scale::numbers(low, high, most);
    ticks.retain(|tick| !is_whole || tick.at.fract() == 0.0);
    ticks
}

impl Picture {
    pub(super) fn with_axes(&mut self, shape: &Shape, mut area: Area) {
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
        let mut ticks = numbers(low, high, 5, shape.value_type == Type::Int && !is_share);
        if is_share {
            for tick in &mut ticks {
                tick.text.push('%');
            }
        }
        let widest = ticks.iter().map(|tick| super::text_width(&tick.text, TEXT));
        let widest = widest.fold(0.0, f64::max);
        area.left += widest + 8.0;
        area.top += 8.0;
        area.bottom -= 24.0;
        let y = Scale::new((low, high), area.bottom, -area.height());
        for tick in &ticks {
            let at = y.at(tick.at);
            self.marks.push(Mark::Line((area.left, at), (area.right, at), Paint::Grid));
            let place = (area.left - 8.0, at + 4.0);
            self.text(place, TEXT, Paint::Quiet, Align::End, &tick.text, widest + 4.0);
        }
        match &shape.kind {
            Kind::Scatter { .. } => self.points(shape, &area, &y),
            Kind::Line | Kind::Area | Kind::Progression => self.lines(shape, &area, &y, &parts),
            _ => self.bars(shape, &area, &y, &parts),
        }
    }

    /// The names of the groups. When they do not fit, only some of them.
    pub(super) fn names(&mut self, shape: &Shape, area: &Area, at: impl Fn(usize) -> f64) {
        let count = shape.groups.len().max(1);
        let slot = area.width() / count as f64;
        let width = |text: &str| super::text_width(text, TEXT);
        let longest = shape.groups.iter().map(|group| width(group.plain_label()));
        // Half of a step tells nothing, but the start of a long name does.
        let most = if matches!(shape.axis, Axis::Steps(_)) { 240.0 } else { 120.0 };
        let wanted = (longest.fold(0.0, f64::max) + 12.0).min(most);
        let each = (wanted / slot).ceil().max(1.0) as usize;
        let room = slot * each as f64 - 6.0;
        for (i, group) in shape.groups.iter().enumerate().step_by(each) {
            let place = (at(i), area.bottom + 18.0);
            // The note below says it too when these words have no room.
            let label =
                if width(&group.label) <= room { &group.label } else { group.plain_label() };
            self.text(place, TEXT, Paint::Quiet, Align::Middle, label, room);
        }
    }

    fn numbers_below(&mut self, shape: &Shape, area: &Area, (low, high): (f64, f64), x: &Scale) {
        for tick in numbers(low, high, 6, shape.x_type == Type::Int) {
            let place = (x.at(tick.at), area.bottom + 18.0);
            self.text(place, TEXT, Paint::Quiet, Align::Middle, &tick.text, 80.0);
        }
    }

    /// The numbers of a group are in the full height of the plot, also for a very low bar.
    fn strip(&mut self, group: usize, area: &Area, left: f64, right: f64) {
        let place = Place::Area(Area { left, right, ..*area });
        self.spots.push(Spot { place, group, series: None });
    }

    fn bars(&mut self, shape: &Shape, area: &Area, y: &Scale, parts: &[Vec<(f64, f64)>]) {
        let slot = area.width() / shape.groups.len().max(1) as f64;
        let left = |i: usize| area.left + slot * i as f64;
        let is_steps = matches!(shape.axis, Axis::Steps(_));
        let beside = if parts.is_empty() { shape.series.len().max(1) as f64 } else { 1.0 };
        let gap = if slot / beside > 3.0 * GAP { GAP } else { 0.0 };
        // The steps of a histogram touch, because there is nothing between them.
        let room = if is_steps { slot } else { slot * 0.8 };
        let most = if is_steps { slot } else { BAR };
        let wide = (room / beside).min(most);
        for (s, series) in shape.series.iter().enumerate() {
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
                let bar = Area { left: x, top, right: x + wide - gap, bottom: bottom - space };
                self.marks.push(Mark::Rect(bar, shape.paint(s)));
            }
        }
        let zero = y.at(0.0);
        self.marks.push(Mark::Line((area.left, zero), (area.right, zero), Paint::Quiet));
        self.names(shape, area, |i| left(i) + slot / 2.0);
        for i in 0..shape.groups.len() {
            self.strip(i, area, left(i), left(i + 1));
        }
    }

    fn lines(&mut self, shape: &Shape, area: &Area, y: &Scale, parts: &[Vec<(f64, f64)>]) {
        let x = self.places(shape, area);
        for (s, series) in shape.series.iter().enumerate() {
            let paint = shape.paint(s);
            // A gap ends a line, and the next number starts a new one. Each line has the position of its
            // first group.
            let mut runs: Vec<(usize, Vec<(f64, f64, f64)>)> = vec![(0, Vec::new())];
            for (i, value) in series.values.iter().enumerate() {
                let part = match parts.get(s) {
                    Some(part) => Some(part[i]),
                    None => value.map(|value| (0.0, value.to_f64())),
                };
                if let Some((start, end)) = part {
                    if let Some((_, run)) = runs.last_mut() {
                        run.push((x[i], y.at(end), y.at(start)));
                    }
                } else {
                    runs.push((i + 1, Vec::new()));
                }
            }
            for (first, run) in runs.into_iter().filter(|(_, run)| !run.is_empty()) {
                let top: Vec<_> = run.iter().map(|(x, top, _)| (*x, *top)).collect();
                if shape.kind == Kind::Area {
                    let opacity = if parts.is_empty() { 0.15 } else { 0.7 };
                    self.marks.push(Mark::Band(run, paint, opacity));
                }
                self.line(shape, first, &top, paint);
            }
        }
        for (i, at) in x.iter().enumerate() {
            // From the middle between two groups to the next one.
            let left = i.checked_sub(1).map_or(area.left, |before| f64::midpoint(x[before], *at));
            let right = x.get(i + 1).map_or(area.right, |after| f64::midpoint(*at, *after));
            self.strip(i, area, left, right);
        }
    }

    /// One line without a gap. `first` is the position of its first group.
    fn line(&mut self, shape: &Shape, first: usize, points: &[Point], paint: Paint) {
        let last = points.len() - 1;
        if last == 0 {
            self.marks.push(Mark::Dot(points[0], DOT, paint));
            return;
        }
        let is_part = |i: usize| shape.groups.get(first + i).is_some_and(|group| group.is_part);
        let (from, to) = (usize::from(is_part(0)), last - usize::from(is_part(last)));
        if from < to {
            self.marks.push(Mark::Curve(points[from..=to].to_vec(), paint));
        }
        let ends = [(is_part(0), 0), (is_part(last), last - 1)];
        for (_, i) in ends.into_iter().filter(|(is_part, _)| *is_part) {
            let dashes = dashes(points[i], points[i + 1]);
            self.marks.extend(dashes.map(|dash| Mark::Curve(dash, paint)));
        }
    }

    /// The places of the groups of a line, with their names.
    fn places(&mut self, shape: &Shape, area: &Area) -> Vec<f64> {
        let count = shape.groups.len();
        if shape.axis == Axis::Numbers {
            let numbers: Vec<f64> = shape.groups.iter().map(|group| number(group.number)).collect();
            let ends = range(numbers.iter().copied());
            let scale = Scale::new(ends, area.left, area.width());
            self.numbers_below(shape, area, ends, &scale);
            return numbers.into_iter().map(|number| scale.at(number)).collect();
        }
        let step = area.width() / count.max(1) as f64;
        let at = |i: usize| area.left + step * (i as f64 + 0.5);
        self.names(shape, area, at);
        (0..count).map(at).collect()
    }

    fn points(&mut self, shape: &Shape, area: &Area, y: &Scale) {
        let ends = range(shape.points.iter().map(|(x, _)| x.to_f64()));
        let x = Scale::new(ends, area.left, area.width());
        self.numbers_below(shape, area, ends, &x);
        for (i, (a, b)) in shape.points.iter().enumerate() {
            let at = (x.at(a.to_f64()), y.at(b.to_f64()));
            let paint = Paint::Series(0);
            let is_few = shape.points.len() <= FEW;
            let dot = Mark::Dot(at, DOT, paint);
            self.marks.push(if is_few { dot } else { Mark::Speck(at, 3.0, paint, 0.5) });
            let place = Place::Area(Area {
                left: at.0 - DOT,
                top: at.1 - DOT,
                right: at.0 + DOT,
                bottom: at.1 + DOT,
            });
            self.spots.push(Spot { place, group: i, series: None });
        }
    }
}
