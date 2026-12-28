//! The list of changes that an agent or a client sends as JSON.

#[path = "changes/added.rs"]
mod added;
#[path = "changes/content.rs"]
mod content;
#[path = "changes/exact.rs"]
pub mod exact;
#[path = "changes/notes.rs"]
pub mod notes;
#[path = "changes/renamed.rs"]
mod renamed;
#[path = "changes/repeat.rs"]
mod repeat;
#[cfg(test)]
#[path = "changes/tests.rs"]
mod tests;

use std::cell::{Cell, OnceCell};
use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use honk_content::{Batch, Operation};
use honk_core::{
    AFTER_PURGE, Catalog, Check, Computed, Database, Error, ErrorCode, Field, FullRecord, History,
    InputError, JsonTexts, Replace, Result, Role, Rules, SavedAnswer, SavedNote, Schedule, Sight,
    State, Trigger, TriggerRun, Type, Writer, Zone, is_for_all,
};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value as Json};

use super::history::{Lines, difference};
use super::values::{self, Encoder, Form, quoted};
use added::Added;
use renamed::Renames;
#[allow(unused_imports, reason = "the fuzz target does not use it")]
pub use repeat::{Once, answer_unavailable, check_saved, find, has_role};

/// A dry run shows at most this many records, so a large change gives a short answer.
const MAX_SHOWN: usize = 100;
/// The most bytes of the defaults in an answer.
const MAX_DEFAULTS: usize = 1 << 20;
/// The triggers of one request can use this time. All other writers wait for it.
pub const TRIGGER_TIME: Duration = Duration::from_secs(5);
/// The time for the checks and the other rules of one change. A new check reads all records.
pub const RULE_TIME: Duration = Duration::from_secs(30);
/// The bytes of records that the changes of one request can read and write, because all other
/// writers wait. A record counts each time. It is far more than the bytes of a request, so only many
/// changes of large records come near it.
pub const MAX_WORK: u64 = 128 << 20;
/// No new change of a request starts after this time, and a change of many records stops.
const MAX_TIME: Duration = Duration::from_secs(30);
/// The memory for a change of the schema, an undo or a purge: its lists and the changed pages.
pub const MAX_MEMORY: u64 = 128 << 20;
/// The error about `"expected": null`.
pub const NULL_EXPECTED: &str =
    "leave expected out, or give it the values that you read, but not null";

/// Who sends the changes. The history shows the name.
#[derive(Clone)]
pub struct Author {
    pub name: String,
    /// Can also remove a record for ever, and change how long the history stays.
    pub is_owner: bool,
    /// Can also save roles, triggers and scheduled actions. Over the network, this needs the signature
    /// of a person, see [`crate::serve::confirm`].
    pub can_set_rules: bool,
    /// The role that limits the changes to some records, and the right for the notes.
    pub sight: Sight,
    /// A long change stops soon after one of these is `true`.
    pub stops: Vec<Arc<AtomicBool>>,
    /// Says if the author still has the rights from the start of the request, or `None` for the owner
    /// of the file.
    pub has_rights: Option<HasRights>,
}

pub type HasRights = Arc<dyn Fn() -> bool + Send + Sync>;

impl Author {
    /// Each change does this when it is its turn to write, because it can wait long for others.
    pub fn check_rights(&self) -> Result<()> {
        if self.has_rights.as_ref().is_none_or(|has_rights| has_rights()) {
            return Ok(());
        }
        let error =
            "the rights of this user changed before the write could start; nothing was saved";
        Err(InputError::new(error).code(ErrorCode::NotAllowed).into())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Changes {
    changes: Vec<Change>,
    /// Checks and shows the changes, but does not save them.
    #[serde(default)]
    dry_run: bool,
    /// Why, for the history.
    reason: Option<String>,
    /// The JSON that these changes come from, see [`Changes::with_text`].
    #[serde(skip)]
    text: Option<Box<dyn AsRef<[u8]> + Send>>,
    #[serde(skip)]
    has_no_limits: bool,
    /// See [`Changes::with_memory`].
    #[serde(skip)]
    max_memory: Option<u64>,
    /// See [`Changes::add_vectors`].
    #[serde(skip)]
    has_vectors: bool,
    /// The time of the runs until now.
    #[serde(skip)]
    spent: Cell<Duration>,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Change {
    CreateCollection {
        collection: String,
        fields: Vec<Field>,
        #[serde(default)]
        checks: Vec<Check>,
        #[serde(default)]
        computed: Vec<Computed>,
        #[serde(default)]
        unique_together: Vec<Vec<String>>,
        /// Old names that the owner permits again.
        #[serde(default)]
        reuse_names: Vec<String>,
    },
    /// Adds fields at the end of a collection that exists.
    AddFields {
        collection: String,
        fields: Vec<Field>,
        /// The values of the new fields for the records that are there. Without it, they have null.
        #[serde(default, deserialize_with = "filled")]
        fill: Map<String, Json>,
        /// The yes of the owner: each role that can use the collection can use the fields too.
        #[serde(default)]
        roles_can_use: bool,
        #[serde(default)]
        reuse_names: Vec<String>,
    },
    /// Gives a stored or a computed field another name.
    RenameField {
        collection: String,
        field: String,
        to: String,
        #[serde(default)]
        reuse_names: Vec<String>,
    },
    /// Gives a collection another name.
    RenameCollection {
        collection: String,
        to: String,
        #[serde(default)]
        reuse_names: Vec<String>,
    },
    CreateIndex {
        collection: String,
        field: String,
    },
    /// Replaces all rules of the field.
    SetRules {
        collection: String,
        field: String,
        #[serde(default)]
        required: bool,
        #[serde(default)]
        unique: bool,
        default: Option<Json>,
        /// Calculates the default, for example `issued + 14`.
        default_expression: Option<String>,
    },
    /// Replaces all computed fields of the collection.
    SetComputed {
        collection: String,
        computed: Vec<Computed>,
        #[serde(default)]
        reuse_names: Vec<String>,
    },
    /// Replaces all groups of fields that are unique together.
    SetUniqueTogether {
        collection: String,
        unique_together: Vec<Vec<String>>,
    },
    /// Replaces all checks of the collection.
    SetChecks {
        collection: String,
        checks: Vec<Check>,
    },
    /// Replaces all triggers of the collection.
    SetTriggers {
        collection: String,
        triggers: Vec<Trigger>,
    },
    /// Replaces all scheduled actions of the database. A dry run also runs each of them one time.
    SetSchedules {
        schedules: Vec<Schedule>,
    },
    /// Changes one trigger and keeps the others. The rule `null` removes it.
    SetTrigger {
        collection: String,
        name: String,
        #[serde(deserialize_with = "rule_or_null")]
        rule: Option<String>,
    },
    /// The same for a scheduled action. A dry run also runs it one time.
    SetSchedule {
        name: String,
        #[serde(deserialize_with = "rule_or_null")]
        rule: Option<String>,
    },
    /// The same for a role. `expected` is the rule that the client read, or null for a new role.
    SetRole {
        name: String,
        #[serde(deserialize_with = "rule_or_null")]
        rule: Option<String>,
        #[serde(deserialize_with = "rule_or_null")]
        expected: Option<String>,
    },
    /// Runs a scheduled action now. Its planned times stay the same.
    RunSchedule {
        name: String,
    },
    /// Replaces all roles of the database.
    SetRoles {
        roles: Vec<Role>,
    },
    /// Gives new records automatic numbers. Without `auto`, it stops them.
    SetNumbers {
        collection: String,
        field: String,
        auto: Option<String>,
    },
    /// Changes a decimal field to amounts of a currency.
    SetCurrency {
        collection: String,
        field: String,
        currency: String,
    },
    /// Changes the list of a choice field, or gives a list to a text field.
    SetChoices {
        collection: String,
        field: String,
        choices: Vec<String>,
        /// The new choice, or null, for each value that is not in the list.
        #[serde(default)]
        replace: Replace,
    },
    Insert {
        collection: String,
        /// A name for the new record, only in a load.
        #[serde(rename = "ref")]
        label: Option<String>,
        record: Map<String, Json>,
    },
    Update {
        collection: String,
        #[serde(with = "values::id")]
        id: u64,
        record: Map<String, Json>,
        /// The values that the client read. When one is different now, nothing is saved.
        #[serde(default, deserialize_with = "not_null")]
        expected: Option<Map<String, Json>>,
    },
    Delete {
        collection: String,
        #[serde(with = "values::id")]
        id: u64,
        #[serde(default, deserialize_with = "not_null")]
        expected: Option<Map<String, Json>>,
    },
    /// Runs `insert`, `update` or `delete` of HonkQuery, such as
    /// `update orders where id = 7 set status = "paid"`.
    Run {
        action: String,
    },
    /// Takes back an earlier change.
    Undo {
        change: u64,
    },
    /// Deletes a record and all its states in the history.
    Purge {
        collection: String,
        #[serde(with = "values::id")]
        id: u64,
    },
    /// Sets the time zone of the database, for example `Europe/Berlin`.
    SetTimeZone {
        zone: String,
    },
    /// Keeps the history for this many days, or forever without a number.
    KeepHistory {
        days: Option<u32>,
    },
    /// Stops the history and removes all of it.
    RemoveHistory,
    /// Makes the collection for the notes. Without a name, it is `memories`.
    CreateMemory {
        collection: Option<String>,
    },
    /// Saves a note in the memory.
    Remember(notes::Sent),
    /// Deletes a note of the memory.
    Forget(notes::Forgotten),
    /// Makes the collections for the content of a website.
    CreateContent {},
    /// Adds what the website content of an earlier version does not have, or repairs it.
    UpgradeContent {},
    // The website content, see [`Operation`].
    SetType(#[serde(deserialize_with = "content::read::<_, honk_content::SetType>")] Operation),
    DeleteType(
        #[serde(deserialize_with = "content::read::<_, honk_content::DeleteType>")] Operation,
    ),
    AddDocument(
        #[serde(deserialize_with = "content::read::<_, honk_content::AddDocument>")] Operation,
    ),
    MoveDocument(
        #[serde(deserialize_with = "content::read::<_, honk_content::MoveDocument>")] Operation,
    ),
    DeleteDocument(
        #[serde(deserialize_with = "content::read::<_, honk_content::DeleteDocument>")] Operation,
    ),
    AddBlocks(#[serde(deserialize_with = "content::read::<_, honk_content::AddBlocks>")] Operation),
    SetBlock(#[serde(deserialize_with = "content::read::<_, honk_content::SetBlock>")] Operation),
    MoveBlock(#[serde(deserialize_with = "content::read::<_, honk_content::MoveBlock>")] Operation),
    DeleteBlock(
        #[serde(deserialize_with = "content::read::<_, honk_content::DeleteBlock>")] Operation,
    ),
    RestoreDocument(
        #[serde(deserialize_with = "content::read::<_, honk_content::RestoreDocument>")] Operation,
    ),
    Publish(#[serde(deserialize_with = "content::read::<_, honk_content::Publish>")] Operation),
    GoBack(#[serde(deserialize_with = "content::read::<_, honk_content::GoBack>")] Operation),
    EraseVersion(
        #[serde(deserialize_with = "content::read::<_, honk_content::EraseVersion>")] Operation,
    ),
}

/// Reads `expected` when it is there. A client that sends `null` by mistake wants a comparison, so the
/// change must not run without one.
fn not_null<'de, D: Deserializer<'de>>(
    from: D,
) -> std::result::Result<Option<Map<String, Json>>, D::Error> {
    let values = Option::deserialize(from)?;
    values.map(Some).ok_or_else(|| D::Error::custom(NULL_EXPECTED))
}

/// Reads a rule, which must be there: a request that forgot it must not remove anything.
fn rule_or_null<'de, D: Deserializer<'de>>(
    from: D,
) -> std::result::Result<Option<String>, D::Error> {
    Option::deserialize(from)
}

/// Reads `fill` when it is there. A client that sends `null` wanted to fill the fields with something.
fn filled<'de, D: Deserializer<'de>>(from: D) -> std::result::Result<Map<String, Json>, D::Error> {
    let values = Option::deserialize(from)?;
    values.ok_or_else(|| {
        D::Error::custom("leave fill out, or give it the values for the records, but not null")
    })
}

/// What the writes added.
#[derive(Default)]
pub struct Saved {
    /// What the file can keep of it.
    pub answer: SavedAnswer,
    /// Keep only the counts, because there can be millions of records.
    only_counts: bool,
    /// The records that the changes name, each one time.
    records: Vec<(String, u64)>,
    /// For each new record that got default values or a number: its collection, its id and these.
    defaults: Vec<(String, u64, FullRecord)>,
    triggers: Vec<TriggerRun>,
    /// What the operations `run` did. They have no name.
    ran: Vec<TriggerRun>,
    /// The new fields of collections that were there before.
    added: Vec<Added>,
    renames: Renames,
    /// For a dry run of the owner: the roles that can show something else, see
    /// [`Writer::changed_roles`].
    pub changed_roles: Vec<String>,
    /// The answer can have the names of rules.
    is_for_owner: bool,
    /// An undo took back only the records of a change that also changed the schema.
    keeps_schema: bool,
    /// The number of records that the undos took back, when there was one.
    undone_records: Option<usize>,
    /// What each change with a note did.
    notes: Vec<SavedNote>,
    /// What each change of the website content did.
    content: Vec<Json>,
}

/// The member of the answer to an undo when new fields and other changes of the schema stay.
const SCHEMA_KEPT: &str = r#""schema_kept":true"#;

fn insert(
    writer: &mut Writer<'_>,
    collection: &str,
    record: &Map<String, Json>,
    own: &[String],
    texts: &JsonTexts,
    saved: &mut Saved,
) -> Result<u64> {
    let id = writer.insert_with_own(collection, record, own, texts)?;
    saved.answer.inserted += 1;
    if saved.only_counts {
        return Ok(id);
    }
    writer.add_to_answer(&mut saved.answer, collection, id)?;
    saved.touch(collection, id);
    let defaults = writer.defaults_of(collection, id, |name| record.contains_key(name))?;
    if !defaults.is_empty() {
        saved.answer.had_defaults = true;
        saved.defaults.push((collection.to_owned(), id, defaults));
    }
    Ok(id)
}

/// Adds the position of the change to an error.
pub fn at(error: Error, i: usize) -> Error {
    match error {
        Error::Input(input) => input.in_change(i as u32 + 1).into(),
        other => other,
    }
}

/// Refuses a client that can only write records.
pub fn check_schema(author: &Author) -> Result<()> {
    if author.sight.access.is_none() {
        return Ok(());
    }
    let error = "a client with a role can only insert, update and delete records, and write notes";
    Err(InputError::new(error).code(ErrorCode::NotAllowed).into())
}

/// Returns `true` when a record does not have the values any more that the client read.
pub fn is_old(error: &Error) -> bool {
    matches!(error, Error::Input(input) if input.code == ErrorCode::RecordChanged)
}

/// The result of a change of a record that has other values than the client read. Only a missing right
/// is more important. The caller must save nothing.
pub fn refuse_old<T>(result: Result<T>) -> Result<T> {
    if result.as_ref().is_err_and(is_refusal) {
        return result;
    }
    let error = InputError::new("the record has other values now");
    Err(error.code(ErrorCode::RecordChanged).hint("read the record again").into())
}

/// Returns `true` when the client has no right to do this, or the disk failed.
fn is_refusal(error: &Error) -> bool {
    use ErrorCode::{NotAllowed, RecordNotFound, UnknownName};
    match error {
        Error::Input(input) => {
            matches!(input.code, NotAllowed | RecordNotFound | UnknownName)
        }
        _ => true,
    }
}

/// Saves changes. The ones that can be slow do not share their commit, so a neighbour that fails does
/// not make them run again.
fn commit<T: Send + 'static>(
    db: &Database,
    is_alone: bool,
    save: impl FnMut(&mut Writer<'_>) -> Result<T> + Send + 'static,
) -> Result<T> {
    if is_alone { db.change_alone(save) } else { db.change(save) }
}

fn runs_json(runs: &[TriggerRun], form: Form) -> String {
    let one = |run: &TriggerRun| {
        let changed = run.changed.iter().map(|(name, ids)| (name.clone(), form.ids(ids)));
        let changed: Map<_, _> = changed.collect();
        match &run.collection {
            Some(collection) => serde_json::json!({
                "trigger": run.trigger, "collection": collection, "times": run.times,
                "writes": run.writes, "changed": changed,
            }),
            None => serde_json::json!({
                "schedule": run.trigger, "writes": run.writes, "changed": changed,
            }),
        }
    };
    runs.iter().map(one).collect::<Json>().to_string()
}

/// The member of the answer for the operations `run`, with a comma at its start, or nothing.
fn ran_member(runs: &[TriggerRun], form: Form) -> String {
    let one = |run: &TriggerRun| {
        let changed = run.changed.iter().map(|(name, ids)| (name.clone(), form.ids(ids)));
        serde_json::json!({ "writes": run.writes, "changed": changed.collect::<Map<_, _>>() })
    };
    if runs.is_empty() {
        return String::new();
    }
    format!(r#","ran":{}"#, runs.iter().map(one).collect::<Json>())
}

/// The members that the file can keep, without the end of the object.
fn start_of(answer: &SavedAnswer, form: Form, has_role: bool) -> String {
    let mut json = format!(r#"{{"committed":true,"inserted_ids":{}"#, form.ids(&answer.ids()));
    // The number tells how much others write.
    if let Some(change) = answer.change.filter(|_| !has_role) {
        json.push_str(&format!(r#","change":{change}"#));
    }
    json
}

impl Saved {
    /// The answer to a write that is saved.
    fn json(&self, defaults: &str, form: Form, has_role: bool) -> String {
        let mut json = start_of(&self.answer, form, has_role);
        json.push_str(defaults);
        json.push_str(&ran_member(&self.ran, form));
        // A trigger can touch hidden records.
        if !self.triggers.is_empty() && !has_role {
            json.push_str(&format!(r#","triggers":{}"#, runs_json(&self.triggers, form)));
        }
        let members = added::members(&self.added, false, false)
            + &self.renames.members(false, self.is_for_owner);
        if let Some(members) = members.strip_suffix(',') {
            json.push(',');
            json.push_str(members);
        }
        if self.keeps_schema {
            json.push(',');
            json.push_str(SCHEMA_KEPT);
        }
        if let Some(count) = self.undone_records {
            json.push_str(&format!(r#","undone_records":{count}"#));
        }
        json.push_str(&notes::member(&self.notes, form, false));
        json.push_str(&content::member(&self.content));
        json.push('}');
        json
    }

    fn touch(&mut self, collection: &str, id: u64) {
        if !self.only_counts {
            self.records.push((collection.to_owned(), id));
        }
    }

    /// A role has no names of the collection with the notes, so its answer has only `notes`.
    fn touch_note(&mut self, writer: &Writer<'_>, id: u64) {
        if let Some(memory) = writer.catalog().memory() {
            self.touch(&memory.name, id);
        }
    }

    /// The members of the answer for the values that the writer added. The caller did not write
    /// them, so it must see them.
    fn defaults_json(&mut self, catalog: &Catalog, form: Form) -> Result<String> {
        if self.defaults.is_empty() {
            return Ok(String::new());
        }
        let mut encoder = Encoder::new(catalog, form);
        let (mut lines, count, mut bytes) = (Vec::new(), self.defaults.len(), 0);
        for (collection, id, record) in self.defaults.drain(..) {
            let fields = encoder.values(&collection, record)?;
            let record = encoder.object(&collection, &fields);
            let (collection, id) = (quoted(&collection), form.id(id));
            let line = format!(r#"{{"collection":{collection},"id":{id},"record":{record}}}"#);
            bytes += line.len();
            if bytes > MAX_DEFAULTS {
                break;
            }
            lines.push(line);
        }
        let types = encoder.types();
        let is_part = if lines.len() < count { r#","defaults_complete":false"# } else { "" };
        Ok(format!(r#",{types}"defaults":[{}]{is_part}"#, lines.join(",")))
    }
}

impl Change {
    pub fn is_for_records(&self) -> bool {
        matches!(self, Self::Insert { .. } | Self::Update { .. } | Self::Delete { .. })
    }

    fn is_rename(&self) -> bool {
        matches!(self, Self::RenameField { .. } | Self::RenameCollection { .. })
    }

    /// The old names that this change can use again. See [`Writer::reuse_names`].
    fn reuse_names(&self) -> &[String] {
        match self {
            Self::CreateCollection { reuse_names, .. }
            | Self::AddFields { reuse_names, .. }
            | Self::SetComputed { reuse_names, .. }
            | Self::RenameField { reuse_names, .. }
            | Self::RenameCollection { reuse_names, .. } => reuse_names,
            _ => &[],
        }
    }

    /// The operation, when it is one of the website content.
    fn content(&self) -> Option<&Operation> {
        match self {
            Self::SetType(operation)
            | Self::DeleteType(operation)
            | Self::AddDocument(operation)
            | Self::MoveDocument(operation)
            | Self::DeleteDocument(operation)
            | Self::AddBlocks(operation)
            | Self::SetBlock(operation)
            | Self::MoveBlock(operation)
            | Self::DeleteBlock(operation)
            | Self::RestoreDocument(operation)
            | Self::Publish(operation)
            | Self::GoBack(operation)
            | Self::EraseVersion(operation) => Some(operation),
            _ => None,
        }
    }

    /// Returns `true` for a note, which has rights of its own.
    fn is_note(&self) -> bool {
        matches!(self, Self::Remember(_) | Self::Forget(_))
    }

    pub fn has_expected(&self) -> bool {
        matches!(
            self,
            Self::Update { expected: Some(_), .. } | Self::Delete { expected: Some(_), .. }
        )
    }

    /// The values for `json` fields as the client wrote them, with all digits of their numbers. `text`
    /// gives the JSON of this change. It runs only when the change has such a value.
    pub fn texts<'t>(
        &self,
        writer: &Writer<'_>,
        text: impl FnOnce() -> Option<&'t [u8]>,
    ) -> JsonTexts {
        let mut texts = JsonTexts::new();
        let (Self::Insert { collection, record, .. } | Self::Update { collection, record, .. }) =
            self
        else {
            return texts;
        };
        // The write itself has the errors about names.
        let Ok(target) = writer.catalog().collection(collection) else { return texts };
        let has_value = |name: &str| record.get(name).is_some_and(|value| !value.is_null());
        let fields = target.fields.iter().filter(|field| field.ty == Type::Json);
        let wanted: BTreeSet<&str> =
            fields.map(|field| field.name.as_str()).filter(|name| has_value(name)).collect();
        if wanted.is_empty() {
            return texts;
        }
        let record = text().and_then(|text| exact::member(text, "record"));
        for (name, value) in record.into_iter().flat_map(exact::members) {
            if wanted.contains(&*name)
                && let Some(value) = exact::compact(value)
            {
                texts.insert(name.into_owned(), value);
            }
        }
        texts
    }

    /// Refuses what this client can never do.
    fn check_client(&self, author: &Author, is_dry: bool) -> Result<()> {
        let refuse = |what: &str| InputError::new(what).code(ErrorCode::NotAllowed);
        Err(match self {
            // The writer refuses these too, but only at the end, after errors with data.
            // The writer looks at the rights for the notes.
            _ if self.is_note() => return Ok(()),
            _ if let Some(operation) = self.content() => {
                return content::check_client(operation, author, is_dry);
            }
            _ if author.sight.access.is_some() && !self.is_for_records() => {
                return check_schema(author);
            }
            _ if author.is_owner && !author.can_set_rules && !is_dry && self.is_rule() => {
                refuse("roles, triggers and scheduled actions need the signature of a person").hint(
                    "use honk role, honk trigger or honk schedule, on the computer of an \
                     admin that joined with honk login",
                )
            }
            _ if author.is_owner => return Ok(()),
            Self::SetRoles { .. } | Self::SetRole { .. } => refuse("only the owner can set roles")
                .hint("use honk role, or a token with the role admin"),
            Self::CreateMemory { .. } => refuse("only the owner can make the memory")
                .hint("use honk memory create, or a token with the role admin"),
            Self::CreateContent {} => refuse("only the owner can make the website content")
                .hint("use honk content create, or a token with the role admin"),
            Self::UpgradeContent {} => refuse("only the owner can upgrade the website content")
                .hint("use honk content upgrade, or a token with the role admin"),
            // They run later without this client, so a client can only try them.
            Self::RunSchedule { .. } => refuse("only the owner can run a scheduled action")
                .hint("use honk schedule --run, or a token with the role admin"),
            Self::SetTriggers { .. }
            | Self::SetSchedules { .. }
            | Self::SetTrigger { .. }
            | Self::SetSchedule { .. }
                if !is_dry =>
            {
                refuse("only the owner can save triggers and scheduled actions").hint(
                    "try it with dry_run, then give the owner the rule for: honk trigger, or \
                     honk schedule",
                )
            }
            Self::Purge { .. } | Self::KeepHistory { .. } | Self::RemoveHistory => {
                refuse("only the owner can remove a part of the history")
                    .hint("use the honk command, or a token with the role admin")
            }
            _ => return Ok(()),
        }
        .into())
    }

    /// Says if the change gives rights, or runs later without its client.
    fn is_rule(&self) -> bool {
        matches!(
            self,
            Self::SetRoles { .. }
                | Self::SetRole { .. }
                | Self::SetTriggers { .. }
                | Self::SetTrigger { .. }
                | Self::SetSchedules { .. }
                | Self::SetSchedule { .. }
        )
    }

    /// Returns `false` when the record does not have the values any more that the client read.
    fn is_current(&self, writer: &Writer<'_>) -> Result<bool> {
        match self {
            Self::Update { collection, id, expected: Some(expected), .. }
            | Self::Delete { collection, id, expected: Some(expected) } => {
                writer.is_same(collection, *id, expected)
            }
            _ => Ok(true),
        }
    }
}

impl Changes {
    /// Gives the changes the JSON that they come from, so that a number in a `json` field keeps all its
    /// digits. `names::check` must have looked at it.
    #[allow(dead_code, reason = "the fuzz target does not use it")]
    pub fn with_text(mut self, text: impl AsRef<[u8]> + Send + 'static) -> Self {
        self.text = Some(Box::new(text));
        self
    }

    /// Lets the changes read and write any number of records, for as long as they need. It is only for
    /// the owner at the computer of the file, because all other writers wait.
    #[allow(dead_code, reason = "the fuzz target does not use it")]
    pub fn without_limits(mut self) -> Self {
        self.has_no_limits = true;
        self
    }

    /// Sets the most memory for a change of the schema, an undo or a purge. Without it, this is
    /// [`MAX_MEMORY`].
    #[allow(dead_code, reason = "the fuzz target does not use it")]
    pub fn with_memory(mut self, bytes: u64) -> Self {
        self.max_memory = Some(bytes);
        self
    }

    /// Returns `true` when one of the changes can read or write all records of a collection. A client
    /// can run only one such request at a time, and it has a commit of its own.
    pub fn needs_turn(&self) -> bool {
        self.changes.iter().any(|change| match change.content() {
            Some(operation) => operation.is_long(),
            None => !change.is_for_records() && !change.is_note(),
        })
    }

    /// Says if a server needs the signature of a person for these changes.
    #[allow(dead_code, reason = "the fuzz target does not use it")]
    pub fn need_signature(&self) -> bool {
        !self.dry_run && self.changes.iter().any(Change::is_rule)
    }

    /// Says if one of the changes sets or removes roles.
    #[allow(dead_code, reason = "the fuzz target does not use it")]
    pub fn set_roles(&self) -> bool {
        let is_role =
            |change: &Change| matches!(change, Change::SetRoles { .. } | Change::SetRole { .. });
        self.changes.iter().any(is_role)
    }

    /// The roles that are in the database and that one of these changes removes.
    #[allow(dead_code, reason = "the fuzz target does not use it")]
    pub fn removed_roles(&self, catalog: &Catalog) -> Vec<String> {
        let is_removed = |role: &&Role| {
            self.changes.iter().any(|change| match change {
                Change::SetRoles { roles } => !roles.iter().any(|new| new.name == role.name),
                Change::SetRole { name, rule: None, .. } => *name == role.name,
                _ => false,
            })
        };
        catalog.roles.iter().filter(is_removed).map(|role| role.name.clone()).collect()
    }

    /// What these changes remove for ever, do to all records or permit, for the question before them. A dry run
    /// does nothing.
    #[allow(dead_code, reason = "the fuzz target does not use it")]
    pub fn losses(&self) -> Vec<String> {
        let for_all = |name: &str, rule: &str| {
            is_for_all(rule)
                .unwrap_or(false)
                .then(|| format!("- lets '{name}' change all records of a collection: {rule}"))
        };
        let loss = |change: &Change| match change {
            Change::Purge { collection, id } => {
                vec![format!("- removes {collection} {id} for ever")]
            }
            Change::KeepHistory { days: Some(days) } => {
                vec![format!("- removes the history that is older than {days} days")]
            }
            Change::RemoveHistory => vec!["- removes the complete history".into()],
            Change::EraseVersion(Operation::EraseVersion(old)) => {
                vec![format!("- removes version {} of the site for ever", old.version)]
            }
            Change::Run { action } if is_for_all(action).unwrap_or(false) => {
                vec![format!("- changes all records of a collection: {action}")]
            }
            Change::SetTrigger { name, rule: Some(rule), .. }
            | Change::SetSchedule { name, rule: Some(rule) } => {
                for_all(name, rule).into_iter().collect()
            }
            Change::SetTriggers { triggers, .. } => {
                triggers.iter().filter_map(|one| for_all(&one.name, &one.rule)).collect()
            }
            Change::SetSchedules { schedules } => {
                schedules.iter().filter_map(|one| for_all(&one.name, &one.rule)).collect()
            }
            Change::SetRole { name, .. } => {
                vec![format!("- changes what the role '{name}' permits")]
            }
            Change::SetRoles { .. } => vec!["- replaces all roles, and what they permit".into()],
            _ => Vec::new(),
        };
        let is_saved = |_: &&Change| !self.dry_run;
        self.changes.iter().filter(is_saved).flat_map(loss).collect()
    }

    /// Returns `true` when one of the changes runs an action, which can change very many records.
    fn has_run(&self) -> bool {
        let is_run =
            |change: &Change| matches!(change, Change::Run { .. } | Change::RunSchedule { .. });
        self.changes.iter().any(is_run)
    }

    /// Returns the name of an operation that is not for agents. They have others for the same work.
    #[allow(dead_code, reason = "the fuzz target does not use it")]
    pub fn not_for_agents(&self) -> Option<&'static str> {
        self.changes.iter().find_map(|change| match change {
            Change::Run { .. } => Some("run"),
            Change::RunSchedule { .. } => Some("run_schedule"),
            Change::SetTrigger { .. } => Some("set_trigger"),
            Change::SetSchedule { .. } => Some("set_schedule"),
            Change::SetRole { .. } => Some("set_role"),
            Change::EraseVersion(_) => Some("erase_version"),
            _ => None,
        })
    }

    /// Returns `true` when the changes need no place for new data.
    #[allow(dead_code, reason = "the fuzz target does not use it")]
    pub fn only_remove(&self) -> bool {
        let removes = |change: &Change| {
            matches!(
                change,
                Change::Delete { .. }
                    | Change::Forget(_)
                    | Change::Purge { .. }
                    | Change::KeepHistory { .. }
                    | Change::RemoveHistory
                    | Change::EraseVersion(_)
            )
        };
        // Without a change, the file can still get the answer to a key.
        self.dry_run || (!self.changes.is_empty() && self.changes.iter().all(removes))
    }

    /// Saves all changes, or none of them. Returns the answer as JSON.
    #[allow(dead_code, reason = "the fuzz target does not use it")]
    pub fn is_dry_run(&self) -> bool {
        self.dry_run
    }

    #[allow(dead_code, reason = "the fuzz target does not use it")]
    pub fn save(self, db: &Database, author: Author) -> Result<String> {
        self.save_as(db, author, Form::default())
    }

    /// The same with another form of the answer. With an exact one, the writer also refuses JSON
    /// numbers for decimals.
    pub fn save_as(mut self, db: &Database, author: Author, form: Form) -> Result<String> {
        if self.dry_run {
            return self.show(db, &author, form);
        }
        if self.needs_vectors(db, &author)? {
            self.add_vectors(&author)?;
        }
        let has_role = author.sight.access.is_some();
        let is_alone = self.needs_turn();
        let save = move |writer: &mut Writer<'_>| {
            let mut saved = self.count_time(|| self.apply(writer, &author, form))?;
            let defaults = saved.defaults_json(writer.catalog(), form)? + &self.note();
            Ok((saved, defaults))
        };
        let (saved, defaults) = commit(db, is_alone, save)?;
        Ok(saved.json(&defaults, form, has_role))
    }

    /// The member of a saved answer that tells the steps after a purge, or nothing.
    fn note(&self) -> String {
        let purges =
            |change: &Change| matches!(change, Change::Purge { .. } | Change::RemoveHistory);
        if self.changes.iter().any(purges) {
            format!(r#","note":"{AFTER_PURGE}""#)
        } else {
            String::new()
        }
    }

    /// Adds the time of one run. The changes of others in the same commit can make this one run again,
    /// and all its runs together have one limit. The time of the others does not count here.
    fn count_time<T>(&self, run: impl FnOnce() -> T) -> T {
        let start = Instant::now();
        let result = run();
        self.spent.set(self.spent.get().saturating_add(start.elapsed()));
        result
    }

    /// Starts a run with the limits of these changes.
    fn start<'a>(
        &self,
        writer: &mut Writer<'_>,
        author: &'a Author,
        form: Form,
    ) -> Result<Run<'a>> {
        let mut run = Run::start(writer, author, self.reason.as_deref(), form)?;
        run.is_dry = self.dry_run;
        if self.has_no_limits && !self.has_run() {
            writer.limit_work(u64::MAX, None);
            writer.limit_rules(Duration::MAX);
            return Ok(run);
        }
        writer.limit_time(self.spent.get(), MAX_TIME);
        if self.needs_turn() {
            writer.limit_memory(self.max_memory.unwrap_or(MAX_MEMORY));
        }
        Ok(run)
    }

    /// Returns each record before and after the changes, and saves nothing.
    fn show(&self, db: &Database, author: &Author, form: Form) -> Result<String> {
        db.dry_run_for(&author.sight, |before, writer| {
            let saved = self.apply(writer, author, form)?;
            let state = |record| {
                if let Some(fields) = record { State::Record(fields) } else { State::Absent }
            };
            let runs = saved.ran.iter().chain(&saved.triggers);
            let of_triggers = runs.flat_map(|run| &run.changed);
            let of_triggers =
                of_triggers.flat_map(|(name, ids)| ids.iter().map(move |id| (name.clone(), *id)));
            let touched: Vec<_> = saved.records.iter().cloned().chain(of_triggers).collect();
            let mut seen = HashSet::new();
            let mut lines = Lines::within(form.max);
            let mut encoder = Encoder::new(writer.catalog(), form);
            for (collection, id) in touched.iter().filter(|record| seen.insert(*record)) {
                // An undo can touch very many records.
                writer.check_stop()?;
                // A new collection has no earlier state, and a renamed one had another name.
                let old = match before.catalog().same_collection(writer.catalog(), collection) {
                    Some(same) => writer
                        .full_record_before(before, &same.name, *id)?
                        .map(|record| saved.renames.with_new_names(&same.name, record)),
                    None => None,
                };
                let mut new = writer.full_record(collection, *id)?;
                if old.is_none() && new.is_none() {
                    continue;
                }
                // The next id and number tell how many records there are, also the hidden ones.
                let is_counted = old.is_none() && author.sight.access.is_some();
                if let Some(new) = new.as_mut().filter(|_| is_counted) {
                    let counting = writer.counting_fields(collection)?;
                    new.retain(|(name, _)| !counting.contains(name));
                }
                let id = (!is_counted).then_some(*id);
                let line = difference(&mut encoder, collection, id, state(old), state(new))?;
                lines.add(line, MAX_SHOWN);
            }
            let records = &lines.answer("records")[1..];
            let triggers = match saved.triggers.as_slice() {
                [] => String::new(),
                _ if author.sight.access.is_some() => String::new(),
                runs => format!(r#""triggers":{},"#, runs_json(runs, form)),
            };
            let types = encoder.types();
            let mut schema = added::members(&saved.added, true, author.is_owner)
                + &saved.renames.members(true, author.is_owner);
            if !saved.changed_roles.is_empty() {
                let roles = serde_json::json!(saved.changed_roles);
                schema.push_str(&format!(r#""roles_changed":{roles},"#));
            }
            if saved.keeps_schema {
                schema.push_str(SCHEMA_KEPT);
                schema.push(',');
            }
            let notes = notes::member(&saved.notes, form, true)
                + &ran_member(&saved.ran, form)
                + &content::member(&saved.content);
            Ok(format!(
                r#"{{"committed":false,"dry_run":true{notes},{types}{triggers}{schema}{records}"#
            ))
        })
    }

    fn apply(&self, writer: &mut Writer<'_>, author: &Author, form: Form) -> Result<Saved> {
        let run = self.start(writer, author, form)?;
        self.run_all(run, writer)
    }

    fn run_all(&self, mut run: Run<'_>, writer: &mut Writer<'_>) -> Result<Saved> {
        // First the rights and the formats for all of them. The result comes later, because
        // earlier changes of this request can change the same record.
        let mut has_new_names = false;
        for (i, change) in self.changes.iter().enumerate() {
            // The names after a rename do not exist yet. Then the change itself compares the values.
            if has_new_names {
                run.check_form(writer, i, change)?;
            } else {
                run.check(writer, i, change)?;
            }
            has_new_names |= change.is_rename();
        }
        if self.has_run() && self.changes.len() > 1 {
            // Each run has the full limits, so several of them would have no limit together.
            let error = InputError::new("an action must be the only change of a request");
            return Err(error.hint("put a ; between two actions of one run").into());
        }
        let parts = OnceCell::new();
        let part = |i: usize| {
            let parts: &Vec<&[u8]> = parts.get_or_init(|| {
                let text = self.text.as_ref().map(|text| (**text).as_ref());
                let list = text.and_then(|text| exact::member(text, "changes"));
                list.map(|list| exact::values(list).collect()).unwrap_or_default()
            });
            parts.get(i).copied()
        };
        for (i, change) in self.changes.iter().enumerate() {
            let texts = change.texts(writer, || part(i));
            if let Err(error) = run.add_with_own(writer, i, change, &[], &texts) {
                if is_old(&error) {
                    let mut rest = self.changes.iter().enumerate().skip(i + 1);
                    rest.try_for_each(|(i, change)| run.check_rest(writer, i, change))?;
                }
                return Err(error);
            }
        }
        run.end(writer)
    }
}

/// Runs changes one after the other in a transaction.
pub struct Run<'a> {
    author: &'a Author,
    form: Form,
    pub is_dry: bool,
    saved: Saved,
    has_begun: bool,
    /// The changes of the website content.
    content: Option<Batch>,
}

impl<'a> Run<'a> {
    pub fn start(
        writer: &mut Writer<'_>,
        author: &'a Author,
        reason: Option<&str>,
        form: Form,
    ) -> Result<Self> {
        author.check_rights()?;
        if form.is_exact {
            writer.refuse_inexact();
        }
        writer.sign(&author.name, reason);
        writer.limit_for(&author.sight)?;
        if !author.is_owner {
            writer.keep_roles();
        }
        writer.limit_triggers(TRIGGER_TIME);
        writer.limit_rules(RULE_TIME);
        writer.limit_work(MAX_WORK, Some(MAX_TIME));
        writer.stop_when(&author.stops);
        Ok(Self {
            author,
            form,
            is_dry: false,
            saved: Saved::default(),
            has_begun: false,
            content: None,
        })
    }

    /// The same, but the result has only counts.
    #[allow(dead_code, reason = "the fuzz target does not use it")]
    pub fn count(mut self) -> Self {
        self.saved.only_counts = true;
        self
    }

    /// Looks at the right to compare the record with earlier values, and at these values.
    pub fn check(&self, writer: &Writer<'_>, i: usize, change: &Change) -> Result<()> {
        self.check_form(writer, i, change)?;
        change.is_current(writer).map(drop).map_err(|error| at(error, i))
    }

    /// Looks at the parts of a change that need no record.
    fn check_form(&self, writer: &Writer<'_>, i: usize, change: &Change) -> Result<()> {
        let is_load = self.saved.only_counts;
        if !is_load && matches!(change, Change::Insert { label: Some(_), .. }) {
            return Err(at(InputError::new("ref works only in /v1/load").into(), i));
        }
        if change.has_expected() && !self.form.is_exact {
            // A number of JSON can have other digits than the value that the client read.
            let error = "expected works only in /v1/write and in the MCP tool write";
            return Err(at(InputError::new(error).into(), i));
        }
        writer.check_work().map_err(|error| at(error, i))
    }

    /// Looks at the right to do a change that does not run any more, because an earlier one has old
    /// values. A missing right is more important. This reads no record.
    pub fn check_rest(&self, writer: &Writer<'_>, i: usize, change: &Change) -> Result<()> {
        if self.author.sight.access.is_some() {
            return self.check_right(writer, i, change);
        }
        // An earlier change could have made the collection, so its name is not an error here.
        change.check_client(self.author, self.is_dry).map_err(|error| at(error, i))
    }

    /// Does a change. The links in the fields `own` can go to records that the client added before, and
    /// `texts` comes from [`Change::texts`]. Returns the id of a new record. After an error, the caller
    /// must not do another change or save this one.
    pub fn add_with_own(
        &mut self,
        writer: &mut Writer<'_>,
        i: usize,
        change: &Change,
        own: &[String],
        texts: &JsonTexts,
    ) -> Result<Option<u64>> {
        // The first change always starts, because nobody can split it. A change of the schema and an
        // undo look at the limits themselves, for each record.
        if std::mem::replace(&mut self.has_begun, true) {
            writer.check_work().map_err(|error| at(error, i))?;
        }
        let mut new = None;
        let Self { author, saved, is_dry, content, .. } = self;
        let is_current = change.is_current(writer).map_err(|error| at(error, i))?;
        // Without names, this forgets the ones of the change before.
        let names = change.reuse_names();
        let allowed = change.check_client(author, *is_dry).and_then(|()| writer.reuse_names(names));
        saved.renames.has_reused |= !names.is_empty();
        let result = match change {
            _ if allowed.is_err() => allowed,
            Change::CreateCollection {
                collection,
                fields,
                checks,
                computed,
                unique_together,
                ..
            } => writer
                .create_collection(collection, fields.clone())
                .and_then(|()| writer.set_computed(collection, computed.clone()))
                .and_then(|()| writer.set_checks(collection, checks.clone()))
                .and_then(|()| writer.set_unique_together(collection, unique_together.clone())),
            Change::RenameField { collection, field, to, .. } => {
                writer.rename_field(collection, field, to).map(|renamed| saved.rename(renamed))
            }
            Change::RenameCollection { collection, to, .. } => {
                writer.rename_collection(collection, to).map(|renamed| saved.rename(renamed))
            }
            Change::SetUniqueTogether { collection, unique_together } => {
                writer.set_unique_together(collection, unique_together.clone())
            }
            Change::SetComputed { collection, computed, .. } => {
                writer.set_computed(collection, computed.clone())
            }
            Change::SetChecks { collection, checks } => {
                writer.set_checks(collection, checks.clone())
            }
            Change::SetRoles { roles } => writer.set_roles(roles.clone()),
            Change::SetSchedules { schedules } => {
                let tried = if *is_dry { schedules.as_slice() } else { &[] };
                writer.set_schedules(schedules.clone()).and_then(|()| {
                    tried.iter().try_for_each(|s| writer.try_schedule(&s.name).map(drop))
                })
            }
            Change::SetTriggers { collection, triggers } => {
                writer.set_triggers(collection, triggers.clone())
            }
            Change::SetTrigger { collection, name, rule } => {
                writer.set_trigger(collection, name, rule.as_deref())
            }
            Change::SetSchedule { name, rule } => {
                writer.set_schedule(name, rule.as_deref()).and_then(|()| {
                    if *is_dry && rule.is_some() {
                        writer.try_schedule(name).map(drop)
                    } else {
                        Ok(())
                    }
                })
            }
            Change::SetRole { name, rule, expected } => {
                let now = writer.catalog().roles.iter().find(|role| role.name == *name);
                if now.map(|role| &role.rule) == expected.as_ref() {
                    writer.set_role(name, rule.as_deref())
                } else {
                    let error = InputError::new(format!("the role '{name}' has another rule now"));
                    Err(error.code(ErrorCode::RecordChanged).hint("read it again").into())
                }
            }
            Change::RunSchedule { name } => writer.try_schedule(name).map(drop),
            Change::AddFields { collection, fields, fill, roles_can_use, .. } => writer
                .add_fields(collection, fields.clone(), fill)
                .map(|fields| saved.added.push(Added::new(i, fields, *roles_can_use))),
            Change::CreateIndex { collection, field } => writer.create_index(collection, field),
            Change::SetRules {
                collection,
                field,
                required,
                unique,
                default,
                default_expression,
            } => {
                let rules = Rules {
                    required: *required,
                    unique: *unique,
                    default: default.clone(),
                    default_expression: default_expression.clone(),
                };
                writer.set_rules(collection, field, rules)
            }
            Change::SetNumbers { collection, field, auto } => {
                writer.set_numbers(collection, field, auto.as_deref())
            }
            Change::SetCurrency { collection, field, currency } => {
                writer.set_currency(collection, field, currency)
            }
            Change::SetChoices { collection, field, choices, replace } => {
                writer.set_choices(collection, field, choices, replace)
            }
            Change::Insert { collection, record, .. } => {
                insert(writer, collection, record, own, texts, saved).map(|id| new = Some(id))
            }
            Change::Update { collection, id, record, .. } => {
                saved.touch(collection, *id);
                saved.answer.updated += 1;
                writer.update_with_own(collection, *id, record, own, texts)
            }
            Change::Delete { collection, id, .. } => {
                saved.touch(collection, *id);
                saved.answer.deleted += 1;
                writer.delete(collection, *id)
            }
            Change::Run { action } => writer.run_action(action).map(|run| saved.ran.push(run)),
            Change::Undo { change } => writer.undo(*change).map(|undone| {
                *saved.undone_records.get_or_insert_default() += undone.records.len();
                saved.records.extend(undone.records);
                saved.keeps_schema |= undone.keeps_schema;
            }),
            Change::Purge { collection, id } => {
                saved.records.push((collection.clone(), *id));
                writer.purge(collection, *id)
            }
            Change::KeepHistory { days } => writer.set_history(Some(History { days: *days })),
            Change::RemoveHistory => writer.set_history(None),
            Change::SetTimeZone { zone } => {
                Zone::find(zone).map_err(Error::from).and_then(|zone| writer.set_zone(zone))
            }
            Change::CreateMemory { collection } => writer.create_memory(collection.as_deref()),
            Change::CreateContent {} => honk_content::create(writer),
            Change::UpgradeContent {} => {
                honk_content::upgrade(writer).map(|done| saved.content.push(done))
            }
            Change::Remember(note) => note.save(writer, author.is_owner).map(|note| {
                saved.touch_note(writer, note.id);
                saved.notes.push(note);
            }),
            Change::Forget(note) => {
                saved.touch_note(writer, note.id);
                writer.forget(note.id, Some(note.version), author.is_owner)
            }
            _ => match change.content() {
                Some(operation) => content
                    .get_or_insert_with(|| Batch::new(&author.name, *is_dry))
                    .run(writer, operation)
                    .map(|done| saved.content.push(done)),
                None => Ok(()),
            },
        };
        let result = if is_current { result } else { refuse_old(result) };
        // Before the next change, whose answer or error could tell a name in a rule.
        let result =
            result.and_then(|()| match change.is_for_records() || change.content().is_some() {
                true => Ok(()),
                false => writer.check_broken_roles(),
            });
        result.map_err(|error| at(error, i))?;
        Ok(new)
    }

    pub fn end(self, writer: &mut Writer<'_>) -> Result<Saved> {
        let Self { author, mut saved, is_dry, .. } = self;
        let changed = if saved.added.is_empty() { Vec::new() } else { writer.roles_changed()? };
        for added in &mut saved.added {
            let i = added.change;
            added.find_roles(writer).map_err(|error| at(error, i))?;
            if !is_dry {
                added.check_yes(author.is_owner, &changed).map_err(|error| at(error, i))?;
            }
        }
        if author.sight.access.is_none() && !saved.only_counts {
            // They name records that a role can hide.
            saved.triggers = writer.trigger_runs().to_vec();
        }
        if is_dry && author.is_owner {
            saved.changed_roles = writer.changed_roles()?;
        }
        saved.renames.is_first = writer.is_first_old_name();
        saved.answer.change = writer.change_number()?;
        saved.is_for_owner = author.is_owner;
        Ok(saved)
    }
}
