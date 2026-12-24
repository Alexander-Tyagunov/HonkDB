//! Writes a plot as an SVG picture.
//!
//! The file has only shapes and escaped text: no script, no style sheet, no link and no address.
//! The one exception is the name of the SVG format itself, which no program opens.

mod canvas;
mod marks;
mod round;

use crate::{GroupKind, Kind, Shape, scale};
use canvas::{Align, Area, Canvas};

/// The series in a fixed order, which people with a color deficiency can tell apart.
const COLORS: [&str; crate::MAX_SERIES] =
    ["#257de0", "#f47230", "#00b894", "#f2a600", "#ee7fac", "#008a17", "#6a4ce2", "#ec4647"];
const SURFACE: &str = "#ffffff";
const INK: &str = "#191919";
const QUIET: &str = "#666666";
const GRID: &str = "#e4e4e4";

/// The sides of a picture can have from 200 to 4,000 pixels.
const SIDE: std::ops::RangeInclusive<u32> = 200..=4_000;
const PAD: f64 = 16.0;
const TEXT: f64 = 12.0;

/// Draws a plot. The sizes are in pixels.
pub fn svg(shape: &Shape, width: u32, height: u32) -> String {
    let side = |size: u32| f64::from(size.clamp(*SIDE.start(), *SIDE.end()));
    let (width, height) = (side(width), side(height));
    let mut canvas = Canvas::new(width, height, &shape.title);
    canvas.text((PAD, PAD + 12.0), 15.0, INK, Align::Start, &shape.title, width - 2.0 * PAD);
    let mut area = Area { left: PAD, top: PAD + 28.0, right: width - PAD, bottom: height - PAD };
    let notes = notes(shape);
    if !notes.is_empty() {
        let at = (PAD, area.bottom - 2.0);
        canvas.text(at, TEXT, QUIET, Align::Start, &notes, width - 2.0 * PAD);
        area.bottom -= 22.0;
    }
    if shape.series.len() > 1 && shape.kind != Kind::Heatmap {
        let names = shape
            .series
            .iter()
            .map(|series| series.group.as_ref().map_or("", |group| group.label.as_str()));
        legend(&mut canvas, &mut area, names);
    }
    let has_numbers = !shape.points.is_empty()
        || shape.series.iter().flat_map(|series| &series.values).any(Option::is_some);
    if !has_numbers {
        canvas.text(area.middle(), 14.0, QUIET, Align::Middle, "No data", area.width());
        return canvas.finish();
    }
    match shape.kind {
        Kind::Number => round::number(&mut canvas, shape, &area),
        Kind::Pie { donut } => round::pie(&mut canvas, shape, &area, donut),
        Kind::Heatmap => marks::heatmap(&mut canvas, shape, &area),
        _ => marks::with_axes(&mut canvas, shape, area),
    }
    canvas.finish()
}

/// What a person must know to read the picture correctly.
fn notes(shape: &Shape) -> String {
    let mut notes = Vec::new();
    if shape.shown < shape.of {
        let what = if shape.points.is_empty() { "groups" } else { "points" };
        let count = |n: u64| scale::with_separators(&n.to_string());
        notes.push(format!("Shows {} of {} {what}", count(shape.shown), count(shape.of)));
    }
    if !shape.without_x.is_empty() {
        // An average of averages would be wrong, so more series give only the fact.
        let number = match shape.without_x.as_slice() {
            [Some(amount)] => format!(": {}", scale::short(amount.to_f64())),
            _ => String::new(),
        };
        notes.push(format!("Not in the picture, without {}{number}", shape.x_name));
    }
    let other = shape.series.iter().filter_map(|series| series.group.as_ref());
    if other.chain(&shape.groups).any(|group| matches!(group.kind, GroupKind::Other { .. })) {
        notes.push("Other has all smaller groups".to_owned());
    }
    notes.join(". ")
}

/// One line of names, or more when they do not fit.
fn legend<'a>(canvas: &mut Canvas, area: &mut Area, names: impl Iterator<Item = &'a str>) {
    let (mut x, mut y) = (area.left, area.top + 8.0);
    for (name, color) in names.zip(COLORS) {
        let wide = canvas::width(name, TEXT).min(160.0) + 34.0;
        if x > area.left && x + wide > area.right {
            (x, y) = (area.left, y + 18.0);
        }
        canvas.rect((x, y - 8.0), (10.0, 10.0), color);
        canvas.text((x + 16.0, y + 1.0), TEXT, INK, Align::Start, name, 160.0);
        x += wide;
    }
    area.top = y + 18.0;
}
