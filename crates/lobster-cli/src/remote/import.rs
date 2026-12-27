//! `lobster import` into a database on another computer.
//!
//! This program reads the file and makes the changes. The server checks them and saves them with the
//! rights of the token. All records are one transaction. A large import needs an earlier request for the new
//! collections, fields and indexes.

use std::collections::{HashMap, HashSet};
use std::io::BufRead;

use anyhow::{Context, Result, bail, ensure};
use lobster_core::{Catalog, ID};
use lobster_import::{Existing, Recipe, Tab};
use serde_json::{Value as Json, json};

use super::client::Client;
use crate::web::files::{Keys, Records, Schema, changes};
use crate::web::sizes::Sizes;
use crate::web::transfer::Ready;
use crate::web::upstream::Call;
use crate::{field, term};

const REASON: &str = "import of a file";
/// The bytes of the ids and values that links and updates need.
const MOST_KEYS: u64 = 1 << 30;

/// The collections that the token can see.
pub fn schema(client: &mut Client) -> Result<Schema> {
    let schema: Schema = serde_json::from_str(&client.get(Call::Schema, b"")?)
        .context("the database server did not describe the schema")?;
    ensure!(schema.can_write(), "this token can only read");
    Ok(schema)
}

/// Imports the tabs. The recipe already has the new fields that the person wants.
pub fn run(
    client: &mut Client,
    schema: &Schema,
    recipe: &Recipe,
    tabs: &[Tab],
    roles_can_use: bool,
) -> Result<()> {
    let before = schema.catalog()?;
    let records = records(client, schema, recipe)?;
    let (after, mut structure) = new_fields(&before, recipe, tabs)?;
    let mut output = Vec::new();
    changes(tabs, &after, recipe, &records, schema.has_role(), &mut output)?;
    let into: HashSet<String> = recipe.tabs.iter().map(|tab| tab.into.clone()).collect();
    let known = schema.collections.iter().map(|part| part.name.clone()).collect();
    let files = schema.collections.iter();
    let files: HashMap<_, _> = files
        .map(|part| (part.name.clone(), part.files().map(str::to_owned).collect::<Vec<_>>()))
        .collect();
    let ready = Ready::read(output, &into, &known, &files);
    let ready =
        ready.map_err(|_| anyhow::anyhow!("the import made changes that are not correct"))?;
    if let Some(field) = &ready.file {
        bail!(
            "through a server, an import cannot change the files in '{field}' of old records. Drop this \
             column, and use lobster file put"
        );
    }
    structure.extend(ready.schema);
    let is_only_indexes = structure.iter().all(|change| change["op"] == "create_index");
    if !is_only_indexes {
        let body = json!({ "changes": structure, "dry_run": true });
        let tried: Json = serde_json::from_str(&save(client, &body)?)?;
        if !field::agree_to_answer(&tried, roles_can_use, "--roles-can-use")? {
            bail!("nothing was imported");
        }
        let has_yes = roles_can_use || field::has_question(&tried);
        for change in structure.iter_mut().filter(|change| change["op"] == "add_fields") {
            change["roles_can_use"] = has_yes.into();
        }
    }
    send(client, &structure, &ready.lines, ready.values)?;
    for tab in ready.summary["tabs"].as_array().into_iter().flatten() {
        let into = tab["into"].as_str().unwrap_or_default();
        term::line(format_args!("imported {} records into {into}", tab["records"]))?;
    }
    Ok(())
}

/// Returns the schema with the new fields, and the changes that add them.
fn new_fields(before: &Catalog, recipe: &Recipe, tabs: &[Tab]) -> Result<(Catalog, Vec<Json>)> {
    let (mut after, mut changes) = (before.clone(), Vec::new());
    for (tab, table) in recipe.tabs.iter().zip(&recipe.tables(tabs, before.zone()?)?) {
        if tab.new_fields.is_empty() || before.collection(&tab.into).is_err() {
            continue;
        }
        let known = after.collection(&tab.into)?;
        let mut fields = tab.adds(table, &after);
        fields.retain(|field| known.field(&field.name).is_err());
        if fields.is_empty() {
            continue;
        }
        changes.push(json!({
            "op": "add_fields", "collection": tab.into, "fields": fields,
        }));
        after = after.with_fields(&tab.into, &fields);
    }
    Ok((after, changes))
}

fn save(client: &mut Client, body: &Json) -> Result<String> {
    client.save(body)?.map_err(|refusal| refusal.error)
}

fn send_text(client: &mut Client, call: Call, body: &[u8]) -> Result<()> {
    client.save_text(call, body, false)?.map(drop).map_err(|refusal| refusal.error)
}

/// `lines` has one change of a record in each line.
fn send(client: &mut Client, structure: &[Json], lines: &[u8], values: usize) -> Result<()> {
    let info: Json = serde_json::from_str(&client.get(Call::Info, b"")?)
        .context("the database server did not tell its limits")?;
    let sizes = Sizes::of(&info);
    let changes = structure.iter().map(Json::to_string).collect::<Vec<_>>().join(",");
    let count = lines.iter().filter(|byte| **byte == b'\n').count();
    // Each change of the schema has fewer values than bytes.
    if sizes.is_one_write(lines.len() + changes.len(), values + changes.len() / 4, count) {
        let records = str::from_utf8(lines)?.trim_end().replace('\n', ",");
        let comma = if changes.is_empty() || records.is_empty() { "" } else { "," };
        let body = format!(r#"{{"reason":"{REASON}","changes":[{changes}{comma}{records}]}}"#);
        return send_text(client, Call::Write { is_dry: false }, body.as_bytes());
    }
    ensure!(
        lines.len() <= sizes.load,
        "the file is too large for one import into this server: divide it into smaller files"
    );
    if !structure.is_empty() {
        term::line(format_args!(
            "note: this needs two requests: first the new collections, fields and indexes, and then \
             all {count} records"
        ))?;
        save(client, &json!({ "changes": structure, "reason": REASON }))?;
    }
    let mut body = json!({ "dry_run": false, "reason": REASON }).to_string().into_bytes();
    body.push(b'\n');
    body.extend_from_slice(lines);
    let done = send_text(client, Call::Load { is_dry: false }, &body);
    if structure.is_empty() {
        return done;
    }
    done.context(
        "the new collections, fields and indexes are saved. The records are one transaction: all of \
         them are saved, or none",
    )
}

/// Reads the values that the links and updates of a recipe need.
fn records(client: &mut Client, schema: &Schema, recipe: &Recipe) -> Result<Records> {
    let existing = Existing::new(recipe);
    // Only names from the schema go into a query, so a recipe cannot add to it.
    let known = |name: &str| schema.collections.iter().find(|part| part.name == name);
    let mut records = Records::default();
    // The server refuses the ids of a client with a role.
    let ids = if schema.has_role() { HashSet::new() } else { existing.ids() };
    for part in ids.into_iter().filter_map(known) {
        let query = format!("{} | sort -id | take 1 | select id", part.name);
        let answer = client.get(Call::Query, json!({ "query": query }).to_string().as_bytes())?;
        let answer: Json = serde_json::from_str(&answer)?;
        let id = match &answer["rows"][0][0] {
            Json::Null => Some(0),
            id => id.as_str().and_then(|id| id.parse().ok()),
        };
        records.last_ids.insert(part.name.clone(), id.context("the database server sent no id")?);
    }
    for (collection, field) in existing.keys() {
        let Some(part) = known(collection) else { continue };
        if field != ID && !part.fields.iter().any(|known| known.name == field) {
            continue;
        }
        let columns = if field == ID { ID.to_owned() } else { format!("{ID}, {field}") };
        let query = json!({ "query": format!("{} | select {columns}", part.name) });
        let rows = keys(client, &query)?;
        records.keys.push(Keys { collection: collection.into(), field: field.into(), rows });
    }
    Ok(records)
}

/// Reads the id and the key of all records.
fn keys(client: &mut Client, query: &Json) -> Result<Vec<(String, Json)>> {
    let mut lines = client.export(query.to_string().as_bytes(), Some(MOST_KEYS))?;
    let (mut rows, mut line, mut is_first) = (Vec::new(), String::new(), true);
    while lines.read_line(&mut line)? > 0 {
        // The first line has the names and types.
        if !std::mem::take(&mut is_first) {
            match serde_json::from_str(&line)? {
                Json::Array(mut row) if matches!(row.len(), 1 | 2) => {
                    let key = row.pop().unwrap_or_default();
                    let id = row.pop().unwrap_or_else(|| key.clone());
                    rows.push((id.as_str().context("an id is not a text")?.to_owned(), key));
                }
                Json::Object(end) if end.get("end") == Some(&Json::Bool(true)) => return Ok(rows),
                _ => bail!("the database server stopped a result"),
            }
        }
        line.clear();
    }
    bail!("the database server did not send all rows")
}
