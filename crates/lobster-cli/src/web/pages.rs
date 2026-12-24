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
        Page {
            path: $path,
            kind: $kind,
            content: include_bytes!(concat!("pages/", $file)),
            tag: OnceLock::new(),
        }
    };
}

pub static PAGES: [Page; 4] = [
    page!("/", "text/html; charset=utf-8", "index.html"),
    page!("/app.css", "text/css; charset=utf-8", "app.css"),
    page!("/app.js", "text/javascript; charset=utf-8", "app.js"),
    page!("/session.js", "text/javascript; charset=utf-8", "session.js"),
];

impl Page {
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
