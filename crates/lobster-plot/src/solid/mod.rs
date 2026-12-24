//! Writes a 3D view as one web page, so that a reader can turn it.
//!
//! The view of blocks is the one of the web app, from the same source files. A page has one script
//! and one style sheet, and its policy permits only these two. The numbers are in a block of data
//! that the script reads, and nothing comes from the internet.

use std::fmt::Write as _;

use lobster_core::{Date, File, encode_base64};

use crate::{Amount, Kind, Series, Shape, cloud, scale, svg::escaped};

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

/// Makes a web page with the blocks of a table, or `None` when blocks cannot show its numbers.
///
/// Blocks need a number from zero up for each group of each series. The page has only the rounded
/// numbers of [`crate::Numbers::Shown`]. `day` is the date of the export.
pub fn solid_page(shape: &Shape, day: Date) -> Option<String> {
    write(&shape.title, &data(shape, false)?, &BLOCKS, day)
}

/// Makes a web page with the 3D view of single records, or `None` when there are no records.
///
/// The page has the rounded values of each record on the axes of the view, and no id. `day` is the
/// date of the export.
pub fn cloud_page(picture: &cloud::Picture, day: Date) -> Option<String> {
    if picture.count() == 0 {
        return None;
    }
    write(picture.title(), &cloud_data(picture), &RECORDS, day)
}

fn write(title: &str, data: &str, parts: &[&str], day: Date) -> Option<String> {
    let (script, style) = (script(parts), lines(VIEW_STYLE));
    let (script_hash, style_hash) = (hash(&script)?, hash(&style)?);
    let title = escaped(title);
    // The policy must be before everything that it is about.
    Some(format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; \
         script-src 'sha256-{script_hash}'; style-src 'sha256-{style_hash}'; base-uri 'none'; \
         form-action 'none'\">\n\
         <meta name=\"viewport\" content=\"width=device-width\">\n\
         <title>{title}</title>\n<style>{style}</style>\n</head>\n<body>\n<main>\n\
         <h1>{title}</h1>\n<p>Exported on {day}. The numbers here do not change.</p>\n\
         <noscript><p>This page shows its numbers only when scripts are on.</p></noscript>\n\
         <div id=\"view\"></div>\n\
         <details id=\"numbers\" open><summary>Show the numbers</summary></details>\n</main>\n\
         <script type=\"application/json\" id=\"data\">{data}</script>\n\
         <script>{script}</script>\n</body>\n</html>\n"
    ))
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
/// is too small, is `null`. Returns `None` when blocks cannot show the numbers.
pub fn solid_data(shape: &Shape) -> Option<String> {
    data(shape, true)
}

/// The single records of a view as JSON, for [`view_script`].
pub fn cloud_data(picture: &cloud::Picture) -> String {
    picture.json(json)
}

/// The numbers and the names that the view shows, as JSON. An export has no gaps.
fn data(shape: &Shape, has_gaps: bool) -> Option<String> {
    if shape.kind != Kind::Heatmap || shape.groups.is_empty() || shape.series.is_empty() {
        return None;
    }
    let number = |amount: &Option<Amount>| {
        let Some(amount) = amount else { return has_gaps.then_some(None) };
        let value = scale::rounded(amount.to_f64());
        (value.is_finite() && value >= 0.0).then_some(Some(value))
    };
    let row = |series: &Series| series.values.iter().map(number).collect::<Option<Vec<_>>>();
    let values = shape.series.iter().map(row).collect::<Option<Vec<_>>>()?;
    let mut all = values.iter().flatten().flatten();
    if !all.any(|value| *value > 0.0) {
        return None;
    }
    let names = shape.series.iter().map(|series| series.group.as_ref().map(|g| g.label.as_str()));
    let names = names.collect::<Option<Vec<&str>>>()?;
    let numbers = values.iter().map(|row| {
        let number = |value: &Option<f64>| value.map_or("null".to_owned(), |v| v.to_string());
        let row: Vec<String> = row.iter().map(number).collect();
        format!("[{}]", row.join(","))
    });
    Some(format!(
        "{{\"title\":{},\"split\":{},\"value\":{},\"columns\":{},\"names\":{},\"values\":[{}]}}",
        json(&shape.title),
        json(shape.split_name.as_deref().unwrap_or_default()),
        json(&shape.value_name),
        list(shape.groups.iter().map(|group| group.label.as_str())),
        list(names),
        numbers.collect::<Vec<_>>().join(",")
    ))
}

fn list<'a>(texts: impl IntoIterator<Item = &'a str>) -> String {
    format!("[{}]", texts.into_iter().map(json).collect::<Vec<_>>().join(","))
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
fn hash(text: &str) -> Option<String> {
    let file = File::new("part.txt", None, text.as_bytes()).ok()?;
    Some(encode_base64(&file.sha256()))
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
