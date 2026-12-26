//! The page of a frame. It is the same text for all frames, so it tells nothing about one.

use std::sync::LazyLock;

use hyper::StatusCode;
use lobster_plot::{VIEW_STYLE, view_script};

use crate::web::route::Reply;

const HTML: &str = "text/html; charset=utf-8";
const FRAME: &str = include_str!("page/frame.html");
const NOTHING: &str = "<!DOCTYPE html>\n<html lang=\"en\">\n<meta charset=\"utf-8\">\n\
                       <title>Chart</title>\n<p>This chart is not available.</p>\n</html>\n";
const APP_STYLE: &str = include_str!("../web/pages/app.css");

static SCRIPT: LazyLock<String> = LazyLock::new(|| view_script(include_str!("page/frame.js")));
static STYLE: LazyLock<String> = LazyLock::new(|| {
    [app_style().unwrap_or_default().as_str(), VIEW_STYLE, include_str!("page/frame.css")]
        .join("\n")
});

pub fn frame() -> Reply {
    Reply::new(StatusCode::OK, HTML, FRAME)
}

/// For an unknown, a stopped and an ended frame, and for each other address.
pub fn nothing() -> Reply {
    Reply::new(StatusCode::NOT_FOUND, HTML, NOTHING)
}

pub fn script() -> &'static str {
    &SCRIPT
}

pub fn style() -> &'static str {
    &STYLE
}

/// The colors and the rules for plots from the style sheet of the web app.
fn app_style() -> Option<String> {
    let part = |start: &str, end: &str| {
        let from = APP_STYLE.find(start)?;
        let size = APP_STYLE[from..].find(end)?;
        Some(&APP_STYLE[from..from + size])
    };
    let colors = part(":root {", "* { box-sizing")?;
    let plot = part(".tip .series {", ".ask.share")?;
    Some(format!("{colors}{plot}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_has_all_its_parts_and_loads_nothing_else() {
        let style = style();
        for part in ["--s7:", "--heat-low:", ".mark-curve", ".places", ".stage3d", ".tip {"] {
            assert!(style.contains(part), "{part}");
        }
        for foreign in ["url(", "@import", "http:", "https:"] {
            assert!(!style.contains(foreign), "{foreign}");
        }
        let script = script();
        for foreign in ["https:", "http:", "innerHTML", "postMessage", "eval(", "localStorage"] {
            assert!(!script.contains(foreign), "{foreign}");
        }
        for inline in ["<script>", "<style", "style=", "onclick", "onload", "http"] {
            assert!(!FRAME.contains(inline), "{inline}");
        }
    }
}
