//! A comparison with the values that a client read before, so that it does not overwrite a change
//! of somebody else.

use serde_json::{Map, Value as Json};

use crate::writer::no_record;
use crate::{ErrorCode, File, ID, InputError, Result, Type, Value, Writer};

fn wrong(message: String) -> InputError {
    InputError::new(message).code(ErrorCode::InvalidValue)
}

/// Returns `true` when a file field has the content with this SHA-256, or no file for a null. The name
/// and the media type do not count, because a client can calculate only the hash from its copy.
fn has_content(now: &Value<'_>, name: &str, expected: &Json) -> Result<bool> {
    let hash = match expected {
        Json::Null => None,
        Json::String(text) if File::is_sha256_text(text) => Some(text),
        // The value is not in the error, because it can be a complete file.
        _ => {
            return Err(wrong(format!("expected '{name}': this is not the SHA-256 of a file"))
                .hint("use the sha256 that you read, 64 of the characters 0-9 and a-f, or null")
                .into());
        }
    };
    Ok(match now {
        Value::File(file) => hash.is_some_and(|hash| file.sha256_text() == *hash),
        _ => hash.is_none(),
    })
}

impl Writer<'_> {
    /// Returns `true` when the record has exactly these values now. Fields that are not in
    /// `expected` do not matter.
    ///
    /// The client must have the right to write to the collection and to read the record. These
    /// errors come before each error about the values, so they tell nothing about a hidden record.
    pub fn is_same(&self, collection: &str, id: u64, expected: &Map<String, Json>) -> Result<bool> {
        let c = self.writable(collection)?;
        if self.is_added(c, id) || self.is_hidden(c, id)? {
            return Err(no_record(collection, id).into());
        }
        let record = self.load(c, id)?;
        let source = &self.catalog.collections[c];
        if expected.is_empty() {
            return Err(InputError::new("expected needs at least one field").into());
        }
        // All names come before the first value.
        let mut fields = Vec::with_capacity(expected.len());
        for name in expected.keys() {
            let is_calculated =
                name == ID || source.computed.iter().any(|field| field.name == *name);
            fields.push(if is_calculated { None } else { Some(source.field(name)?) });
        }
        let zone = self.catalog.zone()?;
        let mut is_same = true;
        for (field, (name, json)) in fields.into_iter().zip(expected) {
            let Some(f) = field else {
                let hint = "use fields that a person writes";
                return Err(wrong(format!("expected cannot have '{name}'")).hint(hint).into());
            };
            let ty = &source.fields[f].ty;
            if *ty == Type::Json {
                return Err(wrong(format!("expected cannot have '{name}', which is a {ty}")).into());
            }
            if *ty == Type::File {
                is_same &= has_content(&record[f], name, json)?;
                continue;
            }
            // Elsewhere, an empty text can mean null. Here it is not the same.
            if *ty != Type::String && json.as_str() == Some("") {
                return Err(wrong(format!("expected '{name}': an empty text is not a {ty}")).into());
            }
            let now = &record[f];
            // An old record can have a choice that is not in the list any more.
            if let (Type::Choice(_), Value::Str(old), Json::String(text)) = (ty, now, json)
                && old == text
            {
                continue;
            }
            let value = self.check_exact(ty, json).and_then(|()| Value::from_json(json, ty, zone));
            let value = value.map_err(|error| error.context(format!("expected '{name}'")))?;
            is_same &= value == *now;
        }
        Ok(is_same)
    }

    /// Fails when the client cannot write to a collection, or cannot compare these fields. It has the
    /// errors of a new write, but it does not look for a record: the first try of a write can have
    /// deleted it.
    pub fn check_right(
        &self,
        collection: &str,
        expected: Option<&Map<String, Json>>,
    ) -> Result<()> {
        let source = &self.catalog.collections[self.writable(collection)?];
        for name in expected.into_iter().flat_map(Map::keys) {
            source.field(name)?;
        }
        Ok(())
    }
}
