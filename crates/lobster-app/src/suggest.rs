//! Suggestions for the word at the cursor of the query editor.

use lobster_core::{Catalog, Collection, ID, Type};

const STAGES: [&str; 7] = ["where", "select", "sort", "group", "agg", "take", "skip"];
const WORDS: [&str; 27] = [
    "and",
    "or",
    "not",
    "in",
    "contains",
    "starts_with",
    "matches",
    "null",
    "today()",
    "now()",
    "count()",
    "sum(",
    "avg(",
    "min(",
    "max(",
    "month(",
    "week(",
    "quarter(",
    "year(",
    "add_months(",
    "workdays(",
    "lower(",
    "round(",
    "upper(",
    "weekday(",
    "date(",
    "has(",
];
/// What can come directly after the collection.
const EARLIER: [&str; 3] = ["as of today()", "as of \"", "as of change "];
const LIMIT: usize = 9;

/// The start of the last word of `text`. A path such as `customer.name` is one word.
pub fn word_start(text: &str) -> usize {
    let is_outside = |c: char| !c.is_alphanumeric() && c != '_' && c != '.';
    text.char_indices().rfind(|(_, c)| is_outside(*c)).map_or(0, |(at, c)| at + c.len_utf8())
}

/// Words that can replace the last word of `text`.
pub fn suggest(text: &str, catalog: &Catalog) -> Vec<String> {
    let (before, word) = text.split_at(word_start(text));
    let before = before.trim_end();
    if is_in_quotes(before) {
        return Vec::new();
    }
    let all: Vec<String> = if before.is_empty() {
        catalog.collections.iter().map(|c| c.name.clone()).collect()
    } else if before.ends_with('|') {
        STAGES.map(String::from).to_vec()
    } else if !before.contains('|') {
        EARLIER.map(String::from).to_vec()
    } else {
        // The first part can have a time: `orders as of today() - 7`.
        let name = before.split(['|', ' ']).next().unwrap_or_default();
        let Ok(source) = catalog.collection(name) else { return Vec::new() };
        let (path, _) = word.rsplit_once('.').unwrap_or_default();
        let Some(collection) = follow(catalog, source, path) else { return Vec::new() };
        let prefix = if path.is_empty() { String::new() } else { format!("{path}.") };
        let fields = collection.fields.iter().map(|f| f.name.as_str());
        let is_own = path.is_empty();
        let computed = collection.computed.iter().filter(|_| is_own).map(|f| f.name.as_str());
        let fields = fields.chain(computed).chain([ID]);
        let mut all: Vec<String> = fields.map(|field| format!("{prefix}{field}")).collect();
        if path.is_empty() && !word.is_empty() {
            all.extend(WORDS.map(String::from));
        }
        all
    };
    let start = word.to_lowercase();
    let fits = |s: &String| s.len() > word.len() && s.to_lowercase().starts_with(&start);
    all.into_iter().filter(fits).take(LIMIT).collect()
}

/// Follows a path of links, for example `order.customer`.
fn follow<'c>(catalog: &'c Catalog, from: &'c Collection, path: &str) -> Option<&'c Collection> {
    path.split('.').filter(|step| !step.is_empty()).try_fold(from, |at, step| {
        match &at.fields.iter().find(|f| f.name == step)?.ty {
            Type::Link(target) => catalog.collection(target).ok(),
            _ => None,
        }
    })
}

fn is_in_quotes(text: &str) -> bool {
    let mut open = None;
    for c in text.chars() {
        match open {
            None if c == '"' || c == '\'' => open = Some(c),
            Some(quote) if c == quote => open = None,
            _ => {}
        }
    }
    open.is_some()
}
