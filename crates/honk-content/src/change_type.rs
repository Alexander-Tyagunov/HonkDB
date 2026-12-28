//! The change of a type. Blocks of drafts use the new definition at once, so all of them must fit it.

use std::collections::HashMap;

use honk_core::{InputError, Result, Value, Writer};
use serde_json::{Value as Json, json};

use crate::definition::{BlockType, MAX_DEFINITION, wrong};
use crate::draft::{Batch, changed, known, to_text};
use crate::operation::{DeleteType, SetType};
use crate::place::check_slot;
use crate::public::in_place;
use crate::shared::expand;
use crate::store::{BLOCKS, Block, Source, StoredType, TYPES};
use crate::uses::can_use_files;
use crate::values;

/// The most problems that an error lists.
const MAX_SHOWN: usize = 5;

/// The text of a definition and its hash. The order of the parts is always the same, so the same definition
/// has the same hash.
fn hash(block: &BlockType) -> Result<(String, String)> {
    let text = to_text(&block.definition)?;
    let sha256 = honk_core::sha256_text(text.as_bytes());
    Ok((text, sha256))
}

impl Batch {
    pub(crate) fn set_type(&mut self, writer: &mut Writer<'_>, new: &SetType) -> Result<Json> {
        let mut definition = BlockType::read(&new.name, &new.definition)?;
        expand(writer, &mut definition).map_err(|error| in_place(error, "use"))?;
        let block = BlockType::of(&new.name, definition)?;
        let old = self.types.find(writer, &new.name)?;
        if let Some(old) = &old {
            let is_same = old.sha256 == hash(&block)?.1;
            if !is_same && new.expected.as_ref() != Some(&old.sha256) {
                let error = format!("the type '{}' is another one than you read", new.name);
                let hint = "read the type, and send its sha256 in expected";
                return Err(changed(&error).hint(hint).into());
            }
        } else if new.expected.is_some() {
            return Err(changed(&format!("there is no type '{}' any more", new.name)).into());
        }
        self.save_type(writer, old.as_ref(), &block)
    }

    /// Saves a checked type in the place of the old one. All blocks of the type must fit it.
    pub(crate) fn save_type(
        &mut self,
        writer: &mut Writer<'_>,
        old: Option<&StoredType>,
        block: &BlockType,
    ) -> Result<Json> {
        let (text, sha256) = hash(block)?;
        let answer = |is_changed: bool| json!({ "type": block.name, "sha256": sha256, "changed": is_changed });
        if old.is_some_and(|old| old.sha256 == sha256) {
            return Ok(answer(false));
        }
        if text.len() > MAX_DEFINITION {
            let error =
                format!("the type '{}' has more than {} KB", block.name, MAX_DEFINITION >> 10);
            return Err(wrong(error).into());
        }
        let values = [
            Value::Str(block.name.as_str().into()),
            Value::Str(sha256.as_str().into()),
            Value::Json(text.into()),
        ];
        let Some(old) = old else {
            writer.write_content(TYPES, |w| w.insert(TYPES, None, &values))?;
            return Ok(answer(true));
        };
        self.check_uses(writer, old, block)?;
        let changes: Vec<_> = values.into_iter().enumerate().skip(1).collect();
        writer.write_content(TYPES, |w| w.update(TYPES, old.id, &changes))?;
        self.types.forget(old.id);
        let (before, settings) = (&old.block.definition.settings, &block.definition.settings);
        // With the same settings, each block has the same files as before.
        if before != settings && (can_use_files(before) || can_use_files(settings)) {
            let ids = writer.ids(BLOCKS, "type", &Value::Int(old.id.cast_signed()))?;
            self.save_uses(writer, settings, &ids)?;
        }
        Ok(answer(true))
    }

    /// Checks that all blocks of a type fit its new definition. A value of a removed setting stays in
    /// the draft until the next change of its block, and no publish shows it.
    fn check_uses(
        &mut self,
        writer: &mut Writer<'_>,
        old: &StoredType,
        new: &BlockType,
    ) -> Result<()> {
        let ids = writer.ids(BLOCKS, "type", &Value::Int(old.id.cast_signed()))?;
        let (mut count, mut problems) = (0, Vec::new());
        for id in ids {
            let block = Block::get(writer, id)?;
            if let Err(error) = self.check_use(writer, &block, new)? {
                count += 1;
                if problems.len() < MAX_SHOWN {
                    problems.push(format!("block {id}: {}", error.message));
                }
            }
        }
        if count == 0 {
            return Ok(());
        }
        let error = format!("{count} blocks do not fit the new type: {}", problems.join("; "));
        let hint = "change these blocks first. A new setting needs a default, or no 'required'";
        Err(wrong(error).hint(hint).into())
    }

    fn check_use(
        &mut self,
        writer: &mut Writer<'_>,
        block: &Block,
        new: &BlockType,
    ) -> Result<std::result::Result<(), InputError>> {
        let settings = &new.definition.settings;
        if let Err(error) =
            values::check(settings, &known(settings, &block.settings), &mut |_, _| Ok(()))
        {
            return Ok(Err(error));
        }
        if block.parent.is_none() != new.definition.document {
            return Ok(Err(wrong("\"document\" says if it can be the first block of a document")));
        }
        let mut counts: HashMap<String, usize> = HashMap::new();
        for child in block.children(writer)? {
            let kind = self.types.get(writer, child.kind)?;
            let slot = child.slot.as_deref().unwrap_or_default();
            let count = counts.entry(slot.to_owned()).or_default();
            *count += 1;
            if let Err(error) = check_slot(new, slot, &kind.block, *count) {
                return Ok(Err(error));
            }
        }
        Ok(Ok(()))
    }

    pub(crate) fn delete_type(
        &mut self,
        writer: &mut Writer<'_>,
        old: &DeleteType,
    ) -> Result<Json> {
        let stored = self.types.named(writer, &old.name)?;
        if stored.sha256 != old.expected {
            let error = format!("the type '{}' is another one than you read", old.name);
            return Err(changed(&error).into());
        }
        let count = writer.ids(BLOCKS, "type", &Value::Int(stored.id.cast_signed()))?.len();
        if count > 0 {
            let error = format!("{count} blocks have the type '{}'", old.name);
            return Err(InputError::new(error).hint("delete these blocks first").into());
        }
        writer.write_content(TYPES, |w| w.delete(TYPES, stored.id))?;
        self.types.forget(stored.id);
        Ok(json!({ "type": old.name }))
    }
}
