//! Collections, records, links and HonkQuery on top of [`honk_store`].
//!
//! ```no_run
//! # fn main() -> honk_core::Result<()> {
//! use honk_core::{Database, Field, QueryOptions, Type, Value};
//!
//! let db = Database::create("shop.honk")?;
//! let mut writer = db.write()?;
//! writer.create_collection("customers", vec![Field::new("name", Type::String)])?;
//! writer.insert("customers", None, &[Value::Str("Ada".into())])?;
//! writer.commit()?;
//!
//! let result = db.query("customers | where name = 'Ada'", &QueryOptions::default())?;
//! println!("{}", result.into_json());
//! # Ok(())
//! # }
//! ```

#![cfg_attr(test, allow(clippy::duplicate_mod, reason = "tests share the helpers of the store"))]

mod add_fields;
mod ages;
mod answers;
mod appointment;
mod base64;
mod catalog;
mod check;
mod choice;
mod computed;
mod conditions;
mod content;
mod crypt;
mod database;
mod decimal;
mod defaults;
mod dry_run;
mod error;
mod expected;
mod file;
mod fill;
mod history;
mod history_read;
mod invisible;
mod json_limits;
mod keys;
mod links;
mod memory;
mod money;
mod numbers;
mod one_rule;
mod pattern;
mod pattern_rules;
mod pattern_trial;
mod query;
mod record;
mod rename;
mod repair;
mod retired;
mod role_guard;
mod roles;
mod rule_time;
mod rules;
mod schedules;
mod seen;
mod sha256;
mod shared;
#[cfg(test)]
#[path = "../../test_dir.rs"]
mod test_dir;
mod time;
mod together;
mod triggers;
mod undo;
mod upgrade;
mod value;
mod work;
mod writer;
mod zone;

pub use add_fields::{AddedFields, SecondLink};
pub use answers::{Known, RequestKey, SavedAnswer};
pub use appointment::Appointment;
pub use base64::encode_base64;
pub use catalog::{Catalog, Collection, Field, ID, MAX_FIELDS, clean_name};
pub use check::CheckReport;
pub use choice::{Choices, Replace};
pub use computed::Computed;
pub use conditions::Check;
pub use content::{CONTENT_BLOCKS, CONTENT_USES, Protection, Values};
pub use crypt::Secret;
pub use database::{DEFAULT_CACHE, Database, Record, Snapshot};
pub use decimal::Decimal;
pub use dry_run::FullRecord;
pub use error::{Error, ErrorCode, InputError, Result, cut};
pub use file::{File, MAX_FILE, write_copy};
pub use history::{AFTER_PURGE, ChangeInfo, History, RecordChange, State};
pub use honk_store::{Error as StoreError, Feature, Storage, Usage, sync_parent};
pub use invisible::is_invisible;
pub use links::BrokenLink;
pub use memory::{By, Found, NewNote, Note, Recall, Recalled, RecordRef, SavedNote, Step, Vector};
pub use money::Currency;
pub use pattern::{Fit, Part, Pattern};
pub use pattern_trial::{PatternBreak, PatternTrial};
pub use query::{
    Column, Params, QueryOptions, QueryResult, RowFormula, RowRunner, RowSink, Source, Stats,
    is_for_all, param_names, stages, words, write_columns,
};
pub use rename::Renamed;
pub use repair::Refused;
pub use retired::Retired;
pub use roles::{Access, BrokenRole, NoteRight, Role, RoleChange, Sight};
pub use rules::Rules;
pub use schedules::{Schedule, ScheduleRun, ScheduleState};
pub use sha256::sha256_text;
pub use time::{Date, Timestamp};
pub use together::Together;
pub use triggers::{Trigger, TriggerRun};
pub use undo::Undone;
pub use upgrade::{Upgrade, replace_file};
pub use value::{Type, Value, write_json_text};
pub use writer::{JsonTexts, Writer, id_from_text};
pub use zone::{Zone, ZoneSetting};
