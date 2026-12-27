//! Reads of what is published: the versions and their pages.

use honk_core::{Result, Snapshot, cut};
use serde_json::{Map, Value as Json, json};

use crate::definition::wrong;
use crate::path::address;
use crate::render::Site;
use crate::store::{PUBLIC_FILES, Source, VERSIONS, missing};
use crate::version::{Entry, PublicTypes, Version, id_of, live};

pub(crate) fn find_version(from: &mut impl Source, id: Option<u64>) -> Result<Version> {
    match id {
        Some(id) => Version::get(from, id),
        None => {
            let id = live(from)?;
            Version::get(from, id.ok_or_else(|| missing("nothing is published yet"))?)
        }
    }
}

pub(crate) fn line_of(version: &Version, live: Option<u64>) -> Json {
    let mut line = json!({ "version": version.id, "created": version.created, "by": version.by,
        "sha256": version.sha256, "count": version.documents.len() });
    if let Some(label) = &version.label {
        line["label"] = label.as_str().into();
    }
    if live == Some(version.id) {
        line["live"] = true.into();
    }
    line
}

pub(crate) fn versions(from: &mut impl Source, before: Option<u64>) -> Result<Json> {
    /// The most versions of an answer. Each has the list of all its documents.
    const MAX_VERSIONS: usize = 20;
    let live = live(from)?;
    let mut ids = from.all(VERSIONS)?;
    ids.retain(|id| before.is_none_or(|before| *id < before));
    let mut lines = Vec::new();
    for id in ids.iter().rev().take(MAX_VERSIONS) {
        lines.push(line_of(&Version::get(from, *id)?, live));
    }
    let mut out = json!({ "live": live, "versions": lines });
    if ids.len() > MAX_VERSIONS {
        out["next"] = json!({ "before": ids[ids.len() - MAX_VERSIONS] });
    }
    Ok(out)
}

/// `place` is a path, and whether it is the only one. Otherwise the pages come after it.
pub(crate) fn pages(
    snapshot: &Snapshot,
    version: &Version,
    place: Option<(&str, bool)>,
    origin: Option<&str>,
    room: usize,
) -> Result<Json> {
    if let Some(origin) = origin {
        check_origin(origin)?;
    }
    let mut from = snapshot;
    let paths = version.documents.iter().map(|entry| (entry.id, entry.path.clone())).collect();
    let entries: Vec<&Entry> = match place {
        Some((path, true)) => {
            let entry = version.documents.iter().find(|entry| entry.path == path);
            vec![entry.ok_or_else(|| missing(format!("this version has no '{}'", cut(path))))?]
        }
        Some((after, false)) => {
            version.documents.iter().filter(|entry| entry.path.as_str() > after).collect()
        }
        None => version.documents.iter().collect(),
    };
    let mut types = PublicTypes::default();
    let mut out = json!({ "version": version.id, "sha256": version.sha256, "count": version.documents.len() });
    let mut left = room.saturating_sub(out.to_string().len() + 500);
    let mut list: Vec<Json> = Vec::new();
    for entry in &entries {
        let documents = types.with_shown(snapshot, &version.documents, entry.id)?;
        let main = &documents[&entry.id];
        let site = Site { documents: &documents, paths: &paths, origin };
        let mut media = Map::new();
        // Also the pictures of the documents that the page shows.
        for picture in documents.values().flat_map(|document| document.media().values()) {
            let id = id_of(&mut from, PUBLIC_FILES, &picture.sha256)?;
            media.insert(
                picture.file(),
                json!({ "collection": PUBLIC_FILES, "id": id, "field": "file" }),
            );
        }
        let mut page = json!({
            "document": entry.id, "path": entry.path, "address": address(&entry.path),
            "sha256": entry.sha256, "blocks": main.blocks(), "media": main.media(), "files": media,
        });
        if main.root().definition.head.is_some() {
            page["html"] = site.page(entry.id)?.html.into();
        }
        let size = page.to_string().len() + 1;
        if size > left {
            if let Some(last) = list.last() {
                out["next"] = json!({ "after": last["path"] });
                break;
            }
            // The error of the caller says how large it is.
            left = size;
        }
        left -= size;
        list.push(page);
    }
    out["pages"] = list.into();
    Ok(out)
}

/// The page writes it into its head, before the path.
fn check_origin(origin: &str) -> Result<()> {
    let host = origin.strip_prefix("https://").or_else(|| origin.strip_prefix("http://"));
    let is_host = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':');
    if host.is_some_and(|host| !host.is_empty() && host.len() <= 260 && host.chars().all(is_host)) {
        return Ok(());
    }
    let error = format!("'{}' is not the address of a site", cut(origin));
    Err(wrong(error).hint("write it as https://example.com, without a / at the end").into())
}
