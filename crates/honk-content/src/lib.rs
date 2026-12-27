//! Website content for HonkDB.
//!
//! A website defines its own **types** of blocks: a name, typed settings, named slots for other blocks,
//! and a template when HonkDB makes the pages. A **block** has a type and settings. A **document** is a
//! tree of blocks with a path. A **version** is what visitors see: finished, and for ever the same.

mod atoms;
mod definition;
mod path;
mod render;
mod rich;
mod template;
mod values;

pub use atoms::json_for_page;
pub use definition::{BlockType, Definition, Head, Kind, MAX_DEFINITION, Setting, Slot};
pub use path::{FIRST_PAGE, MEDIA, address, check_path};
pub use render::{Document, MAX_BLOCKS, MAX_PAGE, Page, Picture, PublicBlock, Site};
pub use template::{MAX_NODES, Template};
pub use values::MAX_SETTINGS;
