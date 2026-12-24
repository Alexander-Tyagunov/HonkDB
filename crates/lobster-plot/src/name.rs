//! Safe names for exported files.

/// The most characters of a file name, without its end. A disk permits 255 bytes.
const MAX_FILE_NAME: usize = 60;
/// Windows opens a device for these names.
const DEVICES: [&str; 4] = ["con", "prn", "aux", "nul"];

/// A file name from the title of a plot: no folder, no control characters and no hidden file.
pub fn file_name(title: &str, end: &str) -> String {
    let clean = |c: char| if c.is_alphanumeric() || "-_".contains(c) { c } else { ' ' };
    let text: String = title.chars().take(MAX_FILE_NAME).map(clean).collect();
    let words: Vec<&str> = text.split_whitespace().collect();
    let name = words.join(" ");
    let is_device = |name: &str| {
        let name = name.to_lowercase();
        let port = name.strip_prefix("com").or_else(|| name.strip_prefix("lpt"));
        DEVICES.contains(&name.as_str()) || port.is_some_and(|n| n.chars().count() == 1)
    };
    let name = if name.is_empty() || is_device(&name) { format!("plot {name}") } else { name };
    format!("{}.{end}", name.trim_end())
}
