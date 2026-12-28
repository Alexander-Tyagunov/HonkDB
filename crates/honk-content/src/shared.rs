//! Shared settings: settings with a name that many types use, such as the ones for spacing.
//!
//! A type names them in `use`, and HonkDB puts them at the end of its own settings, each with the name of
//! its set in `from`. So the definition of a type is always complete: a block, a page and a version need
//! no other part, and a version never changes when somebody changes a set later.
//!
//! **One rule:** the settings of a type with `from` are exactly the ones of the sets in its `use`, in this
//! order. [`expand`] makes them so, whatever was there before. [`Batch::set_type`] calls it for the one
//! type, and [`Batch::set_settings`] for each type that uses the set. A set in use cannot go away. No
//! other operation changes a type or a set, so the rule always holds.

use std::collections::HashMap;

use honk_core::{ErrorCode, InputError, Result, Value, Writer, cut};
use serde::Deserialize;
use serde_json::{Value as Json, json};

use crate::definition::{BlockType, Definition, Setting, check_name, check_shared, wrong};
use crate::draft::{Batch, changed, to_text};
use crate::operation::{DeleteSettings, SetSettings};
use crate::store::{SETTINGS, Source, StoredType, TYPES, Types, damaged, json_of, text_of};

/// The most names in an error.
const MAX_SHOWN: usize = 5;

/// Shared settings as they are saved.
#[derive(Debug)]
pub(crate) struct Shared {
    pub id: u64,
    pub name: String,
    pub sha256: String,
    pub settings: Vec<Setting>,
}

impl Shared {
    fn get(from: &mut impl Source, id: u64) -> Result<Self> {
        let values = from.record(SETTINGS, id)?.unwrap_or_default();
        let read = || {
            let settings = Vec::<Setting>::deserialize(json_of(values.get(2)?)?).ok()?;
            let (name, sha256) = (text_of(values.first()?)?, text_of(values.get(1)?)?);
            Some(Self { id, name, sha256, settings })
        };
        Ok(read().ok_or_else(|| damaged("shared settings"))?)
    }

    fn find(from: &mut impl Source, name: &str) -> Result<Option<Self>> {
        let ids = from.ids(SETTINGS, "name", &Value::Str(name.into()))?;
        ids.first().map(|id| Self::get(from, *id)).transpose()
    }

    fn named(from: &mut impl Source, name: &str) -> Result<Self> {
        let found = Self::find(from, name)?;
        Ok(found.ok_or_else(|| {
            InputError::new(format!("there are no shared settings '{}'", cut(name)))
                .code(ErrorCode::UnknownName)
                .hint("make them with set_settings")
        })?)
    }
}

/// Puts the shared settings at the end of the own ones. A client can send a definition back as it read it,
/// so the ones that are there already go away first.
pub(crate) fn expand(from: &mut impl Source, definition: &mut Definition) -> Result<()> {
    let Definition { uses, settings, .. } = definition;
    if let Some(from) = settings
        .iter()
        .filter_map(|setting| setting.from.as_ref())
        .find(|from| !uses.contains(from))
    {
        let error = format!("a setting is from '{}', which is not in 'use'", cut(from));
        return Err(wrong(error).hint("leave 'from' out: HonkDB writes it").into());
    }
    settings.retain(|setting| setting.from.is_none());
    if !uses.is_empty() {
        from.check_read(SETTINGS)?;
    }
    for name in uses {
        for setting in Shared::named(from, name)?.settings {
            settings.push(Setting { from: Some(name.clone()), ..setting });
        }
    }
    Ok(())
}

/// The types that use shared settings, in the order of their ids.
fn users(types: &mut Types, from: &mut impl Source, name: &str) -> Result<Vec<StoredType>> {
    let mut users = Vec::new();
    for id in from.all(TYPES)? {
        from.look()?;
        let stored = types.get(from, id)?;
        if stored.block.definition.uses.iter().any(|used| used == name) {
            users.push(stored);
        }
    }
    Ok(users)
}

impl Batch {
    /// Saves shared settings, and changes all types that use them. Each of these types has the same check
    /// of its blocks as with [`Batch::set_type`].
    pub(crate) fn set_settings(
        &mut self,
        writer: &mut Writer<'_>,
        new: &SetSettings,
    ) -> Result<Json> {
        check_name("shared settings", &new.name)?;
        check_shared(&new.settings)
            .map_err(|error| error.context(format_args!("settings '{}'", new.name)))?;
        let text = to_text(&new.settings)?;
        let sha256 = honk_core::sha256_text(text.as_bytes());
        let old = Shared::find(writer, &new.name)?;
        if let Some(old) = &old {
            if old.sha256 == sha256 {
                return Ok(json!({ "settings": new.name, "sha256": sha256, "changed": false }));
            }
            if new.expected.as_ref() != Some(&old.sha256) {
                let error = format!("the settings '{}' are other ones than you read", new.name);
                let hint = "read them, and send their sha256 in expected";
                return Err(changed(&error).hint(hint).into());
            }
        } else if new.expected.is_some() {
            return Err(changed(&format!("there are no settings '{}' any more", new.name)).into());
        }
        let values = [
            Value::Str(new.name.as_str().into()),
            Value::Str(sha256.as_str().into()),
            Value::Json(text.into()),
        ];
        writer.write_content(SETTINGS, |w| match &old {
            Some(old) => {
                let changes: Vec<_> = values.into_iter().enumerate().skip(1).collect();
                w.update(SETTINGS, old.id, &changes)
            }
            None => w.insert(SETTINGS, None, &values).map(drop),
        })?;
        let mut types = Vec::new();
        for stored in users(&mut self.types, writer, &new.name)? {
            let mut definition = stored.block.definition.clone();
            expand(writer, &mut definition)?;
            let block = BlockType::of(&stored.block.name, definition)?;
            types.push(self.save_type(writer, Some(&stored), &block)?);
        }
        let mut answer = json!({ "settings": new.name, "sha256": sha256, "changed": true });
        if !types.is_empty() {
            answer["types"] = types.into();
        }
        Ok(answer)
    }

    pub(crate) fn delete_settings(
        &mut self,
        writer: &mut Writer<'_>,
        old: &DeleteSettings,
    ) -> Result<Json> {
        let stored = Shared::named(writer, &old.name)?;
        if stored.sha256 != old.expected {
            let error = format!("the settings '{}' are other ones than you read", old.name);
            return Err(changed(&error).into());
        }
        let users = users(&mut self.types, writer, &old.name)?;
        if !users.is_empty() {
            let names = users.iter().take(MAX_SHOWN).map(|stored| stored.block.name.as_str());
            let names = names.collect::<Vec<_>>().join(", ");
            let error = format!("{} types use the settings '{}': {names}", users.len(), old.name);
            return Err(InputError::new(error).hint("change these types first").into());
        }
        writer.write_content(SETTINGS, |w| w.delete(SETTINGS, stored.id))?;
        Ok(json!({ "settings": old.name }))
    }
}

/// The answer to the question `settings`: a list, or the complete settings of these names.
pub(crate) fn read(types: &mut Types, from: &mut impl Source, names: &[String]) -> Result<Json> {
    let mut list = Vec::new();
    for name in names {
        let found = Shared::named(from, name)?;
        list.push(json!({ "name": name, "sha256": found.sha256, "settings": found.settings }));
    }
    if names.is_empty() {
        // One way through the types for all sets together.
        let mut users: HashMap<String, Vec<String>> = HashMap::new();
        for id in from.all(TYPES)? {
            from.look()?;
            let block = types.get(from, id)?.block;
            for name in &block.definition.uses {
                users.entry(name.clone()).or_default().push(block.name.clone());
            }
        }
        for id in from.all(SETTINGS)? {
            from.look()?;
            let found = Shared::get(from, id)?;
            let used = users.remove(&found.name).unwrap_or_default();
            list.push(json!({ "name": found.name, "sha256": found.sha256, "used_by": used }));
        }
    }
    Ok(json!({ "settings": list }))
}

/// Checks all shared settings, and that each type has exactly the ones that it uses.
pub(crate) fn check(types: &mut Types, from: &mut impl Source) -> Result<()> {
    for id in from.all(SETTINGS)? {
        let shared = Shared::get(from, id)?;
        check_shared(&shared.settings)?;
        if honk_core::sha256_text(to_text(&shared.settings)?.as_bytes()) != shared.sha256 {
            return Err(damaged("shared settings have another SHA-256").into());
        }
    }
    for id in from.all(TYPES)? {
        let block = types.get(from, id)?.block;
        let mut definition = block.definition.clone();
        expand(from, &mut definition)?;
        if definition != block.definition {
            return Err(damaged(&format!("the shared settings of '{}'", block.name)).into());
        }
    }
    Ok(())
}
