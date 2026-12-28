//! Website content for HonkDB.
//!
//! A website defines its own **types** of blocks: a name, typed settings, named slots for other blocks,
//! and a template when HonkDB makes the pages. A **block** has a type and settings. A **document** is a
//! tree of blocks with a path. A **version** is what visitors see: finished, and for ever the same.

mod atoms;
mod avif;
mod change_type;
mod changes;
mod check;
mod cost;
mod definition;
mod draft;
mod drafts;
mod file;
mod find;
// The server looks at pictures with the same code. It is a part of the command, which has no library.
#[path = "../../honk-cli/src/image.rs"]
#[allow(dead_code, missing_docs, reason = "this crate uses a part")]
mod image;
mod name;
mod operation;
mod path;
mod place;
mod preview;
mod public;
mod public_read;
mod publish;
mod read;
mod render;
mod restore;
mod rich;
mod schema;
mod store;
mod template;
mod uses;
mod values;
mod version;

pub use atoms::json_for_page;
pub use check::{Report, check};
pub use cost::{MAX_BLOCKS, MAX_PAGE, MAX_VALUES, MAX_VISITS};
pub use definition::{BlockType, Definition, Head, Kind, MAX_DEFINITION, Setting, Slot};
pub use draft::Batch;
pub use name::BlockId;
pub use operation::*;
pub use path::{FIRST_PAGE, MEDIA, address, check_path};
pub use read::{Ask, answer};
pub use render::{Document, Page, Picture, PublicBlock, Site};
pub use store::{
    BLOCKS, DOCUMENTS, FACTS, FILES, MAX_LEVELS, PUBLIC_FILES, PUBLISHED, SITE, TYPES, USES,
    VERSIONS, create, create_in,
};
pub use template::{MAX_NODES, Template};
pub use uses::upgrade;
pub use values::MAX_SETTINGS;
pub use version::{Body, Entry, MAX_DOCUMENTS, Version};
