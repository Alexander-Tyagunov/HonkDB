//! The list of changes that an agent or a client sends as JSON.

use lobster_core::{Check, Computed, Database, Error, Field, Replace, Result, Value, Writer};
use serde::Deserialize;
use serde_json::{Map, Value as Json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Changes {
    changes: Vec<Change>,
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
        let saved = db.change(move |writer| self.apply(writer))?;
        let mut answer = serde_json::json!({ "committed": true, "inserted_ids": saved.ids });
        // The caller did not write these values, so it must see them.
        if !saved.defaults.is_empty() {
            answer["defaults"] = saved.defaults.into();
        }
        Ok(answer.to_string())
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
