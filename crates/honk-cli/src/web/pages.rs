//! The files of the app. They are in the program, so no request can reach another file.

use std::sync::OnceLock;

use aws_lc_rs::digest::{SHA256, digest};

use crate::token::hex;

pub struct Page {
    pub path: &'static str,
    pub kind: &'static str,
    pub content: &'static [u8],
    tag: OnceLock<String>,
}

macro_rules! page {
    ($path:literal, $kind:literal, $file:literal) => {
        page!($path, $kind, in "pages/", $file)
    };
    ($path:literal, $kind:literal, in $dir:literal, $file:literal) => {
        Page::new($path, $kind, include_bytes!(concat!($dir, $file)))
    };
}

pub static PAGES: [Page; 56] = [
    page!("/", "text/html; charset=utf-8", "index.html"),
    page!("/app.css", "text/css; charset=utf-8", "app.css"),
    page!("/app.js", "text/javascript; charset=utf-8", "app.js"),
    page!("/session.js", "text/javascript; charset=utf-8", "session.js"),
    page!("/ui.js", "text/javascript; charset=utf-8", "ui.js"),
    page!("/schema.js", "text/javascript; charset=utf-8", "schema.js"),
    page!("/rows.js", "text/javascript; charset=utf-8", "rows.js"),
    page!("/grid.js", "text/javascript; charset=utf-8", "grid.js"),
    page!("/records.js", "text/javascript; charset=utf-8", "records.js"),
    page!("/query.js", "text/javascript; charset=utf-8", "query.js"),
    page!("/history.js", "text/javascript; charset=utf-8", "history.js"),
    page!("/import.js", "text/javascript; charset=utf-8", "import.js"),
    page!("/export.js", "text/javascript; charset=utf-8", "export.js"),
    page!("/edit.js", "text/javascript; charset=utf-8", "edit.js"),
    page!("/file.js", "text/javascript; charset=utf-8", "file.js"),
    page!("/place.js", "text/javascript; charset=utf-8", "place.js"),
    page!("/steps.js", "text/javascript; charset=utf-8", "steps.js"),
    page!("/enter.js", "text/javascript; charset=utf-8", "enter.js"),
    page!("/databases.js", "text/javascript; charset=utf-8", "databases.js"),
    page!("/collection.js", "text/javascript; charset=utf-8", "collection.js"),
    page!("/new-fields.js", "text/javascript; charset=utf-8", "new-fields.js"),
    page!("/rename.js", "text/javascript; charset=utf-8", "rename.js"),
    page!("/confirm.js", "text/javascript; charset=utf-8", "confirm.js"),
    page!("/fields.js", "text/javascript; charset=utf-8", "fields.js"),
    page!("/rules.js", "text/javascript; charset=utf-8", "rules.js"),
    page!("/pattern.js", "text/javascript; charset=utf-8", "pattern.js"),
    page!("/recipe.js", "text/javascript; charset=utf-8", "recipe.js"),
    page!("/links.js", "text/javascript; charset=utf-8", "links.js"),
    page!("/suggest.js", "text/javascript; charset=utf-8", "suggest.js"),
    page!("/help.js", "text/javascript; charset=utf-8", "help.js"),
    page!("/markdown.js", "text/javascript; charset=utf-8", "markdown.js"),
    page!("/citation.js", "text/javascript; charset=utf-8", "citation.js"),
    page!("/help-hash.js", "text/javascript; charset=utf-8", "help-hash.js"),
    // The documents of this version. They have no data, and an agent gets the same text.
    page!("/help.json", "application/json", in "../../../../docs/agent/", "docs.json"),
    page!("/password.js", "text/javascript; charset=utf-8", "password.js"),
    page!("/charts.js", "text/javascript; charset=utf-8", "charts.js"),
    page!("/plot.js", "text/javascript; charset=utf-8", "plot.js"),
    page!("/paint.js", "text/javascript; charset=utf-8", "paint.js"),
    page!("/share.js", "text/javascript; charset=utf-8", "share.js"),
    page!("/frame.js", "text/javascript; charset=utf-8", "frame.js"),
    page!("/view.js", "text/javascript; charset=utf-8", "view.js"),
    page!("/views.js", "text/javascript; charset=utf-8", "views.js"),
    page!("/analysis.js", "text/javascript; charset=utf-8", "analysis.js"),
    page!("/table.js", "text/javascript; charset=utf-8", "table.js"),
    page!("/numbers.js", "text/javascript; charset=utf-8", "numbers.js"),
    page!("/values.js", "text/javascript; charset=utf-8", "values.js"),
    page!("/draw.js", "text/javascript; charset=utf-8", "draw.js"),
    page!("/stage.js", "text/javascript; charset=utf-8", "stage.js"),
    page!("/light.js", "text/javascript; charset=utf-8", "light.js"),
    page!("/camera.js", "text/javascript; charset=utf-8", "camera.js"),
    page!("/scene.js", "text/javascript; charset=utf-8", "scene.js"),
    page!("/workspace.js", "text/javascript; charset=utf-8", "workspace.js"),
    page!("/inter.ttf", "font/ttf", in "../../../honk-app/assets/", "InterVariable.ttf"),
    page!("/mono.ttf", "font/ttf", in "../../../honk-app/assets/", "JetBrainsMonoVariable.ttf"),
    page!("/mark.svg", "image/svg+xml", in "../../../../assets/mascot/", "mark-tiny.svg"),
    page!("/mascot.svg", "image/svg+xml", in "../../../../assets/mascot/", "night-rider.svg"),
];

impl Page {
    pub const fn new(path: &'static str, kind: &'static str, content: &'static [u8]) -> Self {
        Self { path, kind, content, tag: OnceLock::new() }
    }

    pub fn find(path: &str) -> Option<&'static Self> {
        PAGES.iter().find(|page| page.path == path)
    }

    /// Changes with the content, so a browser never uses the page of an earlier version.
    pub fn tag(&'static self) -> &'static str {
        self.tag.get_or_init(|| {
            let hash = hex(digest(&SHA256, self.content).as_ref());
            format!("\"{}\"", &hash[..32])
        })
    }
}
