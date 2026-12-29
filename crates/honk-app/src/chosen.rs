//! The theme that the person selected, in a file next to the list of the databases.

use std::fs;
use std::io::Read;
use std::path::Path;

use eframe::egui::ThemePreference;

use crate::known::{List, lock, write};

const FILE: &str = "theme.txt";
const THEMES: [(&str, ThemePreference); 3] = [
    ("system", ThemePreference::System),
    ("light", ThemePreference::Light),
    ("dark", ThemePreference::Dark),
];

/// Without a choice, it is the one of the system.
pub fn theme(list: &List) -> ThemePreference {
    let mut name = String::new();
    let read = |path: &Path| fs::File::open(path)?.take(16).read_to_string(&mut name);
    // Nothing depends on this file, so a damaged one is the same as no choice.
    let _ = list.beside(FILE).as_deref().map(read);
    let theme = THEMES.iter().find(|(one, _)| *one == name.trim());
    theme.map_or(ThemePreference::System, |(_, theme)| *theme)
}

pub fn save(list: &List, theme: ThemePreference) -> Result<(), String> {
    let Some(path) = list.beside(FILE) else { return Ok(()) };
    let name = THEMES.iter().find(|(_, one)| *one == theme).map_or("system", |(name, _)| name);
    lock(&path)
        .and_then(|_lock| write(&path, name.as_bytes()))
        .map_err(|error| format!("The app cannot save the theme: {error}."))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;
    use crate::test_dir::TestDir;

    #[test]
    fn a_damaged_theme_is_the_one_of_the_system() {
        let dir = TestDir::new("app-known-theme");
        let list = List::at(dir.join("app/databases.json"));
        assert_eq!(theme(&list), ThemePreference::System);
        for (name, one) in THEMES {
            save(&list, one).unwrap();
            assert_eq!(theme(&list), one, "{name}");
        }
        for bad in [&b"dark dark dark dark"[..], b"blue", b"\xff\xfe", b""] {
            fs::write(dir.join("app/theme.txt"), bad).unwrap();
            assert_eq!(theme(&list), ThemePreference::System, "{bad:?}");
        }
        assert!(list.read().unwrap().is_empty());
    }
}
