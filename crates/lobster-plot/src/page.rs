//! Writes a plot as one web page, to share it or to put it into another page.
//!
//! The page has no script, so a frame can forbid everything. Its policy forbids all content from
//! outside, and permits only the one style sheet of this module. All text of the data is escaped.

use lobster_core::{Date, Value};

use crate::digits::Seen;
use crate::svg::{add, escaped, slice_start, write_marks};
use crate::text::Text;
use crate::{
    Kind, MAX_FILE, MAX_SERIES, Numbers, Paint, Place, Result, Series, Shape, Spot, picture, scale,
};

/// The size of the drawing. A browser makes it smaller or larger.
const SIZE: (f64, f64) = (960.0, 500.0);

/// The most bytes of a [`live_page`]. Many people can load it, and each of them costs money.
pub const MAX_LIVE_PAGE: usize = 256 << 10;

/// The style sheet. After a change, the test of the page says the new [`STYLE_HASH`].
const STYLE: &str = "\
:root{color-scheme:light dark;--page:#ffffff;--ink:#191919;--quiet:#666666;--grid:#e4e4e4;\
--s0:#257de0;--s1:#f47230;--s2:#00b894;--s3:#f2a600;--s4:#ee7fac;--s5:#008a17;--s6:#6a4ce2;\
--s7:#ec4647;--low:#cce3fd;--high:#0e3d7e;--zero:#efefef;--below:#dc3c3d}\
@media(prefers-color-scheme:dark){:root{--page:#1f1e1d;--ink:#eceae6;--quiet:#a5a19a;\
--grid:#343331;--s0:#4f86f7;--s1:#b9821a;--s2:#1ba37e;--s3:#e8684f;--s4:#a070f0;--s5:#d65a9a;\
--s6:#7e9f2e;--s7:#2a9dbf;--low:#1d3a66;--high:#a9cdfb;--zero:#343331;--below:#f08a80}}\
body{margin:0;padding:16px;background:var(--page);color:var(--ink);font:14px/1.5 sans-serif}\
main{max-width:960px;margin:auto}\
h1{font-size:20px;line-height:1.3;margin:0 16px;overflow-wrap:anywhere}\
p{color:var(--quiet);margin:4px 16px}\
div{overflow-x:auto}\
svg{display:block;width:100%;min-width:560px;height:auto}\
details{margin:8px 16px}\
summary{cursor:pointer}\
table{border-collapse:collapse;margin-top:8px}\
th,td{text-align:left;padding:4px 16px 4px 0;border-bottom:1px solid var(--grid)}\
.n{text-align:right;font-variant-numeric:tabular-nums}";

/// The SHA-256 of [`STYLE`], for the policy of the page.
const STYLE_HASH: &str = "wOESCg+B94o56eXSJ42wenoKM1bxnBEEt3eG7DUjkSM=";

/// Makes a web page with the drawing, its numbers at the pointer and a table of them.
///
/// It has only the numbers of [`Numbers::Shown`]. `day` is the date of the export, because
/// the numbers in the page never change. The colors follow the light or dark mode of the reader.
///
/// # Errors
///
/// Returns an error when the page would have more than [`MAX_FILE`] bytes.
pub fn page(shape: &Shape, day: Date) -> Result<String> {
    let note = format!("Exported on {day}. The numbers here do not change.");
    write(shape, &note, None, MAX_FILE)
}

/// Makes the same page for a chart that a program keeps up to date. `note` is the line below the
/// title. The page loads itself again after this number of minutes.
///
/// # Errors
///
/// Returns an error when the page would have more than [`MAX_LIVE_PAGE`] bytes.
pub fn live_page(shape: &Shape, note: &str, minutes: u32) -> Result<String> {
    write(shape, note, Some(minutes), MAX_LIVE_PAGE)
}

/// Takes the place of a [`live_page`] without numbers. It is the same text for each chart.
pub fn empty_live_page(minutes: u32) -> Result<String> {
    let mut out = Text::new(MAX_LIVE_PAGE);
    head(&mut out, "Chart", Some(minutes));
    out.push_str(
        "<body>\n<main>\n<p>This chart is not available.</p>\n</main>\n</body>\n</html>\n",
    );
    out.finish()
}

/// The rules of each page for a browser. A server can send them too, with more of them after a semicolon.
#[must_use]
pub fn page_policy() -> String {
    format!("default-src 'none'; style-src 'sha256-{STYLE_HASH}'")
}

fn write(shape: &Shape, note: &str, minutes: Option<u32>, most: usize) -> Result<String> {
    let title = escaped(&shape.title);
    let mut out = Text::new(most);
    head(&mut out, &title, minutes);
    add(&mut out, format_args!("<body>\n<main>\n<h1>{title}</h1>"));
    add(
        &mut out,
        format_args!("<p>{}</p>", with_rounding(&escaped(note), shape.rounding(Seen::Table))),
    );
    drawing(&mut out, shape, &title);
    table(&mut out, shape);
    out.push_str("</main>\n</body>\n</html>\n");
    out.finish()
}

/// The line below the title. A reader cannot see that 18,600 is a rounded number.
pub(crate) fn with_rounding(note: &str, rounding: Option<String>) -> String {
    rounding.map_or_else(|| note.to_owned(), |rounding| format!("{note} {rounding}"))
}

fn head(out: &mut Text, title: &str, minutes: Option<u32>) {
    out.push_str("<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n");
    // The policy must be before everything that it is about.
    add(out, format_args!("<meta charset=\"utf-8\">"));
    let policy = page_policy();
    add(out, format_args!("<meta http-equiv=\"Content-Security-Policy\" content=\"{policy}\">"));
    if let Some(minutes) = minutes {
        let seconds = u64::from(minutes) * 60;
        add(out, format_args!("<meta http-equiv=\"refresh\" content=\"{seconds}\">"));
    }
    out.push_str("<meta name=\"viewport\" content=\"width=device-width\">\n");
    add(out, format_args!("<title>{title}</title>\n<style>{STYLE}</style>\n</head>"));
}

/// The code that shows the page of a plot in another page. The frame has no rights at all.
pub fn embed_code(shape: &Shape) -> String {
    embed("ADDRESS-OF-THE-FILE", &shape.title, "")
}

/// The same for a [`live_page`]. A page can load itself again only with the right to run scripts, and
/// its policy still forbids all of them.
pub fn live_embed_code(file: &str, title: &str) -> String {
    embed(&format!("https://YOUR-ADDRESS/{file}"), title, "allow-scripts")
}

fn embed(address: &str, title: &str, rights: &str) -> String {
    format!(
        "<iframe src=\"{address}\" title=\"{}\" sandbox=\"{rights}\" width=\"100%\" \
         height=\"680\"></iframe>",
        escaped(title)
    )
}

fn drawing(out: &mut Text, shape: &Shape, title: &str) {
    let picture = picture(shape, SIZE, false);
    let (width, height) = SIZE;
    add(
        out,
        format_args!(
            "<div>\n<svg viewBox=\"0 0 {width} {height}\" font-family=\"sans-serif\" \
             role=\"img\" aria-label=\"{title}\">"
        ),
    );
    write_marks(out, &picture.marks, theme_color);
    // A browser shows the title of the last shape under the pointer, as the app does.
    for spot in &picture.spots {
        if out.is_full() {
            return;
        }
        let text = escaped_lines(&numbers_at(shape, spot));
        let hint = format_args!("fill=\"none\" pointer-events=\"all\"><title>{text}</title>");
        match &spot.place {
            Place::Slice(slice) => add(out, format_args!("{} {hint}</path>", slice_start(slice))),
            Place::Area(area) => add(
                out,
                format_args!(
                    "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" {hint}</rect>",
                    area.left,
                    area.top,
                    (area.right - area.left).max(0.0),
                    (area.bottom - area.top).max(0.0)
                ),
            ),
        }
    }
    out.push_str("</svg>\n</div>\n");
}

/// A name of [`STYLE`], so that the drawing has the colors of the mode of the reader.
fn theme_color(paint: Paint) -> String {
    let mix = |low: &str, high: &str, part: f64| {
        let part = part.clamp(0.0, 1.0) * 100.0;
        format!("color-mix(in srgb,var(--{high}) {part:.1}%,var(--{low}))")
    };
    match paint {
        Paint::Series(i) => format!("var(--s{})", i % MAX_SERIES),
        Paint::Ink => "var(--ink)".to_owned(),
        Paint::Quiet => "var(--quiet)".to_owned(),
        Paint::Grid => "var(--grid)".to_owned(),
        Paint::Surface => "var(--page)".to_owned(),
        Paint::Heat(part) => mix("low", "high", part),
        Paint::Above(part) => mix("zero", "high", part),
        Paint::Below(part) => mix("zero", "below", part),
    }
}

/// The numbers of a place as the picture has them, one on each line.
fn numbers_at(shape: &Shape, spot: &Spot) -> Vec<String> {
    if shape.kind == Kind::Number {
        let tip = shape.tip(spot);
        return tip
            .group
            .into_iter()
            .chain(tip.values.into_iter().map(|value| value.text))
            .collect();
    }
    let number = |value: f64| scale::exact(scale::rounded(value));
    if let Some((x, y)) = shape.points.get(spot.group) {
        return vec![
            format!("{}: {}", shape.x_name, number(x.to_f64())),
            format!("{}: {}", shape.value_name, number(y.to_f64())),
        ];
    }
    let group = shape.groups.get(spot.group).map_or(&shape.value_name, |group| &group.label);
    let series = shape.series.iter().enumerate();
    let series = series.filter(|(i, _)| spot.series.is_none_or(|own| own == *i));
    let line = |(i, series): (usize, &Series)| {
        let amount = series.values.get(spot.group).copied().flatten();
        let text = amount.map_or_else(|| "No value".to_owned(), |a| number(a.to_f64()));
        let name = series.group.as_ref().map_or(&shape.value_name, |group| &group.label);
        let part = shape.part(spot.group, i);
        let part = part.map(|part| format!(" ({:.1}%)", part * 100.0)).unwrap_or_default();
        format!("{name}: {text}{part}")
    };
    std::iter::once(group.clone()).chain(series.map(line)).collect()
}

/// Escapes each line by itself, because [`escaped`] removes the ends of lines.
fn escaped_lines(lines: &[String]) -> String {
    lines.iter().map(|line| escaped(line)).collect::<Vec<_>>().join("\n")
}

fn table(out: &mut Text, shape: &Shape) {
    let table = shape.table(Numbers::Shown);
    out.push_str("<details>\n<summary>Show the numbers</summary>\n<table>\n<tr>");
    for column in &table.columns {
        out.push_str(&format!("<th>{}</th>", escaped(&column.name)));
    }
    out.push_str("</tr>\n");
    for row in &table.rows {
        if out.is_full() {
            return;
        }
        out.push_str("<tr>");
        for (value, column) in row.iter().zip(&table.columns) {
            out.push_str(&match value {
                Value::Int(_) | Value::Decimal(_) if shape.kind == Kind::Number => {
                    let number = scale::with_separators(&value.show(&column.ty));
                    format!("<td class=\"n\">{}</td>", escaped(&number))
                }
                Value::Null => "<td></td>".to_owned(),
                Value::Float(number) => format!("<td class=\"n\">{}</td>", scale::exact(*number)),
                other => format!("<td>{}</td>", escaped(&other.to_string())),
            });
        }
        out.push_str("</tr>\n");
    }
    out.push_str("</table>\n</details>\n");
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use lobster_core::{File, encode_base64};

    use super::*;
    use crate::svg::color;

    #[test]
    fn the_policy_permits_the_style_sheet() {
        let hash = File::new("style.css", None, STYLE.as_bytes()).unwrap().sha256();
        assert_eq!(encode_base64(&hash), STYLE_HASH);
    }

    #[test]
    fn a_drawing_in_a_page_has_the_names_of_the_same_colors() {
        // The light mode of a page and an SVG file must not differ.
        for i in 0..MAX_SERIES {
            assert!(STYLE.contains(&format!("--s{i}:{}", color(Paint::Series(i)))));
        }
        for (name, paint) in [
            ("page", Paint::Surface),
            ("ink", Paint::Ink),
            ("quiet", Paint::Quiet),
            ("grid", Paint::Grid),
            ("low", Paint::Heat(0.0)),
            ("high", Paint::Heat(1.0)),
            ("zero", Paint::Above(0.0)),
            ("below", Paint::Below(1.0)),
        ] {
            assert!(STYLE.contains(&format!("--{name}:{}", color(paint))), "{name}");
        }
    }
}
