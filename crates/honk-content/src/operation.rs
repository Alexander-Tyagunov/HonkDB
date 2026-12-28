//! What a client can ask for. No operation names the number of a place: a block is before or after
//! another block, or at the end of a slot. So an agent does not have to count.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Map, Value as Json};

use crate::definition::Setting;
use crate::name::BlockId;
use crate::store::{
    BLOCKS, DOCUMENTS, FACTS, FILES, PUBLIC_FILES, PUBLISHED, SETTINGS, TYPES, VERSIONS,
};

/// Makes or changes a type.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetType {
    /// The name of the type.
    pub name: String,
    /// The complete definition.
    pub definition: Json,
    /// For a type that exists: the SHA-256 of the definition that the client read.
    #[serde(default)]
    pub expected: Option<String>,
}

/// Removes a type that no block uses. Published documents keep their own copy.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeleteType {
    /// The name of the type.
    pub name: String,
    /// The SHA-256 of the definition that the client read.
    pub expected: String,
}

/// Makes or changes shared settings, and all types that use them.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetSettings {
    /// The name for the `use` of a type.
    pub name: String,
    /// The settings, as in a definition.
    pub settings: Vec<Setting>,
    /// For settings that exist: the SHA-256 that the client read.
    #[serde(default)]
    pub expected: Option<String>,
}

/// Removes shared settings that no type uses.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeleteSettings {
    /// Their name.
    pub name: String,
    /// The SHA-256 that the client read.
    pub expected: String,
}

/// A new block, with the blocks in its slots.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewBlock {
    /// The name of its type.
    #[serde(rename = "type")]
    pub kind: String,
    /// A name for the other operations of the request, which do not know the id.
    #[serde(default, rename = "as")]
    pub name: Option<String>,
    /// Its values.
    #[serde(default)]
    pub settings: Map<String, Json>,
    /// For the name of a slot: the blocks in it, in their order.
    #[serde(default)]
    pub slots: BTreeMap<String, Vec<Self>>,
}

/// Adds a document.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddDocument {
    /// Its place on the site, such as `blog/first`, or `index` for the first page.
    pub path: String,
    /// A name for later operations of the request: a setting can have it in place of the id.
    #[serde(default, rename = "as")]
    pub name: Option<String>,
    /// The first block. Its type must be one for documents.
    pub block: NewBlock,
}

/// Gives a document another path.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MoveDocument {
    /// The id of the document.
    pub document: u64,
    /// The new path.
    pub path: String,
    /// The revision that the client read.
    pub seen: u64,
}

/// Deletes the draft of a document. The site keeps it until a publish.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeleteDocument {
    /// The id of the document.
    pub document: u64,
    /// The revision that the client read.
    pub seen: u64,
}

/// A place for a block. Exactly one of `into`, `before` and `after` is there.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct At {
    /// The id of the block around it. The new place is the end of the slot.
    #[serde(default)]
    pub into: Option<BlockId>,
    /// The slot, only with `into`.
    #[serde(default)]
    pub slot: Option<String>,
    /// The id of the block that comes next.
    #[serde(default)]
    pub before: Option<BlockId>,
    /// The id of the block that is there already.
    #[serde(default)]
    pub after: Option<BlockId>,
}

/// Adds blocks to a document.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddBlocks {
    /// Where the first one goes. The others follow it.
    pub at: At,
    /// The blocks.
    pub blocks: Vec<NewBlock>,
}

/// Changes some values of a block.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetBlock {
    /// The block.
    pub block: BlockId,
    /// The revision that the client read. A block that this request added or changed needs none.
    #[serde(default)]
    pub seen: Option<u64>,
    /// The new values. A null removes one, and a value that is not here stays.
    pub settings: Map<String, Json>,
}

/// Moves a block with all blocks in it, inside its document.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MoveBlock {
    /// The block.
    pub block: BlockId,
    /// The revision that the client read. A block that this request added or changed needs none.
    #[serde(default)]
    pub seen: Option<u64>,
    /// The new place.
    pub at: At,
}

/// Deletes a block with all blocks in it.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeleteBlock {
    /// The block.
    pub block: BlockId,
    /// The revision that the client read. A block that this request added or changed needs none.
    #[serde(default)]
    pub seen: Option<u64>,
}

/// Makes the draft of a document the same as in a version of the site.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestoreDocument {
    /// The id of the document.
    pub document: u64,
    /// The id of the version.
    pub version: u64,
    /// The revision of the draft that the client read. It is not needed for a deleted one.
    #[serde(default)]
    pub seen: Option<u64>,
}

/// Makes a new version of the site, which visitors see from then on.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Publish {
    /// The ids of the documents that go out. All others stay as visitors see them now. A deleted
    /// document goes away.
    #[serde(default)]
    pub documents: Vec<u64>,
    /// The ids of the documents that leave the site. Their drafts stay as they are.
    #[serde(default)]
    pub remove: Vec<u64>,
    /// The id of the version that visitors see now, or null for the first one.
    pub expected: Option<u64>,
    /// The SHA-256 of the new version, from a dry run. Without it, only a dry run is possible.
    #[serde(default)]
    pub sha256: Option<String>,
    /// A name for the version.
    #[serde(default)]
    pub label: Option<String>,
}

/// Shows an earlier version to visitors again. The drafts stay as they are.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GoBack {
    /// The id of the version.
    pub version: u64,
    /// The id of the version that visitors see now.
    pub expected: u64,
}

/// Removes a version for ever, with all that no other version uses and their history.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EraseVersion {
    /// The id of the version. It cannot be the one that visitors see.
    pub version: u64,
}

/// Makes an [`Operation`] of its parts, so that the list of changes of a server can have them.
macro_rules! from_parts {
    ($($name:ident),*) => {$(
        impl From<$name> for Operation {
            fn from(part: $name) -> Self {
                Self::$name(part)
            }
        }
    )*};
}

from_parts!(
    SetType,
    DeleteType,
    SetSettings,
    DeleteSettings,
    AddDocument,
    MoveDocument,
    DeleteDocument,
    AddBlocks,
    SetBlock,
    MoveBlock,
    DeleteBlock,
    RestoreDocument,
    Publish,
    GoBack,
    EraseVersion
);

/// One change of the content.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
#[allow(missing_docs, reason = "each part has the text at its own type")]
pub enum Operation {
    SetType(SetType),
    DeleteType(DeleteType),
    SetSettings(SetSettings),
    DeleteSettings(DeleteSettings),
    AddDocument(AddDocument),
    MoveDocument(MoveDocument),
    DeleteDocument(DeleteDocument),
    AddBlocks(AddBlocks),
    SetBlock(SetBlock),
    MoveBlock(MoveBlock),
    DeleteBlock(DeleteBlock),
    RestoreDocument(RestoreDocument),
    Publish(Publish),
    GoBack(GoBack),
    EraseVersion(EraseVersion),
}

impl Operation {
    /// Returns `true` for an operation that changes what visitors see, or how all pages look. A client
    /// needs its own right for it, because the right to write is not enough.
    pub fn is_for_the_site(&self) -> bool {
        match self {
            Self::SetType(_)
            | Self::DeleteType(_)
            | Self::SetSettings(_)
            | Self::DeleteSettings(_)
            | Self::Publish(_)
            | Self::GoBack(_)
            | Self::EraseVersion(_) => true,
            Self::AddDocument(_)
            | Self::MoveDocument(_)
            | Self::DeleteDocument(_)
            | Self::AddBlocks(_)
            | Self::SetBlock(_)
            | Self::MoveBlock(_)
            | Self::DeleteBlock(_)
            | Self::RestoreDocument(_) => false,
        }
    }

    /// Returns `true` when the work grows with the documents of the site or the blocks of a type, and not
    /// with the request.
    pub fn is_long(&self) -> bool {
        self.is_for_the_site()
            || matches!(
                self,
                Self::RestoreDocument(_) | Self::DeleteDocument(_) | Self::DeleteBlock(_)
            )
    }

    /// The collections that a client must be able to read. A check of all blocks also tells something
    /// about them.
    pub(crate) fn reads(&self) -> &'static [&'static str] {
        match self {
            Self::Publish(_) => &[TYPES, DOCUMENTS, BLOCKS, FILES, VERSIONS, PUBLISHED, FACTS],
            Self::RestoreDocument(_) => &[TYPES, DOCUMENTS, BLOCKS, VERSIONS, PUBLISHED, FACTS],
            Self::SetSettings(_) | Self::DeleteSettings(_) => &[SETTINGS, TYPES, DOCUMENTS, BLOCKS],
            Self::GoBack(_) => &[VERSIONS],
            Self::EraseVersion(_) => &[VERSIONS, PUBLISHED, FACTS, PUBLIC_FILES],
            _ => &[TYPES, DOCUMENTS, BLOCKS],
        }
    }
}
