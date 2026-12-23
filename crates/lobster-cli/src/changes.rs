//! The list of changes that an agent or a client sends as JSON.

use lobster_core::{Database, Error, Field, Result, Writer};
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
    CreateCollection { collection: String, fields: Vec<Field> },
    CreateIndex { collection: String, field: String },
    Insert { collection: String, record: Map<String, Json> },
    Update { collection: String, id: u64, record: Map<String, Json> },
    Delete { collection: String, id: u64 },
}

impl Changes {
    /// Saves all changes, or none of them. Returns the answer as JSON.
    pub fn save(self, db: &Database) -> Result<String> {
        let ids = db.change(move |writer| self.apply(writer))?;
        Ok(serde_json::json!({ "committed": true, "inserted_ids": ids }).to_string())
    }

    /// Returns the ids of the new records.
    fn apply(&self, writer: &mut Writer<'_>) -> Result<Vec<u64>> {
        let mut ids = Vec::new();
        for (i, change) in self.changes.iter().enumerate() {
            let result = match change {
                Change::CreateCollection { collection, fields } => {
                    writer.create_collection(collection, fields.clone())
                }
                Change::CreateIndex { collection, field } => writer.create_index(collection, field),
                Change::Insert { collection, record } => {
                    writer.insert_json(collection, record).map(|id| ids.push(id))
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
        Ok(ids)
    }
}
