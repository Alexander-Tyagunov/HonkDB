//! Reads Excel, CSV and JSON files, cleans the data, and fills collections. Exports write the same
//! kinds of files.
//!
//! [`read_tabs`] gives the tabs of a file. A [`Recipe`] says for each tab which [`Step`]s clean it,
//! what links it has, and to which collection it goes. [`Recipe::run`] imports all in one
//! transaction. For a file with one table, [`Source::read`] and [`Plan`] are enough.

mod changes;
mod clean;
pub mod demo;
mod detect;
mod error;
mod excel;
mod export;
mod keys;
mod limits;
mod new_fields;
mod part;
mod plan;
mod read_value;
mod recipe;
mod source;
mod steps;
mod suggest;
mod tab;
mod text;
mod words;

pub use changes::{Changes, Existing};
pub use clean::cell_text;
pub use error::{Error, Result};
pub use export::{Export, FileKind, TableWriter, starts_like_formula, write_rows};
pub use limits::Limits;
pub use new_fields::NewField;
pub use part::Part;
pub use plan::{Plan, Target, suggest_link};
pub use read_value::DateOrder;
pub use recipe::{Imported, Link, Recipe, TabRecipe};
pub use source::{Source, column_name};
pub use steps::{Otherwise, STEPS, Step};
pub use suggest::{Note, Offer, Suggestion, suggest};
pub use tab::{KINDS, Tab, read_tabs, read_tabs_of};
