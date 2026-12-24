//! The text of an SVG file. All text from the data goes through [`escaped`].

use std::fmt::Write;

use super::SURFACE;

/// A part of the picture.
#[derive(Clone, Copy)]
pub(super) struct Area {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

impl Area {
    pub(super) fn width(&self) -> f64 {
        (self.right - self.left).max(1.0)
    }

    pub(super) fn height(&self) -> f64 {
        (self.bottom - self.top).max(1.0)
    }

    pub(super) fn middle(&self) -> (f64, f64) {
        (f64::midpoint(self.left, self.right), f64::midpoint(self.top, self.bottom))
    }
}

/// The side of a text at its place.
#[derive(Clone, Copy)]
pub(super) enum Align {
    Start,
    Middle,
    End,
}

pub(super) struct Canvas(String);

impl Canvas {
    pub(super) fn new(width: f64, height: f64, title: &str) -> Self {
        let mut canvas = Self(String::new());
        let title = escaped(title);
        canvas.add(format_args!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" \
             viewBox=\"0 0 {width} {height}\" font-family=\"sans-serif\" role=\"img\" \
             aria-label=\"{title}\">"
        ));
        canvas.rect((0.0, 0.0), (width, height), SURFACE);
        canvas
    }

    pub(super) fn finish(mut self) -> String {
        self.0.push_str("</svg>\n");
        self.0
    }

    fn add(&mut self, element: std::fmt::Arguments<'_>) {
        // A write to a string cannot fail.
        let _ = self.0.write_fmt(element);
        self.0.push('\n');
    }

    pub(super) fn rect(&mut self, (x, y): (f64, f64), (width, height): (f64, f64), fill: &str) {
        self.add(format_args!(
            "<rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{:.2}\" height=\"{:.2}\" fill=\"{fill}\"/>",
            width.max(0.0),
            height.max(0.0)
        ));
    }

    pub(super) fn line(&mut self, from: (f64, f64), to: (f64, f64), color: &str) {
        self.add(format_args!(
            "<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{color}\"/>",
            from.0, from.1, to.0, to.1
        ));
    }

    /// A line in the color of the surface, which separates two marks.
    pub(super) fn separate(&mut self, from: (f64, f64), to: (f64, f64)) {
        self.stroke(&path(&[from, to]), SURFACE);
    }

    pub(super) fn dot(&mut self, (x, y): (f64, f64), radius: f64, fill: &str) {
        self.add(format_args!(
            "<circle cx=\"{x:.2}\" cy=\"{y:.2}\" r=\"{radius}\" fill=\"{fill}\" \
             stroke=\"{SURFACE}\"/>"
        ));
    }

    /// Fills a path. The text of the path comes from [`path`] or from numbers.
    pub(super) fn fill(&mut self, path: &str, color: &str, opacity: f64) {
        self.add(format_args!("<path d=\"{path}\" fill=\"{color}\" fill-opacity=\"{opacity}\"/>"));
    }

    pub(super) fn stroke(&mut self, path: &str, color: &str) {
        self.add(format_args!(
            "<path d=\"{path}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"2\" \
             stroke-linejoin=\"round\" stroke-linecap=\"round\"/>"
        ));
    }

    /// Writes text with its line at `y`. Text that is wider than `room` gets an ellipsis.
    pub(super) fn text(
        &mut self,
        (x, y): (f64, f64),
        size: f64,
        color: &str,
        align: Align,
        text: &str,
        room: f64,
    ) {
        let anchor = match align {
            Align::Start => "start",
            Align::Middle => "middle",
            Align::End => "end",
        };
        let text = escaped(&cut(text, size, room));
        self.add(format_args!(
            "<text x=\"{x:.2}\" y=\"{y:.2}\" font-size=\"{size}\" fill=\"{color}\" \
             text-anchor=\"{anchor}\">{text}</text>"
        ));
    }
}

/// The width of a text. It is a guess, because the file does not bring its own font.
pub(super) fn width(text: &str, size: f64) -> f64 {
    text.chars().take(1_000).count() as f64 * size * 0.56
}

fn cut(text: &str, size: f64, room: f64) -> String {
    if width(text, size) <= room {
        return text.to_owned();
    }
    let fits = (room / (size * 0.56)) as usize;
    text.chars().take(fits.saturating_sub(1)).chain(['…']).collect()
}

/// The path through points.
pub(super) fn path(points: &[(f64, f64)]) -> String {
    let mut path = String::new();
    for (i, (x, y)) in points.iter().enumerate() {
        let _ = write!(path, "{}{x:.2} {y:.2}", if i == 0 { 'M' } else { 'L' });
    }
    path
}

/// Text that cannot end its element or its attribute. XML has no control characters, and a sign
/// that changes the direction of text could make a label look like another one.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{fffe}' | '\u{ffff}' => {}
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}
