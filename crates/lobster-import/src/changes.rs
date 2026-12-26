//! An import as a list of changes, for a program that reaches the database only through its server.

use std::collections::{HashMap, HashSet};

use lobster_core::{
    Catalog, Collection, Field, ID, InputError, Type, Value, Zone, write_json_text,
};
use serde_json::{Value as Json, json};

use crate::detect::positive_id;
use crate::error::{Error, Result};
use crate::keys::{Keys, Known};
use crate::plan::{Plan, Target};
use crate::recipe::{Imported, Link, Recipe, TabRecipe};
use crate::source::Source;

/// What an import must know about the records that are in the database already.
pub struct Existing {
    keys: Keys,
    /// The highest id of a collection. A new collection has none.
    last_ids: HashMap<String, u64>,
    server_gives_ids: bool,
}

/// From here on, a number stands for a new record whose id only the server knows. No id of a record
/// is as large, and this number never goes to the server.
const UNKNOWN: u64 = 1 << 63;

impl Existing {
    /// Nothing is known yet. [`Existing::keys`] and [`Existing::ids`] tell what the recipe needs.
    pub fn new(recipe: &Recipe) -> Self {
        Self {
            keys: Keys::without_records(recipe),
            last_ids: HashMap::new(),
            server_gives_ids: false,
        }
    }

    /// The collections and fields whose values the links and updates need.
    pub fn keys(&self) -> impl Iterator<Item = (&str, &str)> {
        self.keys.names()
    }

    /// The collections that need their highest id: a link to a record that this import makes needs
    /// its id before the server saves it.
    pub fn ids(&self) -> HashSet<&str> {
        self.keys.names().map(|(collection, _)| collection).collect()
    }

    /// Adds a record. `key` is the value of the field as `/v1` writes it.
    pub fn add(
        &mut self,
        catalog: &Catalog,
        collection: &str,
        field: &str,
        id: u64,
        key: &Json,
    ) -> Result<()> {
        let known = catalog.collection(collection)?;
        let ty = if field == ID { &Type::Int } else { &known.fields[known.field(field)?].ty };
        let key = Value::from_json(key, ty, catalog.zone()?)?;
        self.keys.add_one(collection, field, id, &key);
        Ok(())
    }

    /// For a client with a role of the database: it cannot choose an id, make a collection or make an
    /// index. An import that needs one of the first two, also for a link to a new record, is an error
    /// before any change is sent. New indexes are left out, because they change no result.
    pub fn let_server_give_ids(&mut self) {
        self.server_gives_ids = true;
    }

    /// Sets the highest id of a collection, or 0 for one without records.
    pub fn set_last_id(&mut self, collection: &str, id: u64) {
        self.last_ids.insert(collection.to_owned(), id);
    }
}

/// The result of [`Recipe::changes`].
#[derive(Debug, Default)]
pub struct Changes {
    /// The changes of the schema. They come before the records.
    pub schema: Vec<Json>,
    /// The new records.
    pub inserted: usize,
    /// The changed records.
    pub updated: usize,
    /// The collection and the number of rows for each tab, in the order of the recipe.
    pub tabs: Vec<Imported>,
}

impl Recipe {
    /// Makes the changes that import all tabs. `out` gets each change of a record as one line of
    /// JSON. They are for one transaction.
    ///
    /// The server must check them again, because other clients can write at the same time. When a
    /// record with a new id is there already, the server refuses the import.
    pub fn changes(
        &self,
        catalog: &Catalog,
        existing: Existing,
        mut tables: Vec<Source>,
        out: &mut dyn FnMut(&str) -> Result<()>,
    ) -> Result<Changes> {
        let mut catalog = catalog.clone();
        let mut changes =
            Changes { tabs: vec![Imported::default(); self.tabs.len()], ..Changes::default() };
        let Existing { mut keys, mut last_ids, server_gives_ids } = existing;
        let mut plans = Vec::new();
        for i in self.order()? {
            let recipe = &self.tabs[i];
            let plan = recipe.plan(&catalog, &tables[i]);
            let plan = plan.map_err(|error| recipe.wrong(error))?;
            let is_new = catalog.collection(&plan.into).is_err();
            if is_new {
                last_ids.insert(plan.into.clone(), 0);
            }
            let schema = prepare(&mut catalog, &plan)?;
            if !server_gives_ids {
                changes.schema.extend(schema);
            } else if is_new {
                let error =
                    InputError::new(format!("your role cannot make the collection {}", plan.into))
                        .hint("select a collection that is there");
                return Err(recipe.wrong(error.into()));
            }
            plans.push((i, plan));
        }
        let mut next = if server_gives_ids {
            plans.iter().map(|(_, plan)| (plan.into.clone(), UNKNOWN)).collect()
        } else {
            next_ids(&keys, &last_ids, &plans, &tables)?
        };
        let zone = catalog.zone()?;
        for (i, mut plan) in plans {
            let (recipe, table) = (&self.tabs[i], &mut tables[i]);
            let next = next.get_mut(&recipe.into);
            let mut fill = Fill {
                catalog: &catalog,
                keys: &mut keys,
                next,
                server_gives_ids,
                is_trial: false,
                out: &mut *out,
                zone,
            };
            let (inserted, updated) =
                fill.run(recipe, &mut plan, table).map_err(|error| recipe.wrong(error))?;
            changes.inserted += inserted;
            changes.updated += updated;
            changes.tabs[i] = Imported {
                into: recipe.into.clone(),
                records: inserted + updated,
                ..Imported::default()
            };
        }
        Ok(changes)
    }
}

/// The next free id for each collection whose records get their ids here.
fn next_ids(
    keys: &Keys,
    last_ids: &HashMap<String, u64>,
    plans: &[(usize, Plan)],
    tables: &[Source],
) -> Result<HashMap<String, u64>> {
    let mut next = HashMap::new();
    for (name, _) in keys.names() {
        let plans: Vec<_> = plans.iter().filter(|(_, plan)| plan.into == name).collect();
        if plans.is_empty() {
            // The links go to records that are there already.
            continue;
        }
        let last = last_ids.get(name).copied();
        let mut last =
            last.ok_or_else(|| InputError::new(format!("the highest id of {name} is not known")))?;
        for (i, plan) in plans {
            let column = plan.targets.iter().position(|target| *target == Target::Id);
            let ids = column.into_iter().flat_map(|column| {
                tables[*i].rows.iter().filter_map(move |row| positive_id(&row[column]))
            });
            last = last.max(ids.max().unwrap_or_default());
        }
        let first = last.checked_add(1).filter(|id| i64::try_from(*id).is_ok());
        next.insert(name.to_owned(), first.ok_or_else(|| InputError::new("an id is too large"))?);
    }
    Ok(next)
}

/// Adds the new collection or the new indexes of a plan to the catalog, and returns the changes that
/// do the same at the server.
fn prepare(catalog: &mut Catalog, plan: &Plan) -> Result<Vec<Json>> {
    let into = &plan.into;
    let Ok(known) = catalog.collection(into) else {
        let fields: Vec<&Field> = plan.fields().collect();
        let made = json!({ "number": 0, "name": into, "fields": &fields });
        catalog.collections.push(serde_json::from_value(made)?);
        return Ok(vec![json!({
            "op": "create_collection", "collection": into, "fields": fields,
        })]);
    };
    let mut changes = Vec::new();
    for field in plan.fields().filter(|field| field.indexed) {
        if !known.fields[known.field(&field.name)?].indexed {
            changes.push(json!({
                "op": "create_index", "collection": into, "field": field.name,
            }));
        }
    }
    Ok(changes)
}

impl TabRecipe {
    /// Adds the name of the tab to an error.
    fn wrong(&self, error: Error) -> Error {
        if self.tab.is_empty() {
            return error;
        }
        Error::Tab { name: self.tab.clone(), cause: Box::new(error) }
    }
}

/// Writes the changes of one tab.
struct Fill<'f> {
    catalog: &'f Catalog,
    keys: &'f mut Keys,
    /// The next free id, when this import gives the records their ids.
    next: Option<&'f mut u64>,
    /// The numbers in `next` are then only for this import, see [`UNKNOWN`].
    server_gives_ids: bool,
    /// Finds out which rows are new, and writes nothing.
    is_trial: bool,
    out: &'f mut dyn FnMut(&str) -> Result<()>,
    zone: Zone,
}

impl Fill<'_> {
    /// Returns the numbers of new and of changed records.
    fn run(
        &mut self,
        recipe: &TabRecipe,
        plan: &mut Plan,
        table: &mut Source,
    ) -> Result<(usize, usize)> {
        let collection = self.catalog.collection(&recipe.into)?;
        // A record that links to a later one of the same tab gets its link at the end.
        let (own, others): (Vec<_>, Vec<_>) =
            recipe.links.iter().partition(|link| link.to == recipe.into && link.by.is_some());
        for link in others {
            self.resolve(table, link)?;
        }
        let mut late = Vec::new();
        for link in own {
            let mut column = table.clone_column(&link.column)?;
            table.clear_column(&link.column)?;
            column.types[0] = None;
            late.push((link, column));
        }
        let update = |fill: &Self, plan: &mut Plan| match &recipe.update_by {
            None => Ok(None),
            Some(column) => fill.update(recipe, plan, table, column).map(Some),
        };
        let known = update(self, plan)?;
        if self.server_gives_ids && !late.is_empty() {
            // Without the id of a new record, a link cannot come at the end. So a first round finds
            // the records of all rows, and the second one writes them with their links.
            let trial = update(self, plan)?;
            let start = self.next.as_deref().copied();
            self.is_trial = true;
            self.rows(collection, plan, table, trial)?;
            self.is_trial = false;
            if let (Some(next), Some(start)) = (&mut self.next, start) {
                **next = start;
            }
            for (link, mut column) in late.drain(..) {
                self.resolve(&mut column, link)?;
                let at = table.column(&link.column)?;
                for (row, link) in table.rows.iter_mut().zip(column.rows) {
                    row[at] = link.into_iter().next().unwrap_or_default();
                }
                table.types[at] = Some(Type::Int);
            }
        }
        let (ids, inserted) = self.rows(collection, plan, table, known)?;
        for (link, mut column) in late {
            self.resolve(&mut column, link)?;
            let mut name = String::new();
            write_json_text(&plan.field_mut(table, &link.column)?.name, &mut name);
            for (id, row) in ids.iter().zip(&column.rows) {
                if let Some(target) = row[0].as_i64() {
                    let record = format!("{{{name}:\"{target}\"}}");
                    self.write("update", &recipe.into, Some(*id), &record)?;
                }
            }
        }
        Ok((inserted, ids.len() - inserted))
    }

    /// Writes all rows. Returns their ids, and how many of them are new.
    fn rows(
        &mut self,
        collection: &Collection,
        plan: &Plan,
        table: &Source,
        mut update: Option<(Option<usize>, Known)>,
    ) -> Result<(Vec<u64>, usize)> {
        let columns = columns(plan, collection)?;
        let (mut ids, mut inserted) = (Vec::with_capacity(table.rows.len()), 0);
        for (n, row) in table.rows.iter().enumerate() {
            let written = self.row(collection, &columns, row, &mut update);
            let (id, is_new) = written.map_err(|error| match error {
                Error::Database(cause) => Error::Record { number: n + 1, cause },
                other => other,
            })?;
            ids.push(id);
            inserted += usize::from(is_new);
        }
        if self.next.is_some() {
            self.keys.add(self.catalog, plan, table, &ids)?;
        }
        Ok((ids, inserted))
    }

    /// Replaces the keys in a column with ids. A link to a record without a known id is an error, also
    /// with `or empty`: the person must decide to lose it.
    fn resolve(&self, table: &mut Source, link: &Link) -> Result<()> {
        self.keys.resolve(self.catalog, table, link)?;
        let at = table.column(&link.column)?;
        let is_unknown = |row: &Vec<Json>| row[at].as_u64().is_some_and(|id| id >= UNKNOWN);
        let Some(row) = table.rows.iter().position(is_unknown) else { return Ok(()) };
        let error = format!("row {}: {} links to a new record of this file", row + 1, link.column);
        Err(InputError::new(error)
            .hint(format!(
                "your role cannot do this. Leave the column out with 'drop {}', or ask a person \
                 whose account has the role write to import the file",
                link.column
            ))
            .into())
    }

    /// The field that finds the record of a row, and the records.
    fn update(
        &self,
        recipe: &TabRecipe,
        plan: &mut Plan,
        table: &Source,
        column: &str,
    ) -> Result<(Option<usize>, Known)> {
        let known = self.keys.known(&recipe.into, column);
        if column == ID {
            if table.has_valid_ids(table.column(ID)?) {
                return Ok((None, known));
            }
            return Err(InputError::new("the ids of this file are not ids of this database")
                .hint("rename the column 'id', and use another field to find the records")
                .into());
        }
        let name = plan.field_mut(table, column)?.name.clone();
        Ok((Some(self.catalog.collection(&recipe.into)?.field(&name)?), known))
    }

    /// Writes one row. Returns its id, or 0 when the server gives one, and if the record is new.
    fn row(
        &mut self,
        collection: &Collection,
        columns: &[Column<'_>],
        row: &[Json],
        update: &mut Option<(Option<usize>, Known)>,
    ) -> Result<(u64, bool)> {
        let (mut given, mut record) = (None, String::from("{"));
        let mut key = Value::Null;
        let key_field = update.as_ref().map(|(field, _)| *field);
        for Column { at, title, field } in columns {
            let cell = &row[*at];
            let Some(f) = *field else {
                given = positive_id(cell);
                if key_field == Some(None) {
                    key = given.map_or(Value::Null, |id| Value::Int(id.cast_signed()));
                }
                continue;
            };
            let of = &collection.fields[f];
            let value = Value::from_json(cell, &of.ty, self.zone).map_err(|mut error| {
                error.message = format!("column '{title}': {}", error.message);
                error
            })?;
            // A record without the name gets the same, but not when the field has a default. A
            // changed record keeps its old value.
            let has_default =
                of.default.is_some() || of.default_expression.is_some() || of.auto.is_some();
            if !value.is_null() || has_default || update.is_some() {
                record.push_str(if record.len() > 1 { "," } else { "" });
                write_json_text(&of.name, &mut record);
                record.push(':');
                match of.ty {
                    // The value knows only the size of the file, and the cell has the content.
                    Type::File => record.push_str(&cell.to_string()),
                    _ => value.write_exact_json(&of.ty, &mut record),
                }
            }
            if key_field == Some(Some(f)) {
                key = value;
            }
        }
        record.push('}');
        let old = update.as_ref().map(|(_, known)| known.find(&key)).transpose()?.flatten();
        if old.is_some_and(|id| id >= UNKNOWN) {
            return Err(InputError::new(format!(
                "an earlier row has the same '{key}', and is new too"
            ))
            .hint("your role cannot add and change a record in one import. Keep one of the rows")
            .into());
        }
        if self.server_gives_ids && old.is_none() && given.is_some() {
            return Err(InputError::new("your role cannot choose the id of a new record")
                .hint("leave the column out with 'drop id'")
                .into());
        }
        if let Some(id) = old {
            self.write("update", &collection.name, Some(id), &record)?;
            return Ok((id, false));
        }
        let id = match (given, &mut self.next) {
            (Some(id), _) => Some(id),
            (None, Some(next)) => {
                let id = **next;
                **next += 1;
                Some(id)
            }
            (None, None) => None,
        };
        if let Some(id) = id.filter(|id| *id < UNKNOWN) {
            let start = if record.len() > 2 { "," } else { "" };
            record.insert_str(1, &format!("\"id\":\"{id}\"{start}"));
        }
        self.write("insert", &collection.name, None, &record)?;
        let id = id.unwrap_or_default();
        if let Some((field, known)) = update {
            let key = if field.is_none() { Value::Int(id.cast_signed()) } else { key };
            known.insert(&key, id);
        }
        Ok((id, true))
    }

    fn write(&mut self, op: &str, collection: &str, id: Option<u64>, record: &str) -> Result<()> {
        if self.is_trial {
            return Ok(());
        }
        let mut line = format!("{{\"op\":\"{op}\",\"collection\":");
        write_json_text(collection, &mut line);
        if let Some(id) = id {
            line.push_str(&format!(",\"id\":\"{id}\""));
        }
        line.push_str(&format!(",\"record\":{record}}}"));
        (self.out)(&line)
    }
}

/// A column that the import uses.
struct Column<'p> {
    at: usize,
    /// The name in the file.
    title: &'p str,
    /// The position in the collection. `None` is the id.
    field: Option<usize>,
}

fn columns<'p>(plan: &'p Plan, collection: &Collection) -> Result<Vec<Column<'p>>> {
    let mut columns = Vec::new();
    for (at, target) in plan.targets.iter().enumerate() {
        let (title, field) = match target {
            Target::Skip => continue,
            Target::Id => (ID, None),
            Target::Field(field) => (field.name.as_str(), Some(collection.field(&field.name)?)),
        };
        columns.push(Column { at, title, field });
    }
    Ok(columns)
}
