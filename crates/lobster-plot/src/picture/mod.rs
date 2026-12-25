//! The layout of a plot: marks with places in pixels, without colors.
//!
//! The SVG file and the desktop app paint the same marks, so they cannot differ.

mod axes;
mod heatmap;
mod round;

use crate::name::is_dropped;
use crate::{Amount, Bars, Group, GroupKind, Kind, Series, Shape, scale};

const PAD: f64 = 16.0;
pub(crate) const TEXT: f64 = 12.0;

/// A place: from the left and from the top.
pub type Point = (f64, f64);

/// What a color says. Each theme has its own color for it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paint {
    /// The series or the slice with this number, below [`crate::MAX_SERIES`].
    Series(usize),
    /// Text.
    Ink,
    /// Notes and the numbers of an axis.
    Quiet,
    /// The lines behind the marks.
    Grid,
    /// The color of the page.
    Surface,
    /// From the lowest number, 0, to the highest one, 1.
    Heat(f64),
    /// From zero to the number that is the farthest from it, when some numbers are negative.
    Above(f64),
    /// The same for a negative number.
    Below(f64),
}

/// The side of a text at its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    /// The text starts at its place.
    Start,
    /// The place is the middle.
    Middle,
    /// The text ends at its place.
    End,
}

/// A part of the picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    /// The left side.
    pub left: f64,
    /// The upper side.
    pub top: f64,
    /// The right side.
    pub right: f64,
    /// The lower side.
    pub bottom: f64,
}

impl Area {
    pub(crate) fn width(&self) -> f64 {
        (self.right - self.left).max(1.0)
    }

    pub(crate) fn height(&self) -> f64 {
        (self.bottom - self.top).max(1.0)
    }

    pub(crate) fn middle(&self) -> Point {
        (f64::midpoint(self.left, self.right), f64::midpoint(self.top, self.bottom))
    }
}

/// A part of a circle. The parts of a turn go from 0 at the top to the right.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slice {
    /// The middle of the circle.
    pub middle: Point,
    /// The distance to the edge.
    pub radius: f64,
    /// The start and the end, from 0 to 1.
    pub turn: (f64, f64),
}

impl Slice {
    /// The point of the edge at a part of a turn.
    pub fn edge(&self, turn: f64) -> Point {
        let angle = turn * std::f64::consts::TAU;
        (self.middle.0 + self.radius * angle.sin(), self.middle.1 - self.radius * angle.cos())
    }
}

/// One thing to paint. A later one is over an earlier one.
#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    /// A filled rectangle.
    Rect(Area, Paint),
    /// A thin line.
    Line(Point, Point, Paint),
    /// A line of a series through its points.
    Curve(Vec<Point>, Paint),
    /// The area between two lines with the same places from left to right: for each place, the
    /// distance from the left, from the top to the upper line, and from the top to the lower one.
    Band(Vec<(f64, f64, f64)>, Paint, f64),
    /// A filled part of a circle.
    Slice(Slice, Paint),
    /// A filled circle with an edge in the color of the page.
    Dot(Point, f64, Paint),
    /// One of many circles, with its opacity. It has no edge, so a crowd of them looks full.
    Speck(Point, f64, Paint, f64),
    /// Text on a line at its place.
    Text {
        /// The place on the base line.
        at: Point,
        /// The height of the font.
        size: f64,
        /// The color.
        paint: Paint,
        /// The side at the place.
        align: Align,
        /// The text, which already fits in its room.
        text: String,
    },
}

/// Where a pointer finds the numbers of a group.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    /// The place.
    pub place: Place,
    /// The position in [`Shape::groups`], or in [`Shape::points`].
    pub group: usize,
    /// The position in [`Shape::series`]. `None` is all of them.
    pub series: Option<usize>,
}

/// The form of a [`Spot`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    /// A rectangle.
    Area(Area),
    /// A part of a circle.
    Slice(Slice),
}

impl Place {
    /// Returns `true` when the point is in it.
    pub fn has(&self, (x, y): Point) -> bool {
        match self {
            Self::Area(area) => {
                (area.left..=area.right).contains(&x) && (area.top..=area.bottom).contains(&y)
            }
            Self::Slice(slice) => {
                let (right, up) = (x - slice.middle.0, slice.middle.1 - y);
                let turn = right.atan2(up).rem_euclid(std::f64::consts::TAU);
                let turn = turn / std::f64::consts::TAU;
                right.hypot(up) <= slice.radius && (slice.turn.0..=slice.turn.1).contains(&turn)
            }
        }
    }
}

/// A plot with a place for each of its marks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Picture {
    /// The marks, from the back to the front.
    pub marks: Vec<Mark>,
    /// The places with numbers. The last one that has a point is the nearest to the viewer.
    pub spots: Vec<Spot>,
}

/// Gives each part of a plot its place. A program that shows the title itself leaves it out.
pub fn picture(shape: &Shape, (width, height): (f64, f64), has_title: bool) -> Picture {
    let mut picture = Picture::default();
    let mut area = Area { left: PAD, top: PAD, right: width - PAD, bottom: height - PAD };
    if has_title {
        let at = (PAD, PAD + 12.0);
        picture.text(at, 15.0, Paint::Ink, Align::Start, &shape.title, width - 2.0 * PAD);
        area.top += 28.0;
    }
    let notes = notes(shape);
    if !notes.is_empty() {
        let at = (PAD, area.bottom - 2.0);
        picture.text(at, TEXT, Paint::Quiet, Align::Start, &notes, width - 2.0 * PAD);
        area.bottom -= 22.0;
    }
    if shape.series.len() > 1 && shape.kind != Kind::Heatmap {
        picture.legend(&mut area, shape);
    }
    let has_numbers = !shape.points.is_empty()
        || shape.series.iter().flat_map(|series| &series.values).any(Option::is_some);
    if !has_numbers {
        let room = area.width();
        picture.text(area.middle(), 14.0, Paint::Quiet, Align::Middle, "No data", room);
        return picture;
    }
    match shape.kind {
        Kind::Number => picture.number(shape, &area),
        Kind::Pie { donut } => picture.pie(shape, &area, donut),
        Kind::Heatmap => picture.heatmap(shape, &area),
        _ => picture.with_axes(shape, area),
    }
    picture
}

impl Picture {
    /// Adds text. Text that is wider than `room` gets an ellipsis.
    fn text(&mut self, at: Point, size: f64, paint: Paint, align: Align, text: &str, room: f64) {
        self.marks.push(Mark::Text { at, size, paint, align, text: cut(text, size, room) });
    }

    /// One line of names, or more when they do not fit.
    fn legend(&mut self, area: &mut Area, shape: &Shape) {
        let (mut x, mut y) = (area.left, area.top + 8.0);
        for (i, series) in shape.series.iter().enumerate() {
            let name = series.group.as_ref().map_or("", |group| group.label.as_str());
            let wide = text_width(name, TEXT).min(160.0) + 34.0;
            if x > area.left && x + wide > area.right {
                (x, y) = (area.left, y + 18.0);
            }
            self.key((x, y - 8.0), shape.paint(i));
            self.text((x + 16.0, y + 1.0), TEXT, Paint::Ink, Align::Start, name, 160.0);
            x += wide;
        }
        area.top = y + 18.0;
    }

    /// A small square with the color of a name.
    fn key(&mut self, (left, top): Point, paint: Paint) {
        let area = Area { left, top, right: left + 10.0, bottom: top + 10.0 };
        self.marks.push(Mark::Rect(area, paint));
    }
}

/// What a person must know to read the picture correctly.
fn notes(shape: &Shape) -> String {
    let mut notes = Vec::new();
    if shape.shown < shape.of {
        let what = if shape.points.is_empty() { "groups" } else { "points" };
        let count = |n: u64| scale::with_separators(&n.to_string());
        notes.push(format!("Shows {} of {} {what}", count(shape.shown), count(shape.of)));
    }
    let parts = shape.groups.iter().filter(|group| group.is_part);
    let parts: Vec<&str> = parts.map(Group::plain_label).collect();
    if !parts.is_empty() {
        notes.push(format!("The data does not have all days of {}", parts.join(" and ")));
    }
    if !shape.without_x.is_empty() {
        // An average of averages would be wrong, so more series give only the fact.
        let number = match shape.without_x.as_slice() {
            [Some(amount)] => format!(": {}", scale::short(amount.to_f64())),
            _ => String::new(),
        };
        notes.push(format!("Not in the picture, without {}{number}", shape.x_name));
    }
    if shape.has_other() {
        notes.push("Other has all smaller groups".to_owned());
    }
    notes.join(". ")
}

impl Shape {
    /// The color of a series. The rest is not a group like the others, so it is grey in each kind.
    pub(crate) fn paint(&self, series: usize) -> Paint {
        let group = self.series.get(series).and_then(|series| series.group.as_ref());
        group.map_or(Paint::Series(series), |group| group.paint(series))
    }

    /// The part of a slice in its pie, or of a series in its bar when each bar is 100%. Other kinds
    /// show no parts.
    pub fn part(&self, group: usize, series: usize) -> Option<f64> {
        let value = |series: &Series| number(series.values.get(group).copied().flatten());
        let own = self.series.get(series)?;
        let whole: f64 = match self.kind {
            Kind::Pie { .. } => own.values.iter().map(|value| number(*value)).sum(),
            Kind::Bars(Bars::Share) => self.series.iter().map(value).sum(),
            _ => return None,
        };
        (whole > 0.0).then(|| value(own) / whole)
    }

    /// Returns `true` when one group has all the smaller ones in it.
    pub fn has_other(&self) -> bool {
        let series = self.series.iter().filter_map(|series| series.group.as_ref());
        series.chain(&self.groups).any(|group| matches!(group.kind, GroupKind::Other { .. }))
    }
}

impl Group {
    /// The color of a group that has the color `i` when it is not the rest.
    fn paint(&self, i: usize) -> Paint {
        if matches!(self.kind, GroupKind::Other { .. }) { Paint::Quiet } else { Paint::Series(i) }
    }
}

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

/// The width of a text. It is a guess, because an SVG file does not bring its own font.
fn text_width(text: &str, size: f64) -> f64 {
    text.chars().take(1_000).map(char_width).sum::<f64>() * size
}

/// The part of the font size that a character needs. A guess that is too small lets names overlap.
fn char_width(c: char) -> f64 {
    match c {
        ' ' | '.' | ',' | ':' | ';' | '\'' | '|' | '!' | 'i' | 'j' | 'l' | 'f' | 't' | 'r'
        | 'I' => 0.4,
        'm' | 'w' | 'M' | 'W' | '@' | '%' => 0.95,
        'A'..='Z' => 0.74,
        // Chinese, Japanese and Korean characters and emoji fill a square.
        '\u{1100}'..='\u{11ff}'
        | '\u{2e80}'..='\u{d7ff}'
        | '\u{f900}'..='\u{faff}'
        | '\u{ff00}'.. => 1.05,
        _ => 0.62,
    }
}

fn cut(text: &str, size: f64, room: f64) -> String {
    // A title that a program sets itself did not lose these signs yet.
    let text: String = text.chars().filter(|c| !is_dropped(*c)).take(1_000).collect();
    if text_width(&text, size) <= room {
        return text;
    }
    let mut left = room / size - 1.0;
    let fits = text.chars().take_while(|c| {
        left -= char_width(*c);
        left >= 0.0
    });
    fits.chain(['…']).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_name_ends_in_its_room_in_each_script() {
        for name in ["NoSpaces".repeat(30), "日本語の名前".repeat(30), "MW@%".repeat(30)] {
            let short = cut(&name, TEXT, 120.0);
            assert!(short.ends_with('…') && text_width(&short, TEXT) <= 126.0, "{short}");
        }
        assert!(cut(&"日本語".repeat(30), TEXT, 120.0).chars().count() <= 10);
        assert_eq!(cut("open", TEXT, 120.0), "open");
        assert_eq!(cut("a\u{202e}b", TEXT, 120.0), "ab");
    }
}
