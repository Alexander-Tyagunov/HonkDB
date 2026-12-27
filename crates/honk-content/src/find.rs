//! The search in all drafts.

use honk_core::{QueryOptions, Result, Snapshot, Value};
use serde_json::{Value as Json, json};

use crate::definition::wrong;
use crate::read::{Ask, first_words, number, way};
use crate::store::{BLOCKS, Block, Draft, Types};

/// The most words of one search.
const MAX_SEARCH: usize = 10;

pub(crate) fn find(
    types: &mut Types,
    snapshot: &Snapshot,
    ask: &Ask,
    options: &QueryOptions,
) -> Result<Json> {
    /// The most blocks of an answer.
    const MAX_FOUND: usize = 20;
    let Ask::Find { words, kind, document, after } = ask else {
        return Err(wrong("this is no search").into());
    };
    let mut from = snapshot;
    let mut options = options.clone();
    let mut text = format!("{BLOCKS} | where id > $after");
    options.params.set("after", Value::Int(after.unwrap_or(0).cast_signed()));
    if let Some(document) = document {
        text.push_str(" and document = $document");
        options.params.set("document", Value::Int(document.cast_signed()));
    }
    if let Some(kind) = kind {
        text.push_str(" and type = $type");
        let kind = types.named(&mut from, kind)?;
        options.params.set("type", Value::Int(kind.id.cast_signed()));
    }
    let words: Vec<_> = words.split_whitespace().collect();
    if words.len() > MAX_SEARCH {
        return Err(wrong(format!("a search has at most {MAX_SEARCH} words")).into());
    }
    for (i, word) in words.iter().enumerate() {
        text.push_str(&format!(" and lower(text) contains $w{i}"));
        options.params.set(format!("w{i}"), Value::Str(word.to_lowercase().into()));
    }
    text.push_str(&format!(" | sort id | select id | take {}", MAX_FOUND + 1));
    let found = snapshot.query(&text, &options)?;
    let mut lines = Vec::new();
    let ids: Vec<u64> = found.rows.iter().filter_map(|row| number(&row[0])).collect();
    for id in ids.iter().take(MAX_FOUND) {
        let block = Block::get(&mut from, *id)?;
        let draft = Draft::get(&mut from, block.document)?;
        let kind = types.get(&mut from, block.kind)?.block;
        let mut text = String::new();
        crate::values::words(&kind.definition.settings, &block.settings, &mut text);
        lines.push(json!({
            "block": id, "type": kind.name, "document": draft.id, "path": draft.path,
            "revision": draft.revision, "inside": way(types, &mut from, &block)?,
            "text": around(&text, words.first().copied()),
        }));
    }
    let mut out = json!({ "blocks": lines });
    if ids.len() > MAX_FOUND {
        out["next"] = json!({ "after": ids[MAX_FOUND - 1] });
    }
    Ok(out)
}

/// The words around the first place of a word.
fn around(text: &str, word: Option<&str>) -> Option<String> {
    let word = word.unwrap_or_default().to_lowercase();
    let all: Vec<&str> = text.split_whitespace().collect();
    let at = all.iter().position(|other| other.to_lowercase().contains(&word)).unwrap_or(0);
    first_words(&all[at.saturating_sub(3)..].iter().take(20).copied().collect::<Vec<_>>().join(" "))
}
