//! The places of the records in the 3D view: a space, stacks, a flat chart and a ring.

use std::f32::consts::TAU;

use lobster_core::{Date, ID};

use super::Data;
use crate::months::{self, month_name, month_of, month_short};
use crate::scale::{self, Tick, short};

/// A place in the world: across, up and deep.
pub type Vec3 = [f32; 3];

/// Half the size of the box: across, up and deep.
pub const HALF: Vec3 = [1.5, 0.9, 1.0];
const FLOOR: f32 = -HALF[1];
/// The radius of the ring for the lowest and for the highest value.
const RING: (f32, f32) = (0.55, 1.45);

/// How the records stand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// Three values as three directions.
    Space,
    /// One column of records for each step of the first axis and each group.
    Stacks,
    /// Two values, without depth.
    Flat,
    /// The day of the year as an angle, so that seasons are in one place.
    Ring,
}

/// A field for an axis, also through one link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Axis {
    /// The field, for example `customer.joined`.
    pub path: String,
    /// The values are days after 1970-01-01.
    pub is_date: bool,
}

/// A text at a place in the world.
pub struct Label {
    /// The middle of the text.
    pub at: Vec3,
    /// The name of a field, a value on its axis, or the name of a group.
    pub text: String,
    /// The name of an axis, and not a value on it.
    pub is_name: bool,
}

/// Where the camera goes: turn, tilt and distance.
pub type View = [f32; 3];

/// Everything of the picture that has a place.
pub struct Shape {
    /// One for each record, in the order of the data.
    pub places: Vec<Vec3>,
    /// The start and the end of each line, and how strong it is, from 0 to 1.
    pub lines: Vec<[f32; 7]>,
    /// The names of the axes and the values on them.
    pub labels: Vec<Label>,
    /// The radius of a point.
    pub radius: f32,
    /// How strong the light of the points on the floor is. 0 is none.
    pub floor_light: f32,
}

impl Layout {
    /// Returns `true` when the layout shows the axis `i`.
    pub fn has_axis(self, i: usize, axes: &[Axis; 3]) -> bool {
        match self {
            Self::Space => true,
            Self::Stacks => i == 0,
            Self::Flat => i < 2,
            Self::Ring => ring_axes(axes).is_some_and(|(a, b)| i == a || i == b),
        }
    }

    /// The first place of the camera.
    pub fn view(self) -> View {
        match self {
            Self::Space => [0.55, 0.30, 7.0],
            Self::Stacks => [0.42, 0.42, 7.0],
            Self::Flat => [0.0, 0.0, 6.2],
            Self::Ring => [0.0, 0.82, 7.7],
        }
    }
}

/// The axis with the date, and the axis with the value of the ring.
pub fn ring_axes(axes: &[Axis; 3]) -> Option<(usize, usize)> {
    let date = axes.iter().position(|a| a.is_date)?;
    let value =
        [1, 0, 2].into_iter().find(|i| *i != date && !axes[*i].is_date && axes[*i].path != ID)?;
    Some((date, value))
}

/// Puts the records in their places. `far` has the signs of the two walls behind the records.
pub fn build(data: &Data, axes: &[Axis; 3], layout: Layout, far: [f32; 2]) -> Shape {
    let count = data.values.len().max(1) as f32;
    let mut shape = Shape {
        places: Vec::with_capacity(data.values.len()),
        lines: Vec::new(),
        labels: Vec::new(),
        radius: (0.36 / count.cbrt()).clamp(0.006, 0.035),
        floor_light: 0.0,
    };
    match layout {
        Layout::Space => space(&mut shape, data, axes, far),
        Layout::Stacks => stacks(&mut shape, data, axes, far),
        Layout::Flat => flat(&mut shape, data, axes),
        Layout::Ring => ring(&mut shape, data, axes),
    }
    shape
}

/// The part of the way from the lowest to the highest value.
fn part(value: f64, (min, max): (f64, f64)) -> f32 {
    if max > min { ((value - min) / (max - min)) as f32 } else { 0.5 }
}

fn place(value: f64, range: (f64, f64), half: f32) -> f32 {
    (part(value, range) * 2.0 - 1.0) * half
}

fn ticks(axis: &Axis, (min, max): (f64, f64), count: usize) -> Vec<Tick> {
    if axis.is_date { months::dates(min, max, count) } else { scale::numbers(min, max, count) }
}

impl Shape {
    fn line(&mut self, a: Vec3, b: Vec3, alpha: f32) {
        self.lines.push([a[0], a[1], a[2], b[0], b[1], b[2], alpha]);
    }

    fn label(&mut self, at: Vec3, text: impl Into<String>, is_name: bool) {
        self.labels.push(Label { at, text: text.into(), is_name });
    }

    fn circle(&mut self, radius: f32, y: f32, alpha: f32) {
        const SIDES: usize = 96;
        let at = |side: usize| on_ring(side as f32 / SIDES as f32, radius, y);
        for side in 0..SIDES {
            self.line(at(side), at(side + 1), alpha);
        }
    }

    /// The floor, and lines up the two far walls.
    fn walls(&mut self, far: [f32; 2]) {
        let [w, _, d] = HALF;
        for z in [-d, d] {
            self.line([-w, FLOOR, z], [w, FLOOR, z], 0.55);
        }
        for x in [-w, w] {
            self.line([x, FLOOR, -d], [x, FLOOR, d], 0.55);
        }
        let (x, z) = (far[0] * w, far[1] * d);
        for [x, z] in [[x, z], [-x, z], [x, -z]] {
            self.line([x, FLOOR, z], [x, HALF[1], z], 0.35);
        }
    }

    /// Lines on the far walls at a height, and its text at the left edge.
    fn level(&mut self, y: f32, text: String, far: [f32; 2]) {
        let (x, z) = (far[0] * HALF[0], far[1] * HALF[2]);
        self.line([-HALF[0], y, z], [HALF[0], y, z], 0.22);
        self.line([x, y, -HALF[2]], [x, y, HALF[2]], 0.22);
        let edge = left_edge(far);
        self.label([edge[0] * 1.06, y, edge[1] * 1.06], text, false);
    }

    /// The marks of the first axis on the floor, at its near side.
    fn across(&mut self, axis: &Axis, range: (f64, f64), far: [f32; 2]) {
        let near = -far[1] * HALF[2];
        for tick in ticks(axis, range, 6) {
            let x = place(tick.at, range, HALF[0]);
            self.line([x, FLOOR, -HALF[2]], [x, FLOOR, HALF[2]], 0.25);
            self.label([x, FLOOR, near * 1.13], tick.text, false);
        }
        self.label([0.0, FLOOR, near * 1.36], axis.path.clone(), true);
    }
}

/// The vertical edge of the box that is at the left of the picture.
fn left_edge(far: [f32; 2]) -> [f32; 2] {
    let (x, z) = (far[0] * HALF[0], far[1] * HALF[2]);
    if far[0] * far[1] < 0.0 { [-x, z] } else { [x, -z] }
}

fn space(shape: &mut Shape, data: &Data, axes: &[Axis; 3], far: [f32; 2]) {
    let at = |v: &[f64; 3]| [0, 1, 2].map(|i| place(v[i], data.ranges[i], HALF[i]));
    shape.places = data.values.iter().map(at).collect();
    shape.floor_light = 0.016;
    shape.walls(far);
    shape.across(&axes[0], data.ranges[0], far);
    for tick in ticks(&axes[1], data.ranges[1], 5) {
        let y = place(tick.at, data.ranges[1], HALF[1]);
        shape.level(y, tick.text, far);
    }
    let edge = left_edge(far);
    shape.label([edge[0], HALF[1] * 1.16, edge[1]], axes[1].path.clone(), true);
    let near = -far[0] * HALF[0];
    for tick in ticks(&axes[2], data.ranges[2], 4) {
        let z = place(tick.at, data.ranges[2], HALF[2]);
        shape.line([-HALF[0], FLOOR, z], [HALF[0], FLOOR, z], 0.25);
        shape.label([near * 1.1, FLOOR, z], tick.text, false);
    }
    shape.label([near * 1.3, FLOOR, 0.0], axes[2].path.clone(), true);
}

/// The step of a value, and the names of all steps.
fn steps(data: &Data, axis: &Axis) -> (Vec<usize>, Vec<String>) {
    const STEPS: usize = 24;
    const MAX_MONTHS: i64 = 48;
    let (min, max) = data.ranges[0];
    let month = |v: f64| Date::from_days(v as i64).map_or(0, month_of);
    let values = data.values.iter().map(|v| v[0]);
    let (first, last) = (month(min), month(max));
    if axis.is_date && (1..MAX_MONTHS).contains(&(last - first)) {
        let names = (first..=last).map(month_name).collect();
        return (values.map(|v| (month(v) - first) as usize).collect(), names);
    }
    let size = (max - min) / STEPS as f64;
    let name = |i: usize| {
        let from = min + size * i as f64;
        if axis.is_date {
            Date::from_days(from as i64).map(|d| d.to_string()).unwrap_or_default()
        } else {
            short(from)
        }
    };
    let step = |v: f64| if size > 0.0 { (((v - min) / size) as usize).min(STEPS - 1) } else { 0 };
    (values.map(step).collect(), (0..STEPS).map(name).collect())
}

fn stacks(shape: &mut Shape, data: &Data, axes: &[Axis; 3], far: [f32; 2]) {
    let (steps, names) = steps(data, &axes[0]);
    let lanes = data.names.len().max(1);
    let mut counts = vec![0_usize; names.len() * lanes];
    let slots: Vec<usize> =
        steps.iter().zip(&data.groups).map(|(s, g)| s * lanes + usize::from(*g)).collect();
    // The position of each record in its column.
    let ranks: Vec<usize> = slots
        .iter()
        .map(|slot| {
            counts[*slot] += 1;
            counts[*slot] - 1
        })
        .collect();
    let highest = counts.iter().copied().max().unwrap_or(1).max(1);
    let (wide, deep) = (HALF[0] * 2.0 / names.len() as f32, HALF[2] * 2.0 / lanes as f32);
    let cell = wide.min(deep) * 0.82;
    // More records in one layer make the columns lower. All columns must fit in the box.
    let fits = |side: &usize| {
        let layers = highest.div_ceil(side * side);
        layers as f32 * cell / *side as f32 <= HALF[1] * 1.95
    };
    let side = (2..200).find(fits).unwrap_or(200);
    let gap = cell / side as f32;
    shape.radius = gap * 0.5;
    let lane_z = |lane: usize| -HALF[2] + deep * (lane as f32 + 0.5);
    let middle = (side as f32 - 1.0) / 2.0;
    for (slot, rank) in slots.iter().zip(ranks) {
        let (layer, rest) = (rank / (side * side), rank % (side * side));
        shape.places.push([
            -HALF[0] + wide * ((slot / lanes) as f32 + 0.5) + ((rest % side) as f32 - middle) * gap,
            FLOOR + gap * (layer as f32 + 0.5),
            lane_z(slot % lanes) + ((rest / side) as f32 - middle) * gap,
        ]);
    }
    shape.walls(far);
    let near = -far[1] * HALF[2];
    let every = names.len().div_ceil(7);
    for (i, name) in names.iter().enumerate().step_by(every) {
        let x = -HALF[0] + wide * (i as f32 + 0.5);
        shape.label([x, FLOOR, near * 1.13], name.clone(), false);
    }
    shape.label([0.0, FLOOR, near * 1.36], axes[0].path.clone(), true);
    let side_x = -far[0] * HALF[0] * 1.1;
    for (lane, name) in data.names.iter().enumerate().filter(|_| lanes > 1) {
        shape.label([side_x, FLOOR, lane_z(lane)], name.clone(), false);
    }
    let per_height = (side * side * data.step.max(1)) as f64 / f64::from(gap);
    let top = per_height * f64::from(HALF[1] * 2.0);
    for tick in scale::numbers(0.0, top, 5) {
        shape.level(FLOOR + (tick.at / per_height) as f32, tick.text, far);
    }
    let edge = left_edge(far);
    shape.label([edge[0], HALF[1] * 1.16, edge[1]], "records", true);
}

fn flat(shape: &mut Shape, data: &Data, axes: &[Axis; 3]) {
    let [w, h, _] = HALF;
    // A very small depth mixes the groups, so that the last group does not cover the others.
    let at = |(i, v): (usize, &[f64; 3])| {
        let [x, y] = [0, 1].map(|i| place(v[i], data.ranges[i], HALF[i]));
        [x, y, random(i) * 0.02]
    };
    shape.places = data.values.iter().enumerate().map(at).collect();
    shape.radius *= 0.8;
    for tick in ticks(&axes[0], data.ranges[0], 7) {
        let x = place(tick.at, data.ranges[0], w);
        shape.line([x, -h, 0.0], [x, h, 0.0], 0.18);
        shape.label([x, -h - 0.09, 0.0], tick.text, false);
    }
    for tick in ticks(&axes[1], data.ranges[1], 6) {
        let y = place(tick.at, data.ranges[1], h);
        shape.line([-w, y, 0.0], [w, y, 0.0], 0.18);
        shape.label([-w - 0.12, y, 0.0], tick.text, false);
    }
    shape.line([-w, -h, 0.0], [w, -h, 0.0], 0.6);
    shape.label([0.0, -h - 0.22, 0.0], axes[0].path.clone(), true);
    shape.label([-w, h + 0.12, 0.0], axes[1].path.clone(), true);
}

/// A place on a circle. January starts at the far side, and the year goes clockwise.
fn on_ring(year_part: f32, radius: f32, y: f32) -> Vec3 {
    let (sin, cos) = (year_part * TAU).sin_cos();
    [radius * sin, y, -radius * cos]
}

fn ring(shape: &mut Shape, data: &Data, axes: &[Axis; 3]) {
    let Some((date, value)) = ring_axes(axes) else {
        return space(shape, data, axes, [-1.0, -1.0]);
    };
    let day = |v: f64| Date::from_days(v as i64);
    let year_start = |date: Date| {
        let (_, month, day_of_month) = date.parts();
        let before = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
        before[month as usize - 1] + day_of_month as i32 - 1
    };
    let height = |v: f64| FLOOR + part(v, data.ranges[date]) * HALF[1] * 1.7;
    let radius = |v: f64| RING.0 + (RING.1 - RING.0) * part(v, data.ranges[value]);
    let at = |v: &[f64; 3]| {
        let angle = day(v[date]).map_or(0.0, |d| year_start(d) as f32 / 365.0);
        on_ring(angle, radius(v[value]), height(v[date]))
    };
    shape.places = data.values.iter().map(at).collect();
    let steps = ticks(&axes[value], data.ranges[value], 4);
    let last = steps.len().saturating_sub(1);
    for (i, tick) in steps.into_iter().enumerate() {
        let r = radius(tick.at);
        shape.circle(r, FLOOR, 0.35);
        // The last number has the name of the field.
        let name = if i == last { format!("{} ", axes[value].path) } else { String::new() };
        shape.label(on_ring(0.5, r, FLOOR), name + &tick.text, false);
    }
    for month in 0..12 {
        let angle = month as f32 / 12.0;
        let (from, to) = (on_ring(angle, RING.0, FLOOR), on_ring(angle, RING.1, FLOOR));
        shape.line(from, to, 0.22);
        let name = on_ring(angle + 1.0 / 24.0, RING.1 * 1.09, FLOOR);
        shape.label(name, month_short(month), true);
    }
    // The years go up in the middle.
    let top = height(data.ranges[date].1);
    shape.line([0.0, FLOOR, 0.0], [0.0, top, 0.0], 0.5);
    for tick in ticks(&axes[date], data.ranges[date], 4) {
        shape.circle(0.05, height(tick.at), 0.7);
        shape.label([0.0, height(tick.at), 0.0], tick.text, false);
    }
}

/// A number from 0 to 1 that is always the same for a record.
pub fn random(i: usize) -> f32 {
    let mixed = (i as u32).wrapping_mul(0x9E37_79B9);
    let mixed = (mixed ^ (mixed >> 15)).wrapping_mul(0x85EB_CA6B);
    (mixed >> 8) as f32 / (1 << 24) as f32
}
