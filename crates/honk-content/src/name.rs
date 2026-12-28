//! Names for new blocks and documents. A block that one operation adds can be the place for a later one of the same
//! request, and the client does not know its id yet. So the client gives it a name with `as`.
//!
//! A name only stands for an id, and each operation then checks this id. So it gives no new right.

use std::borrow::Cow;
use std::fmt;

use honk_core::{ErrorCode, InputError, cut};
use serde::de::{Error, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value as Json};

use crate::definition::{Kind, Setting, check_name, wrong};
use crate::draft::Batch;
use crate::values::change_references;

/// The id of a block, or the name that an earlier operation of the same request gave it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlockId {
    /// The id.
    Id(u64),
    /// The name.
    Name(String),
}

impl<'de> Deserialize<'de> for BlockId {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        struct Read;
        impl Visitor<'_> for Read {
            type Value = BlockId;

            fn expecting(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
                out.write_str("the id of a block, or a name that this request gave with \"as\"")
            }

            fn visit_u64<E: Error>(self, id: u64) -> Result<BlockId, E> {
                Ok(BlockId::Id(id))
            }

            fn visit_str<E: Error>(self, name: &str) -> Result<BlockId, E> {
                Ok(BlockId::Name(name.to_owned()))
            }
        }
        from.deserialize_any(Read)
    }
}

impl Batch {
    pub(crate) fn id_of(&self, block: &BlockId) -> Result<u64, InputError> {
        match block {
            BlockId::Id(id) => Ok(*id),
            BlockId::Name(name) => self.names.get(name).copied().ok_or_else(|| {
                InputError::new(format!("no new block has the name '{}'", cut(name)))
                    .code(ErrorCode::UnknownName)
                    .hint("give the name with \"as\" in an earlier operation of this request")
            }),
        }
    }

    /// Gives a new block a name until the end of the request.
    pub(crate) fn name(&mut self, name: &str, id: u64) -> Result<(), InputError> {
        check_name("block", name)?;
        if self.names.insert(name.to_owned(), id).is_some() {
            return Err(wrong(format!("two new blocks have the name '{name}'")));
        }
        self.last_names.insert(name.to_owned(), id.into());
        Ok(())
    }

    /// Gives a new document a name until the end of the request.
    pub(crate) fn name_document(&mut self, name: &str, id: u64) -> Result<(), InputError> {
        check_name("document", name)?;
        match self.documents.insert(name.to_owned(), id) {
            Some(_) => Err(wrong(format!("two new documents have the name '{name}'"))),
            None => Ok(()),
        }
    }

    /// Puts the ids of new documents in place of their names. The check of the values refuses each other
    /// name, so a saved value is always an id.
    pub(crate) fn with_ids<'a>(
        &self,
        settings: &[Setting],
        values: &'a Map<String, Json>,
    ) -> Cow<'a, Map<String, Json>> {
        if self.documents.is_empty() {
            return Cow::Borrowed(values);
        }
        let mut values = values.clone();
        change_references(settings, &mut values, &mut |kind, value| {
            let id = value.as_str().and_then(|name| self.documents.get(name));
            if let Some(id) = id.filter(|_| kind == Kind::Document) {
                *value = (*id).into();
            }
        });
        Cow::Owned(values)
    }

    /// Adds the names that this operation gave to its answer.
    pub(crate) fn with_names(&mut self, mut answer: Json) -> Json {
        let names = std::mem::take(&mut self.last_names);
        if !names.is_empty() {
            answer["names"] = names.into();
        }
        answer
    }
}
