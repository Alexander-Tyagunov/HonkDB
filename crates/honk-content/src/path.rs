//! The path of a document, which also gives the name of its files.
//!
//! A host can obey a file such as `_headers` or `_worker.js`, and macOS and Windows see `A` and `a` as
//! one file. So a path has only small letters, digits and `-`, and never a dot.

use honk_core::{ErrorCode, InputError, cut};

/// The path of the first page of the site.
pub const FIRST_PAGE: &str = "index";
/// The folder for pictures and fonts.
pub const MEDIA: &str = "media";

/// The most bytes of a path.
pub(crate) const MAX_PATH: usize = 200;
const MAX_PARTS: usize = 8;
/// A host can run the files in this folder.
const FUNCTIONS: &str = "functions";
/// Windows opens a device for such a name, also with an ending.
const DEVICES: [&str; 4] = ["con", "prn", "aux", "nul"];

/// Refuses a path that is not a safe name for a file.
///
/// Two different paths never give the same file: the file is the path with an ending.
pub fn check_path(path: &str) -> Result<(), InputError> {
    let refuse = |hint: &str| {
        let error = InputError::new(format!("'{}' is not a valid path", cut(path)));
        Err(error.code(ErrorCode::InvalidValue).hint(hint))
    };
    if path.len() > MAX_PATH || path.split('/').count() > MAX_PARTS {
        return refuse(&format!("use at most {MAX_PATH} characters and {MAX_PARTS} parts"));
    }
    for part in path.split('/') {
        let is_good = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-';
        if part.is_empty() || part.starts_with('-') || !part.bytes().all(is_good) {
            return refuse(
                "use a-z, 0-9 and -, with / between the parts, as in blog/my-first-post",
            );
        }
        if is_device(part) {
            return refuse("Windows keeps this name for a device");
        }
        if part == FIRST_PAGE && path != FIRST_PAGE {
            return refuse("index is only the first page of the site");
        }
    }
    if matches!(path.split('/').next(), Some(MEDIA | FUNCTIONS)) {
        return refuse("the site uses this folder for other files");
    }
    Ok(())
}

fn is_device(part: &str) -> bool {
    let is_port = |start: &str| {
        part.strip_prefix(start).is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
    };
    DEVICES.contains(&part) || is_port("com") || is_port("lpt")
}

/// The address of a document on the site.
pub fn address(path: &str) -> String {
    if path == FIRST_PAGE { "/".to_owned() } else { format!("/{path}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_a_safe_name_for_a_file() {
        let long = "a".repeat(MAX_PATH);
        for good in ["index", "about", "blog/2026-first", "404", "a/b/c/d/e/f/g/h", "com10", &long]
        {
            check_path(good).unwrap();
        }
        let longer = "a".repeat(MAX_PATH + 1);
        for bad in [
            "",
            "/",
            "/a",
            "a/",
            "a//b",
            ".",
            "..",
            "../x",
            "a/../b",
            "a.html",
            "_headers",
            "_worker.js",
            "functions",
            "functions/a",
            "media",
            "media/x",
            "A",
            "é",
            "a b",
            "a\\b",
            "a\0",
            "-a",
            "a/-b",
            "con",
            "a/nul",
            "com1",
            "lpt0",
            "blog/index",
            "index/a",
            "a/b/c/d/e/f/g/h/i",
            "a%2fb",
            &longer,
        ] {
            assert!(check_path(bad).is_err(), "{bad}");
        }
    }
}
