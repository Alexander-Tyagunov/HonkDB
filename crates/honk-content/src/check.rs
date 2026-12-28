//! Looks at all content for `honk check`. A damaged tree gives an error and never an endless loop.

use std::collections::{HashMap, HashSet};

use honk_core::{Result, Snapshot, sha256_text};

use crate::cost::{MAX_BLOCKS, memory_of};
use crate::path::check_path;
use crate::place::{check_root, check_slot};
use crate::render::Document;
use crate::store::{
    BLOCKS, Block, DOCUMENTS, Draft, MAX_LEVELS, PUBLIC_FILES, PUBLISHED, Source, TYPES, Types,
    USES, VERSIONS, damaged, text_of,
};
use crate::uses::check_block;
use crate::version::{Facts, PublicTypes, Version, facts, live};

/// What the check found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// The number of documents, without the deleted ones.
    pub documents: usize,
    /// The number of blocks of the drafts.
    pub blocks: usize,
    /// The number of versions.
    pub versions: usize,
}

/// Checks the types, the trees of all drafts, and all that each version needs.
pub fn check(snapshot: &Snapshot) -> Result<Report> {
    let mut report = Report::default();
    if !snapshot.catalog().has_content() {
        return Ok(report);
    }
    let mut from = snapshot;
    let from = &mut from;
    // Content of 0.3.0 before its upgrade has no list of the files.
    let has_uses = from.catalog().collection(USES).is_ok();
    let mut uses = 0;
    let mut types = Types::default();
    for id in from.all(TYPES)? {
        types.get(from, id)?;
    }
    for id in from.all(DOCUMENTS)? {
        let draft = Draft::find(from, id)?.ok_or_else(|| damaged("a document is missing"))?;
        let Some(path) = &draft.path else { continue };
        check_path(path)?;
        report.documents += 1;
        for block in check_tree(&mut types, from, &draft)? {
            report.blocks += 1;
            if has_uses {
                let kind = types.get(from, block.kind)?.block;
                uses += check_block(from, &kind.definition.settings, &block)?;
            }
        }
    }
    let all = from.all(BLOCKS)?.len();
    if all != report.blocks {
        let error = format!("{} blocks have no document", all.abs_diff(report.blocks));
        return Err(damaged(&error).into());
    }
    if has_uses && from.all(USES)?.len() != uses {
        return Err(damaged("a file has a use without a block").into());
    }
    let now = live(from)?;
    let mut done = HashSet::new();
    let mut public = PublicTypes::default();
    for id in from.all(VERSIONS)? {
        report.versions += 1;
        let version = Version::get(from, id)?;
        for entry in &version.documents {
            if done.insert(entry.sha256.clone()) {
                let document = public.document(from, &entry.sha256)?;
                let known = facts(from, &entry.sha256)?;
                if known != Facts::of(&document, &known.types, &|| Ok(()))? {
                    return Err(damaged("the facts of a published document").into());
                }
                check_files(from, &document)?;
            }
        }
    }
    if now.is_some_and(|now| Version::get(from, now).is_err()) {
        return Err(damaged("the live version is missing").into());
    }
    for id in from.all(PUBLISHED)? {
        let values = from.record(PUBLISHED, id)?.unwrap_or_default();
        let (Some(sha256), Some(honk_core::Value::Json(text))) =
            (values.first().and_then(text_of), values.get(1))
        else {
            return Err(damaged("a published document").into());
        };
        if sha256_text(text.as_bytes()) != sha256 {
            return Err(damaged("a published document has another SHA-256").into());
        }
    }
    Ok(report)
}

fn check_tree(types: &mut Types, from: &mut impl Source, draft: &Draft) -> Result<Vec<Block>> {
    let blocks = draft.blocks(from)?;
    if blocks.len() > MAX_BLOCKS {
        return Err(damaged("a document has too many blocks").into());
    }
    if blocks.iter().map(|block| memory_of(&block.settings)).sum::<usize>() != draft.size {
        return Err(damaged(&format!("the size of document {}", draft.id)).into());
    }
    let mut known: HashMap<u64, (usize, u64)> = HashMap::with_capacity(blocks.len());
    let mut slots: HashMap<(u64, String), (usize, i64)> = HashMap::new();
    for block in &blocks {
        let wrong = || damaged(&format!("the place of block {}", block.id));
        let kind = types.get(from, block.kind)?.block;
        if block.revision > draft.revision {
            return Err(damaged(&format!("the revision of block {}", block.id)).into());
        }
        let level = match (block.parent, &block.slot) {
            (None, None) => {
                check_root(&kind)?;
                1
            }
            (Some(parent), Some(slot)) => {
                let (level, outer) = *known.get(&parent).ok_or_else(wrong)?;
                let place = slots.entry((parent, slot.clone())).or_insert((0, i64::MIN));
                if place.0 > 0 && place.1 >= block.rank {
                    return Err(wrong().into());
                }
                *place = (place.0 + 1, block.rank);
                check_slot(&types.get(from, outer)?.block, slot, &kind, place.0)?;
                level + 1
            }
            _ => return Err(wrong().into()),
        };
        if level > MAX_LEVELS {
            return Err(damaged("the blocks have too many levels").into());
        }
        known.insert(block.id, (level, block.kind));
        crate::values::check(
            &kind.definition.settings,
            &crate::draft::known(&kind.definition.settings, &block.settings),
            &mut |_, _| Ok(()),
        )
        .map_err(|error| error.context(format_args!("block {}", block.id)))?;
    }
    Ok(blocks)
}

fn check_files(from: &mut impl Source, document: &Document) -> Result<()> {
    for picture in document.media().values() {
        let sha256 = honk_core::Value::Str(picture.sha256.as_str().into());
        if from.ids(PUBLIC_FILES, "sha256", &sha256)?.is_empty() {
            return Err(damaged("a published picture is missing").into());
        }
    }
    Ok(())
}
