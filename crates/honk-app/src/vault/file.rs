//! A file that only this user can read, for a Linux without a Secret Service. Its content has no encryption, like
//! `.pgpass` of PostgreSQL.

use std::collections::BTreeMap;
use std::path::Path;

use zeroize::Zeroizing;

use crate::known::{lock, read_text, write};

type All = BTreeMap<String, Zeroizing<String>>;

fn all(path: &Path) -> Result<All, String> {
    let Some(text) = read_text(path)? else { return Ok(All::new()) };
    let text = Zeroizing::new(text);
    let wrong = |error| format!("{} is damaged, {error}", path.display());
    let all: BTreeMap<String, String> = serde_json::from_str(&text).map_err(wrong)?;
    Ok(all.into_iter().map(|(id, text)| (id, Zeroizing::new(text))).collect())
}

pub fn read(path: &Path, id: &str) -> Result<Option<Zeroizing<String>>, String> {
    Ok(all(path)?.remove(id))
}

pub fn save(path: &Path, id: &str, text: &str) -> Result<(), String> {
    change(path, |all| {
        all.insert(id.to_owned(), Zeroizing::new(text.to_owned()));
        true
    })
}

pub fn remove(path: &Path, id: &str) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }
    change(path, |all| all.remove(id).is_some())
}

/// `change` says if there is something to write.
fn change(path: &Path, change: impl FnOnce(&mut All) -> bool) -> Result<(), String> {
    // From the read to the rename, no other window can change the file.
    let _lock = lock(path)?;
    let mut all = all(path)?;
    if !change(&mut all) {
        return Ok(());
    }
    let all: BTreeMap<_, _> = all.iter().map(|(id, text)| (id, text.as_str())).collect();
    let text = serde_json::to_vec_pretty(&all).map(Zeroizing::new);
    write(path, &text.map_err(|error| error.to_string())?)
}
