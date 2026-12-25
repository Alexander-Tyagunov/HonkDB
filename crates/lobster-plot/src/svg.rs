//! Writes a plot as an SVG picture.
//!
//! The file has only shapes and escaped text: no script, no style sheet, no link and no address.
//! The one exception is the name of the SVG format itself, which no program opens. All text from
//! the data goes through [`escaped`].

use std::fmt::Write;

use crate::name::is_dropped;
use crate::picture::{Align, Area, Mark, Paint, Point, Slice, picture};
use crate::text::Text;
use crate::{MAX_FILE, MAX_SERIES, Result, Shape};

/// The series in a fixed order, which people with a color deficiency can tell apart.
const COLORS: [&str; MAX_SERIES] =
    ["#257de0", "#f47230", "#00b894", "#f2a600", "#ee7fac", "#008a17", "#6a4ce2", "#ec4647"];
const SURFACE: &str = "#ffffff";
/// The blue steps of a heatmap, from the lowest to the highest number.
const LOW: [f64; 3] = [204.0, 227.0, 253.0];
const HIGH: [f64; 3] = [14.0, 61.0, 126.0];
/// The middle and the end for negative numbers.
const ZERO: [f64; 3] = [239.0, 239.0, 239.0];
const NEGATIVE: [f64; 3] = [220.0, 60.0, 61.0];

/// The sides of a picture can have from 200 to 4,000 pixels.
const SIDE: std::ops::RangeInclusive<u32> = 200..=4_000;

/// Draws a plot. The sizes are in pixels.
///
/// # Errors
///
/// Returns an error when the file would have more than [`MAX_FILE`] bytes.
pub fn svg(shape: &Shape, width: u32, height: u32) -> Result<String> {
    let side = |size: u32| f64::from(size.clamp(*SIDE.start(), *SIDE.end()));
    let (width, height) = (side(width), side(height));
    let mut out = Text::new(MAX_FILE);
    add(
        &mut out,
        format_args!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" \
             viewBox=\"0 0 {width} {height}\" font-family=\"sans-serif\" role=\"img\" \
             aria-label=\"{}\">",
            escaped(&shape.title)
        ),
    );
    let page = Area { left: 0.0, top: 0.0, right: width, bottom: height };
    write(&mut out, &Mark::Rect(page, Paint::Surface), color);
    write_marks(&mut out, &picture(shape, (width, height), true).marks, color);
    out.push_str("</svg>\n");
    out.finish()
}

/// Writes the shapes of a drawing. A web page has other names for the colors than a file.
pub(crate) fn write_marks(out: &mut Text, marks: &[Mark], color: fn(Paint) -> String) {
    for mark in marks {
        if out.is_full() {
            return;
        }
        write(out, mark, color);
    }
}

pub(crate) fn add(out: &mut Text, element: std::fmt::Arguments<'_>) {
    // The text says at its end if it is full.
    let _ = out.write_fmt(element);
    out.push('\n');
}

fn write(out: &mut Text, mark: &Mark, color: fn(Paint) -> String) {
    match mark {
        Mark::Rect(area, paint) => add(
            out,
            format_args!(
                "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" fill=\"{}\"/>",
                area.left,
                area.top,
                (area.right - area.left).max(0.0),
                (area.bottom - area.top).max(0.0),
                color(*paint)
            ),
        ),
        Mark::Line(from, to, paint) => add(
            out,
            format_args!(
                "<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{}\"/>",
                from.0,
                from.1,
                to.0,
                to.1,
                color(*paint)
            ),
        ),
        Mark::Curve(_, paint) => add(
            out,
            format_args!(
                "<path d=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"2\" \
                 stroke-linejoin=\"round\" stroke-linecap=\"round\"/>",
                mark.path().unwrap_or_default(),
                color(*paint)
            ),
        ),
        Mark::Band(_, paint, opacity) => {
            let (outline, color) = (mark.path().unwrap_or_default(), color(*paint));
            add(
                out,
                format_args!("<path d=\"{outline}\" fill=\"{color}\" fill-opacity=\"{opacity}\"/>"),
            );
        }
        Mark::Slice(slice, paint) => {
            add(out, format_args!("{} fill=\"{}\"/>", slice_start(slice), color(*paint)));
        }
        Mark::Dot(at, radius, paint) => add(
            out,
            format_args!(
                "<circle cx=\"{:.2}\" cy=\"{:.2}\" r=\"{radius:.2}\" fill=\"{}\" \
                 stroke=\"{}\"/>",
                at.0,
                at.1,
                color(*paint),
                color(Paint::Surface)
            ),
        ),
        Mark::Speck(at, radius, paint, opacity) => add(
            out,
            format_args!(
                "<circle cx=\"{:.2}\" cy=\"{:.2}\" r=\"{radius:.2}\" fill=\"{}\" \
                 fill-opacity=\"{opacity}\"/>",
                at.0,
                at.1,
                color(*paint)
            ),
        ),
        Mark::Text { at, size, paint, align, text } => {
            let anchor = match align {
                Align::Start => "start",
                Align::Middle => "middle",
                Align::End => "end",
            };
            let (color, text) = (color(*paint), escaped(text));
            add(
                out,
                format_args!(
                    "<text x=\"{:.2}\" y=\"{:.2}\" font-size=\"{size}\" fill=\"{color}\" \
                     text-anchor=\"{anchor}\">{text}</text>",
                    at.0, at.1
                ),
            );
        }
    }
}

/// The start of the element of a slice, without its color and its end.
pub(crate) fn slice_start(slice: &Slice) -> String {
    format!("<path d=\"{}\"", slice.path())
}

impl Slice {
    /// The outline, in the form of the attribute `d` of an SVG path.
    pub fn path(&self) -> String {
        let ((x, y), radius) = (self.middle, self.radius);
        let part = self.turn.1 - self.turn.0;
        // An arc that ends where it starts is empty, so a full circle has two halves.
        if part > 0.999_999 {
            let (top, bottom) = (y - radius, y + radius);
            return format!(
                "M{x:.2} {top:.2}A{radius:.2} {radius:.2} 0 1 1 {x:.2} {bottom:.2}\
                 A{radius:.2} {radius:.2} 0 1 1 {x:.2} {top:.2}Z"
            );
        }
        let (from, to) = (self.edge(self.turn.0), self.edge(self.turn.1));
        let is_large = u8::from(part > 0.5);
        format!(
            "M{x:.2} {y:.2}L{:.2} {:.2}A{radius:.2} {radius:.2} 0 {is_large} 1 {:.2} {:.2}Z",
            from.0, from.1, to.0, to.1
        )
    }
}

impl Mark {
    /// The outline of a curve, a band or a slice, in the form of the attribute `d` of an SVG path.
    /// Other marks have elements of their own.
    pub fn path(&self) -> Option<String> {
        match self {
            Self::Curve(points, _) => Some(path(points.iter().copied())),
            Self::Band(places, ..) => {
                let top = places.iter().map(|(x, top, _)| (*x, *top));
                let floor = places.iter().rev().map(|(x, _, floor)| (*x, *floor));
                Some(path(top.chain(floor)) + "Z")
            }
            Self::Slice(slice, _) => Some(slice.path()),
            _ => None,
        }
    }
}

/// The path through points.
fn path(points: impl Iterator<Item = Point>) -> String {
    let mut path = String::new();
    for (i, (x, y)) in points.enumerate() {
        let _ = write!(path, "{}{x:.2} {y:.2}", if i == 0 { 'M' } else { 'L' });
    }
    path
}

pub(crate) fn color(paint: Paint) -> String {
    match paint {
        Paint::Series(i) => COLORS[i % MAX_SERIES].to_owned(),
        Paint::Ink => "#191919".to_owned(),
        Paint::Quiet => "#666666".to_owned(),
        Paint::Grid => "#e4e4e4".to_owned(),
        Paint::Surface => SURFACE.to_owned(),
        Paint::Heat(part) => mix(LOW, HIGH, part),
        Paint::Above(part) => mix(ZERO, HIGH, part),
        Paint::Below(part) => mix(ZERO, NEGATIVE, part),
    }
}

fn mix(from: [f64; 3], to: [f64; 3], part: f64) -> String {
    let part = part.clamp(0.0, 1.0);
    let [r, g, b] = [0, 1, 2].map(|i| (from[i] + (to[i] - from[i]) * part).round() as u8);
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// Text that cannot end its element or its attribute. XML has no control characters, and [`is_dropped`]
/// has the signs that nobody sees and that can make a label look like another one.
pub(crate) fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '\u{fffe}' | '\u{ffff}' => {}
            c if is_dropped(c) => {}
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}
