//! Names from the data: short and safe in each picture, table and file, and as the name of a file.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

/// The most characters of a name in a picture, a table or a file.
pub const MAX_NAME: usize = 200;
/// The characters at the end of a name that can become a number.
const FOR_NUMBER: usize = 12;

/// The most characters of a file name, without its end. A disk permits 255 bytes.
const MAX_FILE_NAME: usize = 60;
/// Windows opens a device for these names.
const DEVICES: [&str; 4] = ["con", "prn", "aux", "nul"];

/// Signs that nobody sees and that no name needs. Some of them change the direction of a text, so a
/// name can look like another one, or change the text near it.
pub(crate) fn is_dropped(c: char) -> bool {
    matches!(c, '\u{61c}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}')
        || matches!(c, '\u{2066}'..='\u{2069}' | '\u{feff}')
}

/// Signs that nobody sees. Some scripts and emoji need the ones that [`is_dropped`] does not have.
fn is_hidden(c: char) -> bool {
    is_dropped(c)
        || matches!(c, '\u{ad}' | '\u{34f}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}')
        || matches!(c, '\u{180b}'..='\u{180f}' | '\u{200c}' | '\u{200d}' | '\u{2060}'..='\u{206f}')
        || matches!(c, '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{ffa0}' | '\u{fff9}'..='\u{fffb}')
        || matches!(c, '\u{e0000}'..='\u{e0fff}')
}

/// What a person sees of a name. Two names with the same one look equal.
pub(crate) fn seen(name: &str) -> String {
    name.chars().filter(|c| !is_hidden(*c)).collect()
}

/// The name without invisible signs that no script needs, and with at most [`MAX_NAME`] characters. A
/// name that lost its end has `…` there.
pub fn short_name(name: &str) -> String {
    let short = cut(name.chars().filter(|c| !is_dropped(*c)), MAX_NAME);
    if !name.is_empty() && short.chars().all(is_hidden) { "Empty text".to_owned() } else { short }
}

fn cut(mut text: impl Iterator<Item = char>, most: usize) -> String {
    let mut short: String = text.by_ref().take(most).collect();
    if text.next().is_some() {
        short.pop();
        short.push('…');
    }
    short
}

/// Adds an end that a person must see, so a long name gives its place to it.
pub(crate) fn with_end(name: &str, end: &str) -> String {
    cut(name.chars(), MAX_NAME.saturating_sub(end.chars().count())) + end
}

/// Makes the names of one axis short. Different names that look equal then get a number, so that they
/// stay different for a person. A name with `false` is a text of this program and keeps its words.
pub(crate) fn shorten<'a>(names: impl Iterator<Item = (&'a mut String, bool)>) {
    let mut names: Vec<_> = names.collect();
    // What a person sees of each short name, with the first of its whole names.
    let mut wholes: HashMap<String, String> = HashMap::new();
    let mut equal: HashSet<String> = HashSet::new();
    for (name, _) in &mut names {
        let short = short_name(name);
        let whole = std::mem::replace(*name, short.clone());
        match wholes.entry(seen(&short)) {
            Entry::Vacant(place) => {
                place.insert(whole);
            }
            Entry::Occupied(first) if *first.get() != whole => {
                equal.insert(first.key().clone());
            }
            Entry::Occupied(_) => {}
        }
    }
    let mut taken: HashSet<String> = wholes.into_keys().collect();
    // Names with the same start count together, so no number is tried two times.
    let mut numbers: HashMap<String, usize> = HashMap::new();
    for (name, is_real) in names {
        let look = seen(name);
        if !is_real || !equal.contains(&look) {
            continue;
        }
        let start = look.chars().take(MAX_NAME - FOR_NUMBER).collect();
        let number = numbers.entry(start).or_default();
        loop {
            *number += 1;
            let label = with_end(name, &format!(" ({number})"));
            if taken.insert(seen(&label)) {
                *name = label;
                break;
            }
        }
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;

    fn shortened(names: &[&str]) -> Vec<String> {
        let mut names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
        shorten(names.iter_mut().map(|name| (name, true)));
        names
    }

    #[test]
    fn a_long_name_has_a_mark_at_its_end() {
        assert_eq!(short_name(&"é".repeat(MAX_NAME)), "é".repeat(MAX_NAME));
        let short = short_name(&"日".repeat(MAX_NAME + 1));
        assert_eq!(short.chars().count(), MAX_NAME);
        assert!(short.ends_with("日…"));
        assert_eq!(short_name("a\u{200e}b\u{200f}c\u{61c}d\u{202e}e\u{2066}"), "abcde");
        assert_eq!((short_name("").as_str(), short_name("\u{200e}").as_str()), ("", "Empty text"));
    }

    #[test]
    fn different_names_stay_different() {
        let long = "x".repeat(300);
        let names = shortened(&[&format!("{long}1"), &format!("{long}2"), "paid", "pa\u{200e}id"]);
        assert!(names[0].ends_with("x… (1)") && names[1].ends_with("x… (2)"), "{names:?}");
        assert_eq!(names[2..], ["paid (1)", "paid (2)"]);
        assert!(names.iter().all(|name| name.chars().count() <= MAX_NAME));
        // A number that a real name has already is not free, and equal names were equal before.
        assert_eq!(shortened(&["a", "\u{200e}a", "a (1)"]), ["a (2)", "a (3)", "a (1)"]);
        assert_eq!(shortened(&["a", "a"]), ["a", "a"]);
    }

    #[test]
    fn names_that_look_equal_stay_different() {
        assert_eq!(shortened(&["paid", "pa\u{200b}id\u{feff}"]), ["paid (1)", "paid (2)"]);
        // These signs stay in the text, because a script or an emoji can need them.
        for sign in ["\u{200c}", "\u{200d}", "\u{2060}", "\u{ad}", "\u{fe0f}"] {
            let names = shortened(&["paid", &format!("pa{sign}id"), "sent"]);
            assert_eq!(
                names,
                ["paid (1)".to_owned(), format!("pa{sign}id (2)"), "sent".to_owned()]
            );
            // A name can also look like one with a number.
            let names = shortened(&["a", &format!("{sign}a"), &format!("a{sign} (1)")]);
            assert_eq!(names[..2], ["a (2)".to_owned(), format!("{sign}a (3)")]);
        }
        let family = "\u{1f468}\u{200d}\u{1f469}";
        assert_eq!(shortened(&[family, "\u{1f468}"]), [family, "\u{1f468}"]);
        assert_eq!(short_name("\u{200d}\u{200c}"), "Empty text");
    }

    #[test]
    fn a_group_of_this_program_keeps_its_name() {
        let mut names = ["Emp\u{200e}ty".to_owned(), "Empty".to_owned()];
        shorten(names.iter_mut().zip([true, false]));
        assert_eq!(names, ["Empty (1)", "Empty"]);
    }
}
