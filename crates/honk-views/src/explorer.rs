//! Opens a page on Windows with Explorer, which starts the browser of the person.

#[cfg(windows)]
use std::io;
use std::path::Path;

/// Explorer returns an error also when it opened the page. Its full path is given, so that no other
/// program with this name starts.
#[cfg(windows)]
pub fn open(page: &Path) -> io::Result<()> {
    let page = argument(page).ok_or(io::ErrorKind::InvalidInput)?;
    let system = std::env::var_os("SystemRoot").map(std::path::PathBuf::from);
    let system = system.filter(|path| path.is_absolute()).ok_or(io::ErrorKind::NotFound)?;
    let mut explorer = std::process::Command::new(system.join("explorer.exe"));
    explorer.arg(page).status().map(|_| ())
}

/// A web address or the full path of a page, which Explorer cannot read as something else. A link can
/// come from a shared database, and Explorer has its own meaning for a comma, a quote and a backslash,
/// such as in `/select,`.
fn argument(page: &Path) -> Option<String> {
    let page = page.to_str()?;
    if page.chars().any(char::is_control) {
        return None;
    }
    if page.starts_with("https://") || page.starts_with("http://") {
        let mut safe = String::with_capacity(page.len());
        for sign in page.chars() {
            match sign {
                ',' => safe.push_str("%2C"),
                '"' => safe.push_str("%22"),
                '\\' => safe.push_str("%5C"),
                ' ' => safe.push_str("%20"),
                _ => safe.push(sign),
            }
        }
        return Some(safe);
    }
    // A path has no other form for these signs, so the person opens such a page.
    let is_page = matches!(page.as_bytes(), [disk, b':', b'\\', ..] if disk.is_ascii_alphabetic())
        && page.ends_with(".html");
    (is_page && !page.contains([',', '"', '/'])).then(|| page.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explorer_gets_only_an_address_or_a_page() {
        let read = |page: &str| argument(Path::new(page));
        let good = "https://honkdb.com/docs/server?a=1&b=%20#in-the-desktop-app";
        assert_eq!(read(good).as_deref(), Some(good));
        assert_eq!(
            read(r#"https://a.example/,/select,"C:\x y""#).as_deref(),
            Some("https://a.example/%2C/select%2C%22C:%5Cx%20y%22")
        );
        let page = r"C:\Users\Anna B\AppData\Local\HonkDB\honk-01\open.html";
        assert_eq!(read(page).as_deref(), Some(page));
        for wrong in [
            "",
            "calc.exe",
            "/select,C:\\a.html",
            "file:///C:/a.html",
            r"\\computer\a.html",
            r"C:\a.exe",
            r"C:\a,b.html",
            r"C:a.html",
            "C:\\a\n.html",
            "https://a.example/\n",
        ] {
            assert_eq!(read(wrong), None, "{wrong:?}");
        }
    }
}
