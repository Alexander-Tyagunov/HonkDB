//! Writes a 3D view as one web page, so that a reader can turn it.
//!
//! The view of blocks is the one of the web app, from the same source files. A page has one script
//! and one style sheet, and its policy permits only these two. The numbers are in a block of data
//! that the script reads, and nothing comes from the internet.

use std::fmt::Write as _;

use lobster_core::{Date, File, InputError, encode_base64};

use crate::cloud::{self, MAX_NUMBER, write_list};
use crate::digits::Seen;
use crate::page::with_rounding;
use crate::svg::escaped;
use crate::text::Text;
use crate::{Kind, MAX_FILE, MAX_RECORDS_FILE, Result, Shape, scale};

/// The style sheet of the 3D views.
pub const VIEW_STYLE: &str = include_str!("solid.css");

/// The parts of the script for blocks. A later part uses the names of the parts before it.
const BLOCKS: [&str; 7] = [
    include_str!("tools.js"),
    include_str!("../../../lobster-cli/src/web/pages/numbers.js"),
    include_str!("../../../lobster-cli/src/web/pages/camera.js"),
    include_str!("../../../lobster-cli/src/web/pages/light.js"),
    include_str!("../../../lobster-cli/src/web/pages/stage.js"),
    include_str!("blocks.js"),
    include_str!("start.js"),
];

/// The same for single records.
const RECORDS: [&str; 6] = [
    include_str!("tools.js"),
    include_str!("../../../lobster-cli/src/web/pages/numbers.js"),
    include_str!("dots.js"),
    include_str!("cloud.js"),
    include_str!("records.js"),
    include_str!("start_cloud.js"),
];

/// The parts for all views, for a program that sends the numbers later.
const VIEWS: [&str; 10] = [
    include_str!("tools.js"),
    include_str!("../../../lobster-cli/src/web/pages/numbers.js"),
    include_str!("../../../lobster-cli/src/web/pages/camera.js"),
    include_str!("../../../lobster-cli/src/web/pages/light.js"),
    include_str!("../../../lobster-cli/src/web/pages/stage.js"),
    include_str!("blocks.js"),
    include_str!("dots.js"),
    include_str!("cloud.js"),
    include_str!("records.js"),
    include_str!("../../../lobster-cli/src/web/pages/paint.js"),
];

/// One script with all views. `main` is its last part, and can use the names of the others.
pub fn view_script(main: &str) -> String {
    script(&[&VIEWS[..], &[main]].concat())
}

/// Makes a web page with the blocks of a table.
///
/// Blocks need a number from zero up for each group of each series. The page has only the rounded
/// numbers of [`crate::Numbers::Shown`]. `day` is the date of the export.
///
/// # Errors
///
/// Returns an error when blocks cannot show the numbers, or when the page would have more than
/// [`MAX_FILE`] bytes.
pub fn solid_page(shape: &Shape, day: Date) -> Result<String> {
    let values = values(shape, false)?;
    let data = |out: &mut Text| write_data(out, shape, &values);
    write(Text::new(MAX_FILE), (&shape.title, shape.rounding(Seen::Blocks)), data, &BLOCKS, day)
}

/// Makes a web page with the 3D view of single records.
///
/// The page has the rounded values of each record on the axes of the view, and no id. `day` is the
/// date of the export.
///
/// # Errors
///
/// Returns an error when there are no records, when a number is too large, or when the page would have
/// more than [`MAX_RECORDS_FILE`] bytes.
pub fn cloud_page(picture: &cloud::Picture, day: Date) -> Result<String> {
    if picture.count() == 0 {
        return Err(InputError::new("there are no records"));
    }
    if !picture.fits() {
        return Err(too_high());
    }
    let data = |out: &mut Text| picture.write_json(out, json);
    write(Text::new(MAX_RECORDS_FILE), (picture.title(), picture.rounding()), data, &RECORDS, day)
}

fn too_high() -> InputError {
    InputError::new("a number is too large for a page that a reader can turn")
        .hint("save the picture or the numbers")
}

fn write(
    mut out: Text,
    (title, rounding): (&str, Option<String>),
    data: impl FnOnce(&mut Text),
    parts: &[&str],
    day: Date,
) -> Result<String> {
    let (script, style) = (script(parts), lines(VIEW_STYLE));
    let (script_hash, style_hash) = (hash(&script)?, hash(&style)?);
    let title = escaped(title);
    let note = format!("Exported on {day}. The numbers here do not change.");
    let note = with_rounding(&note, rounding);
    // The policy must be before everything that it is about.
    out.push_str(&format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; \
         script-src 'sha256-{script_hash}'; style-src 'sha256-{style_hash}'; base-uri 'none'; \
         form-action 'none'\">\n\
         <meta name=\"viewport\" content=\"width=device-width\">\n\
         <title>{title}</title>\n<style>{style}</style>\n</head>\n<body>\n<main>\n\
         <h1>{title}</h1>\n<p>{note}</p>\n\
         <noscript><p>This page shows its numbers only when scripts are on.</p></noscript>\n\
         <div id=\"view\"></div>\n\
         <details id=\"numbers\" open><summary>Show the numbers</summary></details>\n</main>\n\
         <script type=\"application/json\" id=\"data\">"
    ));
    data(&mut out);
    out.push_str(&format!("</script>\n<script>{script}</script>\n</body>\n</html>\n"));
    out.finish()
}

/// The code that shows the page in another page. The frame can run its script, and it has no
/// access to the page around it.
pub fn solid_embed_code(shape: &Shape) -> String {
    embed_code(&shape.title)
}

/// The same for the page of single records.
pub fn cloud_embed_code(picture: &cloud::Picture) -> String {
    embed_code(picture.title())
}

fn embed_code(title: &str) -> String {
    format!(
        "<iframe src=\"ADDRESS-OF-THE-FILE\" title=\"{}\" sandbox=\"allow-scripts\" \
         width=\"100%\" height=\"720\"></iframe>",
        escaped(title)
    )
}

/// The blocks of a table as JSON, for [`view_script`]. A number that is not there, because its group
/// is too small, is `null`.
///
/// # Errors
///
/// Returns an error when blocks cannot show the numbers, or for more than [`MAX_FILE`] bytes.
pub fn solid_data(shape: &Shape) -> Result<String> {
    let values = values(shape, true)?;
    let mut out = Text::new(MAX_FILE);
    write_data(&mut out, shape, &values);
    out.finish()
}

/// The single records of a view as JSON, for [`view_script`].
///
/// # Errors
///
/// Returns an error when a number is too large, or for more than [`MAX_FILE`] bytes.
pub fn cloud_data(picture: &cloud::Picture) -> Result<String> {
    if !picture.fits() {
        return Err(too_high());
    }
    let mut out = Text::new(MAX_FILE);
    picture.write_json(&mut out, json);
    out.finish()
}

/// The rounded numbers of each series, when blocks can show all of them. An export has no gaps.
fn values(shape: &Shape, has_gaps: bool) -> Result<Vec<Vec<Option<f64>>>> {
    let wrong = || InputError::new("a page can turn only a table of numbers from zero up");
    if shape.kind != Kind::Heatmap || shape.groups.is_empty() || shape.series.is_empty() {
        return Err(wrong());
    }
    let mut all = Vec::with_capacity(shape.series.len());
    for series in &shape.series {
        let mut row = Vec::with_capacity(series.values.len());
        for amount in &series.values {
            let Some(amount) = amount else {
                if !has_gaps {
                    return Err(wrong());
                }
                row.push(None);
                continue;
            };
            let value = scale::rounded(amount.to_f64());
            if value > MAX_NUMBER {
                return Err(too_high());
            }
            if value.is_nan() || value < 0.0 {
                return Err(wrong());
            }
            row.push(Some(value));
        }
        all.push(row);
    }
    let has_height = all.iter().flatten().flatten().any(|value| *value > 0.0);
    if has_height { Ok(all) } else { Err(wrong()) }
}

/// Writes the numbers and the names that the view shows as JSON. Each name is there one time.
fn write_data(out: &mut Text, shape: &Shape, values: &[Vec<Option<f64>>]) {
    out.push_str(&format!(
        "{{\"title\":{},\"split\":{},\"value\":{},\"columns\":",
        json(&shape.title),
        json(shape.split_name.as_deref().unwrap_or_default()),
        json(&shape.value_name)
    ));
    write_list(out, shape.groups.iter().map(|group| json(&group.label)));
    out.push_str(",\"names\":");
    let names = shape.series.iter().map(|series| series.group.as_ref());
    write_list(out, names.map(|group| json(group.map_or("", |group| &group.label))));
    out.push_str(",\"values\":[");
    for (i, row) in values.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let number =
            |value: &Option<f64>| value.map_or_else(|| "null".to_owned(), |v| v.to_string());
        write_list(out, row.iter().map(number));
    }
    out.push_str("]}");
}

/// A text of JSON. Without a less-than sign, no text can end the block of data or start a script.
pub(crate) fn json(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '<' | '>' | '&' | '\u{2028}' | '\u{2029}' | '\0'..='\u{1f}' => {
                // Writing to a string cannot fail.
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// One script from the files. They are modules in the web app, and a page has no other file to
/// load, so the lines that connect them are not here.
fn script(parts: &[&str]) -> String {
    let mut out = String::from("(() => {\n\"use strict\";\n");
    for line in parts.iter().flat_map(|part| part.lines()) {
        if !line.starts_with("import ") {
            out.push_str(line.strip_prefix("export ").unwrap_or(line));
            out.push('\n');
        }
    }
    out.push_str("})();\n");
    out
}

/// A browser reads each end of a line as `\n` before it makes the hash.
fn lines(text: &str) -> String {
    text.lines().flat_map(|line| [line, "\n"]).collect()
}

/// The SHA-256 of a text, for the policy.
fn hash(text: &str) -> Result<String> {
    let file = File::new("part.txt", None, text.as_bytes())?;
    Ok(encode_base64(&file.sha256()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_is_whole_and_cannot_end_early() {
        for parts in [&BLOCKS[..], &RECORDS, &VIEWS] {
            let script = script(parts);
            for wrong in [
                "</script",
                "<!--",
                "http:",
                "https:",
                "innerHTML",
                "fetch(",
                "\nimport",
                "\nexport",
            ] {
                assert!(!script.contains(wrong), "{wrong}");
            }
            // A later line of an import would stay in the script.
            for part in parts {
                let imports = part.lines().filter(|line| line.starts_with("import "));
                assert!(imports.clone().all(|line| line.ends_with("\";")), "{part}");
            }
        }
        assert!(!VIEW_STYLE.contains("</style") && !VIEW_STYLE.contains("url("));
    }

    #[test]
    fn a_text_in_the_data_has_no_sign_of_markup() {
        let text = "</script><!-- \"\\ \n\u{2028}&";
        let written = json(text);
        assert!(!written.contains(['<', '>', '&', '\n', '\u{2028}']), "{written}");
        assert_eq!(serde_json::from_str::<String>(&written).ok().as_deref(), Some(text));
    }
}
