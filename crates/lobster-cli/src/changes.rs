//! The list of changes that an agent or a client sends as JSON.

use std::collections::HashSet;
use std::time::Duration;

use lobster_core::{
    Access, Check, Computed, Database, Error, ErrorCode, Field, History, InputError, Replace,
    Result, Role, Rules, Schedule, State, Trigger, TriggerRun, Writer, Zone,
};
use serde::Deserialize;
use serde_json::{Map, Value as Json};

use super::history::{Form, Lines, difference};

/// A dry run shows at most this many records, so a large change gives a short answer.
const MAX_SHOWN: usize = 100;
/// The most bytes of the defaults in an answer.
const MAX_DEFAULTS: usize = 1 << 20;
/// The triggers of one request can use this time. All other writers wait for it.
pub const TRIGGER_TIME: Duration = Duration::from_secs(5);

/// Who sends the changes. The history shows the name.
#[derive(Clone)]
pub struct Author {
    pub name: String,
    /// Can also remove a record for ever, and change how long the history stays.
    pub is_owner: bool,
    /// The role that limits the changes to some records.
    pub access: Option<Access>,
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
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Change {
    CreateCollection {
        collection: String,
        fields: Vec<Field>,
        #[serde(default)]
        checks: Vec<Check>,
        #[serde(default)]
        computed: Vec<Computed>,
        #[serde(default)]
        unique_together: Vec<Vec<String>>,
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
        record: Map<String, Json>,
    },
    Update {
        collection: String,
        id: u64,
        record: Map<String, Json>,
    },
    Delete {
        collection: String,
        id: u64,
    },
    /// Takes back an earlier change.
    Undo {
        change: u64,
    },
    /// Deletes a record and all its states in the history.
    Purge {
        collection: String,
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
}

/// What the writes added.
#[derive(Default)]
struct Saved {
    /// The number of the change in the history.
    change: Option<u64>,
    /// The records that the changes name, each one time.
    records: Vec<(String, u64)>,
    ids: Vec<u64>,
    /// For each new record that got default values or a number: its id and these values.
    defaults: Vec<Json>,
    triggers: Vec<TriggerRun>,
}

fn insert(
    writer: &mut Writer<'_>,
    collection: &str,
    record: &Map<String, Json>,
    saved: &mut Saved,
    form: Form,
) -> Result<()> {
    let id = writer.insert_json(collection, record)?;
    saved.ids.push(id);
    saved.records.push((collection.to_owned(), id));
    let mut defaults = Map::new();
    for (name, value) in writer.defaults_of(collection, id, |name| record.contains_key(name))? {
        defaults.insert(name, serde_json::from_str(&form.value(&value)).unwrap_or_default());
    }
    if defaults.is_empty() {
        return Ok(());
    }
    let shown: Map<_, _> = [("id".to_owned(), form.id(id))].into_iter().chain(defaults).collect();
    saved.defaults.push(shown.into());
    Ok(())
}

fn runs_json(runs: &[TriggerRun], form: Form) -> Json {
    let one = |run: &TriggerRun| {
        let ids = |ids: &Vec<u64>| ids.iter().map(|id| form.id(*id)).collect::<Json>();
        let changed: Map<_, _> =
            run.changed.iter().map(|(name, list)| (name.clone(), ids(list))).collect();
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
    runs.iter().map(one).collect()
}

impl Change {
    fn is_for_records(&self) -> bool {
        matches!(self, Self::Insert { .. } | Self::Update { .. } | Self::Delete { .. })
    }
}

impl Changes {
    /// Returns `true` when the changes need no place for new data.
    #[allow(dead_code, reason = "the fuzz target does not use it")]
    pub fn only_remove(&self) -> bool {
        let removes = |change: &Change| {
            matches!(
                change,
                Change::Delete { .. }
                    | Change::Purge { .. }
                    | Change::KeepHistory { .. }
                    | Change::RemoveHistory
            )
        };
        self.dry_run || self.changes.iter().all(removes)
    }

    /// Saves all changes, or none of them. Returns the answer as JSON.
    #[allow(dead_code, reason = "the fuzz target does not use it")]
    pub fn is_dry_run(&self) -> bool {
        self.dry_run
    }

    pub fn save(self, db: &Database, author: Author) -> Result<String> {
        self.save_as(db, author, Form::default())
    }

    pub fn save_as(self, db: &Database, author: Author, form: Form) -> Result<String> {
        if self.dry_run {
            return self.show(db, &author, form);
        }
        // The number tells how much others write, and a trigger can touch hidden records.
        let has_role = author.access.is_some();
        let mut saved = db.change(move |writer| self.apply(writer, &author, form))?;
        let ids: Vec<_> = saved.ids.iter().map(|id| form.id(*id)).collect();
        let mut answer = serde_json::json!({ "committed": true, "inserted_ids": ids });
        if let Some(change) = saved.change.filter(|_| !has_role) {
            answer["change"] = change.into();
        }
        // The caller did not write these values, so it must see them.
        let mut left = MAX_DEFAULTS;
        let count = saved.defaults.iter().take_while(|record| {
            let size = record.to_string().len();
            left = left.saturating_sub(size);
            left > 0
        });
        let count = count.count();
        if count < saved.defaults.len() {
            answer["defaults_complete"] = false.into();
            saved.defaults.truncate(count);
        }
        if !saved.defaults.is_empty() {
            answer["defaults"] = saved.defaults.into();
        }
        if !saved.triggers.is_empty() && !has_role {
            answer["triggers"] = runs_json(&saved.triggers, form);
        }
        Ok(answer.to_string())
    }

    /// Returns each record before and after the changes, and saves nothing.
    fn show(&self, db: &Database, author: &Author, form: Form) -> Result<String> {
        db.dry_run_as(author.access.as_ref(), |before, writer| {
            let saved = self.apply(writer, author, form)?;
            let state = |record| {
                if let Some(fields) = record { State::Record(fields) } else { State::Absent }
            };
            let mut touched = saved.records;
            for (collection, ids) in saved.triggers.iter().flat_map(|run| &run.changed) {
                touched.extend(ids.iter().map(|id| (collection.clone(), *id)));
            }
            let mut seen = HashSet::new();
            let mut lines = Lines::within(form.max);
            for (collection, id) in touched.iter().filter(|record| seen.insert(*record)) {
                // A new collection has no earlier state.
                let is_old = before.catalog().collection(collection).is_ok();
                let old = if is_old { before.full_record(collection, *id)? } else { None };
                let new = writer.full_record(collection, *id)?;
                if old.is_none() && new.is_none() {
                    continue;
                }
                lines.add(difference(collection, *id, state(old), state(new), form), MAX_SHOWN);
            }
            let records = &lines.answer("records")[1..];
            let triggers = match saved.triggers.as_slice() {
                [] => String::new(),
                _ if author.access.is_some() => String::new(),
                runs => format!(r#""triggers":{},"#, runs_json(runs, form)),
            };
            Ok(format!(r#"{{"committed":false,"dry_run":true,{triggers}{records}"#))
        })
    }

    fn apply(&self, writer: &mut Writer<'_>, author: &Author, form: Form) -> Result<Saved> {
        writer.sign(&author.name, self.reason.as_deref());
        if let Some(access) = &author.access {
            writer.limit_to(access)?;
        }
        if !author.is_owner {
            writer.keep_roles();
        }
        writer.limit_triggers(TRIGGER_TIME);
        let mut saved = Saved::default();
        for (i, change) in self.changes.iter().enumerate() {
            let result = match change {
                // The writer refuses these too, but only at the end, after errors with data.
                _ if author.access.is_some() && !change.is_for_records() => {
                    let error = "a client with a role can only insert, update and delete records";
                    Err(InputError::new(error).code(ErrorCode::NotAllowed).into())
                }
                Change::CreateCollection {
                    collection,
                    fields,
                    checks,
                    computed,
                    unique_together,
                } => writer
                    .create_collection(collection, fields.clone())
                    .and_then(|()| writer.set_computed(collection, computed.clone()))
                    .and_then(|()| writer.set_checks(collection, checks.clone()))
                    .and_then(|()| writer.set_unique_together(collection, unique_together.clone())),
                Change::SetUniqueTogether { collection, unique_together } => {
                    writer.set_unique_together(collection, unique_together.clone())
                }
                Change::SetComputed { collection, computed } => {
                    writer.set_computed(collection, computed.clone())
                }
                Change::SetChecks { collection, checks } => {
                    writer.set_checks(collection, checks.clone())
                }
                // They run later without this client, so a client can only try them.
                Change::SetRoles { .. } if !author.is_owner => {
                    let error =
                        InputError::new("only the owner can set roles").code(ErrorCode::NotAllowed);
                    Err(error.hint("use lobster role, or a token with the role admin").into())
                }
                Change::SetRoles { roles } => writer.set_roles(roles.clone()),
                Change::SetTriggers { .. } | Change::SetSchedules { .. }
                    if !(author.is_owner || self.dry_run) =>
                {
                    Err(InputError::new("only the owner can save triggers and scheduled actions")
                        .code(ErrorCode::NotAllowed)
                        .hint(
                            "try it with dry_run, then give the owner the rule for: lobster \
                             trigger, or lobster schedule",
                        )
                        .into())
                }
                Change::SetSchedules { schedules } => {
                    let tried = if self.dry_run { schedules.as_slice() } else { &[] };
                    writer.set_schedules(schedules.clone()).and_then(|()| {
                        tried.iter().try_for_each(|s| writer.try_schedule(&s.name).map(drop))
                    })
                }
                Change::SetTriggers { collection, triggers } => {
                    writer.set_triggers(collection, triggers.clone())
                }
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
                Change::Insert { collection, record } => {
                    insert(writer, collection, record, &mut saved, form)
                }
                Change::Update { collection, id, record } => {
                    saved.records.push((collection.clone(), *id));
                    writer.update_json(collection, *id, record)
                }
                Change::Delete { collection, id } => {
                    saved.records.push((collection.clone(), *id));
                    writer.delete(collection, *id)
                }
                Change::Undo { change } => {
                    writer.undo(*change).map(|records| saved.records.extend(records))
                }
                Change::Purge { .. } | Change::KeepHistory { .. } | Change::RemoveHistory
                    if !author.is_owner =>
                {
                    Err(InputError::new("only the owner can remove a part of the history")
                        .code(ErrorCode::NotAllowed)
                        .hint("use the lobster command, or a token with the role admin")
                        .into())
                }
                Change::Purge { collection, id } => {
                    saved.records.push((collection.clone(), *id));
                    writer.purge(collection, *id)
                }
                Change::KeepHistory { days } => writer.set_history(Some(History { days: *days })),
                Change::RemoveHistory => writer.set_history(None),
                Change::SetTimeZone { zone } => {
                    Zone::find(zone).map_err(Error::from).and_then(|zone| writer.set_zone(zone))
                }
            };
            result.map_err(|error| match error {
                Error::Input(input) => input.in_change(i as u32 + 1).into(),
                other => other,
            })?;
        }
        if author.access.is_none() {
            // They name records that a role can hide.
            saved.triggers = writer.trigger_runs().to_vec();
        }
        saved.change = writer.change_number()?;
        Ok(saved)
    }
}
