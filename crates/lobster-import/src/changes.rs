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
use crate::recipe::{Imported, Recipe, TabRecipe};
use crate::source::Source;

/// What an import must know about the records that are in the database already.
pub struct Existing {
    keys: Keys,
    /// The highest id of a collection. A new collection has none.
    last_ids: HashMap<String, u64>,
}

impl Existing {
    /// Nothing is known yet. [`Existing::keys`] and [`Existing::ids`] tell what the recipe needs.
    pub fn new(recipe: &Recipe) -> Self {
        Self { keys: Keys::without_records(recipe), last_ids: HashMap::new() }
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
        let Existing { mut keys, mut last_ids } = existing;
        let mut plans = Vec::new();
        for i in self.order()? {
            let recipe = &self.tabs[i];
            let plan = recipe.plan(&catalog, &tables[i]);
            let plan = plan.map_err(|error| recipe.wrong(error))?;
            if catalog.collection(&plan.into).is_err() {
                last_ids.insert(plan.into.clone(), 0);
            }
            changes.schema.extend(prepare(&mut catalog, &plan)?);
            plans.push((i, plan));
        }
        let mut next = next_ids(&keys, &last_ids, &plans, &tables)?;
        let zone = catalog.zone()?;
        for (i, mut plan) in plans {
            let (recipe, table) = (&self.tabs[i], &mut tables[i]);
            let next = next.get_mut(&recipe.into);
            let mut fill = Fill { catalog: &catalog, keys: &mut keys, next, out: &mut *out, zone };
            let (inserted, updated) =
                fill.run(recipe, &mut plan, table).map_err(|error| recipe.wrong(error))?;
            changes.inserted += inserted;
            changes.updated += updated;
            changes.tabs[i] = Imported { into: recipe.into.clone(), records: inserted + updated };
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
            self.keys.resolve(self.catalog, table, link)?;
        }
        let mut late = Vec::new();
        for link in own {
            let mut column = table.clone_column(&link.column)?;
            table.clear_column(&link.column)?;
            column.types[0] = None;
            late.push((link, column));
        }
        let mut update = match &recipe.update_by {
            None => None,
            Some(column) => Some(self.update(recipe, plan, table, column)?),
        };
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
        for (link, mut column) in late {
            self.keys.resolve(self.catalog, &mut column, link)?;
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
        if let Some(id) = id {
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
