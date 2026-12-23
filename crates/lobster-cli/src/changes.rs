//! The list of changes that an agent or a client sends as JSON.

use std::collections::HashSet;

use lobster_core::{
    Check, Computed, Database, Error, Field, FullRecord, Replace, Result, Value, Writer,
    write_json_text,
};
use serde::Deserialize;
use serde_json::{Map, Value as Json};

/// A dry run shows at most this many records and bytes, so a large change gives a short answer.
const MAX_SHOWN: usize = 100;
const MAX_SHOWN_BYTES: usize = 256 << 10;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Changes {
    changes: Vec<Change>,
    /// Checks and shows the changes, but does not save them.
    #[serde(default)]
    dry_run: bool,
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
}

/// What the writes added.
#[derive(Default)]
struct Saved {
    ids: Vec<u64>,
    /// For each new record that got default values or a number: its id and these values.
    defaults: Vec<Json>,
}

fn insert(
    writer: &mut Writer<'_>,
    collection: &str,
    record: &Map<String, Json>,
    saved: &mut Saved,
) -> Result<()> {
    let mut defaults = Map::new();
    for field in &writer.catalog().collection(collection)?.fields {
        if let Some(value) = &field.default
            && !record.contains_key(&field.name)
        {
            let value = match field.default_now()? {
                now @ (Value::Date(_) | Value::Timestamp(_)) => now.to_string().into(),
                _ => value.clone(),
            };
            defaults.insert(field.name.clone(), value);
        }
    }
    let complete = record.clone().into_iter().chain(defaults.clone()).collect();
    let id = writer.insert_json(collection, &complete)?;
    saved.ids.push(id);
    let numbers = writer.numbers_of(collection, id)?;
    defaults.extend(numbers.into_iter().map(|(field, number)| (field, number.into())));
    if defaults.is_empty() {
        return Ok(());
    }
    let shown: Map<_, _> = [("id".to_owned(), id.into())].into_iter().chain(defaults).collect();
    saved.defaults.push(shown.into());
    Ok(())
}

impl Changes {
    /// Saves all changes, or none of them. Returns the answer as JSON.
    pub fn save(self, db: &Database) -> Result<String> {
        if self.dry_run {
            return self.show(db);
        }
        let saved = db.change(move |writer| self.apply(writer))?;
        let mut answer = serde_json::json!({ "committed": true, "inserted_ids": saved.ids });
        // The caller did not write these values, so it must see them.
        if !saved.defaults.is_empty() {
            answer["defaults"] = saved.defaults.into();
        }
        Ok(answer.to_string())
    }

    /// Returns each record before and after the changes, and saves nothing.
    fn show(&self, db: &Database) -> Result<String> {
        db.dry_run(|before, writer| {
            let saved = self.apply(writer)?;
            let (mut shown, mut more) = (Vec::new(), 0);
            let mut bytes = 0;
            for (collection, id) in self.records(&saved.ids) {
                // A new collection has no earlier state.
                let is_old = before.catalog().collection(collection).is_ok();
                let old = if is_old { before.full_record(collection, id)? } else { None };
                let Some(text) =
                    difference(collection, id, old, writer.full_record(collection, id)?)
                else {
                    continue;
                };
                if shown.len() == MAX_SHOWN || bytes + text.len() > MAX_SHOWN_BYTES {
                    more += 1;
                    continue;
                }
                bytes += text.len();
                shown.push(text);
            }
            let shown = shown.join(",");
            Ok(format!(
                r#"{{"committed":false,"dry_run":true,"records":[{shown}],"more_records":{more}}}"#
            ))
        })
    }

    /// The records that the changes name, each one time and in the order of the changes.
    fn records<'c>(&'c self, inserted: &[u64]) -> Vec<(&'c str, u64)> {
        let mut inserted = inserted.iter().copied();
        let mut seen = HashSet::new();
        let name = |change: &'c Change| match change {
            Change::Insert { collection, .. } => Some((collection.as_str(), inserted.next()?)),
            Change::Update { collection, id, .. } | Change::Delete { collection, id } => {
                Some((collection.as_str(), *id))
            }
            _ => None,
        };
        self.changes.iter().filter_map(name).filter(|record| seen.insert(*record)).collect()
    }

    fn apply(&self, writer: &mut Writer<'_>) -> Result<Saved> {
        let mut saved = Saved::default();
        for (i, change) in self.changes.iter().enumerate() {
            let result = match change {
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
                Change::CreateIndex { collection, field } => writer.create_index(collection, field),
                Change::SetRules { collection, field, required, unique, default } => {
                    writer.set_rules(collection, field, *required, *unique, default.clone())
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
                    insert(writer, collection, record, &mut saved)
                }
                Change::Update { collection, id, record } => {
                    writer.update_json(collection, *id, record)
                }
                Change::Delete { collection, id } => writer.delete(collection, *id),
            };
            result.map_err(|error| match error {
                Error::Input(mut input) => {
                    input.message =
                        format!("change {}: {}; nothing was saved", i + 1, input.message);
                    Error::Input(input)
                }
                other => other,
            })?;
        }
        Ok(saved)
    }
}

/// A record before and after a change, as JSON. A changed record has only the fields that differ.
/// Returns `None` when the record is in neither state.
fn difference(
    collection: &str,
    id: u64,
    before: Option<FullRecord>,
    after: Option<FullRecord>,
) -> Option<String> {
    if before.is_none() && after.is_none() {
        return None;
    }
    let (mut before, mut after) = (before.map(as_json), after.map(as_json));
    if let (Some(before), Some(after)) = (&mut before, &mut after) {
        let old: HashSet<_> = before.iter().cloned().collect();
        let new: HashSet<_> = after.iter().cloned().collect();
        before.retain(|field| !new.contains(field));
        after.retain(|field| !old.contains(field));
    }
    let object = |fields: Option<Vec<(String, String)>>| {
        let Some(fields) = fields else { return "null".to_owned() };
        let fields: Vec<_> =
            fields.iter().map(|(name, value)| format!("{}:{value}", quoted(name))).collect();
        format!("{{{}}}", fields.join(","))
    };
    let (collection, before, after) = (quoted(collection), object(before), object(after));
    Some(format!(r#"{{"collection":{collection},"id":{id},"before":{before},"after":{after}}}"#))
}

/// The name and the JSON text of each value. A decimal as a JSON number type could lose digits.
fn as_json(record: FullRecord) -> Vec<(String, String)> {
    let text = |value: Value<'_>| {
        let mut out = String::new();
        value.write_json(&mut out);
        out
    };
    record.into_iter().map(|(name, value)| (name, text(value))).collect()
}

fn quoted(text: &str) -> String {
    let mut out = String::new();
    write_json_text(text, &mut out);
    out
}
