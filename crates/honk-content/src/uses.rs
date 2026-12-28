//! Which block uses which file. [`USES`] always has one record for each block and each file in its
//! settings, and nothing else.
//!
//! Both fields are links. So the commit refuses to delete a file that a draft uses, whichever way the
//! delete came: this check of the engine sees all writes. The proof is short: each operation that changes
//! the values of a block, its type, or whether it is there calls a function of this module for it.
//!
//! A version of the site needs no such record, because it has its own copy of each file.

use std::collections::BTreeSet;

use honk_core::{ErrorCode, InputError, Result, Snapshot, Value, Writer};
use serde_json::{Map, Value as Json, json};

use crate::definition::{Kind, Setting};
use crate::draft::{Batch, known};
use crate::store::{BLOCKS, Block, FILES, Source, Types, USES, damaged, missing, number_of};
use crate::values;

/// Returns `true` when a setting can have a file. The blocks of other types need no look at [`USES`].
pub(crate) fn can_use_files(settings: &[Setting]) -> bool {
    settings.iter().any(|setting| {
        matches!(setting.kind, Kind::Media | Kind::File) || can_use_files(&setting.items)
    })
}

/// The files in the values of a block, also in private settings.
pub(crate) fn files_in(settings: &[Setting], values: &Map<String, Json>) -> BTreeSet<u64> {
    let mut files = BTreeSet::new();
    values::references(settings, values, &mut |kind, id| {
        if matches!(kind, Kind::Media | Kind::File) {
            files.insert(id);
        }
    });
    files
}

/// The records of a block: the file of each, and its own id.
fn uses_of(from: &mut impl Source, block: u64) -> Result<Vec<(u64, u64)>> {
    let mut uses = Vec::new();
    for id in from.ids(USES, "block", &Value::Int(block.cast_signed()))? {
        let values = from.record(USES, id)?.unwrap_or_default();
        let file = values.get(1).and_then(number_of);
        uses.push((file.ok_or_else(|| damaged("the use of a file"))?, id));
    }
    Ok(uses)
}

/// The files that a block uses.
pub(crate) fn files_of(from: &mut impl Source, block: u64) -> Result<Vec<u64>> {
    Ok(uses_of(from, block)?.into_iter().map(|(file, _)| file).collect())
}

/// Saves the files of a block, and returns `true` when something changed. A new block has none before.
pub(crate) fn save(
    writer: &mut Writer<'_>,
    block: u64,
    files: &BTreeSet<u64>,
    is_new: bool,
) -> Result<bool> {
    let old = if is_new { Vec::new() } else { uses_of(writer, block)? };
    let mut new = files.clone();
    // A record of a file that is not in the list any more, or that is there twice.
    let gone: Vec<u64> =
        old.into_iter().filter(|(file, _)| !new.remove(file)).map(|(_, id)| id).collect();
    if gone.is_empty() && new.is_empty() {
        return Ok(false);
    }
    let new: Vec<u64> = new.into_iter().collect();
    writer.change_content_uses(block, &gone, &new)?;
    Ok(true)
}

/// Fails for a file that is not there. Only a client that can read the files learns this.
pub(crate) fn check_file(from: &mut impl Source, id: u64) -> Result<()> {
    from.check_read(FILES)?;
    match from.record(FILES, id)? {
        Some(_) => Ok(()),
        None => Err(missing(format!("{FILES} has no record {id}")).into()),
    }
}

impl Batch {
    /// Saves the files of all blocks of a type after its change. Each of them must be there: a value
    /// that was a number before can be the id of a file now.
    pub(crate) fn save_uses(
        &mut self,
        writer: &mut Writer<'_>,
        settings: &[Setting],
        blocks: &[u64],
    ) -> Result<()> {
        for id in blocks {
            let block = Block::get(writer, *id)?;
            let files = files_in(settings, &known(settings, &block.settings));
            for file in &files {
                check_file(writer, *file)
                    .map_err(|error| crate::public::in_place(error, &format!("block {id}")))?;
            }
            save(writer, *id, &files, false)?;
        }
        Ok(())
    }
}

/// Makes [`USES`] for the content of an earlier version, or repairs it. A second run changes nothing.
///
/// That version could delete a file in use. Its record comes back without a file, so no draft changes, and
/// a publish still names it. The answer has these ids.
pub fn upgrade(writer: &mut Writer<'_>) -> Result<Json> {
    if !writer.catalog().has_content() {
        return Err(no_content().into());
    }
    writer.check_content_owner()?;
    if !writer.content_has(USES) {
        crate::store::create_uses(writer)?;
    }
    let mut types = Types::default();
    let (mut changed, mut lost) = (0, BTreeSet::new());
    for id in writer.all(BLOCKS)? {
        writer.look()?;
        let block = Block::get(writer, id)?;
        let kind = types.get(writer, block.kind)?.block;
        let settings = &kind.definition.settings;
        let files = files_in(settings, &known(settings, &block.settings));
        for file in &files {
            if writer.record(FILES, *file)?.is_none() {
                let values = [Value::Null, Value::Null, Value::Null];
                writer.write_content(FILES, |w| w.insert(FILES, Some(*file), &values))?;
                lost.insert(*file);
            }
        }
        changed += usize::from(save(writer, id, &files, false)?);
    }
    Ok(json!({ "blocks": changed, "media_without_file": lost }))
}

/// Compares the records of all blocks with their values, for `honk check`. Returns how many there are.
pub(crate) fn check_block(
    from: &mut &Snapshot,
    settings: &[Setting],
    block: &Block,
) -> Result<usize> {
    let files = files_in(settings, &known(settings, &block.settings));
    let mut uses = files_of(from, block.id)?;
    uses.sort_unstable();
    if !uses.iter().eq(&files) {
        let error = damaged(&format!("the files that block {} uses", block.id));
        return Err(error.hint("repair it with honk content upgrade").into());
    }
    Ok(uses.len())
}

pub(crate) fn no_content() -> InputError {
    InputError::new("the database has no website content").code(ErrorCode::NoContent)
}
