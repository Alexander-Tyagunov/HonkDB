//! The change of a type. Blocks of drafts use the new definition at once, so all of them must fit it.

use std::collections::HashMap;

use honk_core::{InputError, Result, Value, Writer};
use serde_json::{Value as Json, json};

use crate::definition::{BlockType, wrong};
use crate::draft::{Batch, changed, known, to_text};
use crate::operation::{DeleteType, SetType};
use crate::place::check_slot;
use crate::store::{BLOCKS, Block, Source, StoredType, TYPES};
use crate::uses::can_use_files;
use crate::values;

/// The most problems that an error lists.
const MAX_SHOWN: usize = 5;

impl Batch {
    pub(crate) fn set_type(&mut self, writer: &mut Writer<'_>, new: &SetType) -> Result<Json> {
        let block = BlockType::new(&new.name, &new.definition)?;
        // This order of the parts is always the same, so the same definition has the same hash.
        let text = to_text(&block.definition)?;
        let sha256 = honk_core::sha256_text(text.as_bytes());
        let answer =
            |is_changed: bool| json!({ "type": new.name, "sha256": sha256, "changed": is_changed });
        let old = self.types.find(writer, &new.name)?;
        if let Some(old) = &old {
            if old.sha256 == sha256 {
                return Ok(answer(false));
            }
            if new.expected.as_ref() != Some(&old.sha256) {
                let error = format!("the type '{}' is another one than you read", new.name);
                let hint = "read the type, and send its sha256 in expected";
                return Err(changed(&error).hint(hint).into());
            }
            self.check_uses(writer, old, &block)?;
        } else if new.expected.is_some() {
            return Err(changed(&format!("there is no type '{}' any more", new.name)).into());
        }
        let values = [
            Value::Str(new.name.as_str().into()),
            Value::Str(sha256.as_str().into()),
            Value::Json(text.into()),
        ];
        writer.write_content(TYPES, |w| match &old {
            Some(old) => {
                let changes: Vec<_> = values.into_iter().enumerate().skip(1).collect();
                w.update(TYPES, old.id, &changes)
            }
            None => w.insert(TYPES, None, &values).map(drop),
        })?;
        if let Some(old) = &old {
            self.types.forget(old.id);
            let (before, settings) = (&old.block.definition.settings, &block.definition.settings);
            // With the same settings, each block has the same files as before.
            if before != settings && (can_use_files(before) || can_use_files(settings)) {
                let ids = writer.ids(BLOCKS, "type", &Value::Int(old.id.cast_signed()))?;
                self.save_uses(writer, settings, &ids)?;
            }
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
