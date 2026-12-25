//! Columns of a file that the collection has no field for.

use lobster_core::{Catalog, Field, RoleChange, Type, Writer};
use serde_json::{Map, Value as Json};

use crate::clean::cell_text;
use crate::error::Result;
use crate::plan::Plan;
use crate::recipe::{Recipe, TabRecipe};
use crate::source::Source;

/// A column without a field in a collection that exists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewField {
    /// The name of the field that the column would get.
    pub name: String,
    /// The type that fits all values of the column.
    pub ty: Type,
    /// The first value that is not empty.
    pub example: Option<String>,
}

impl Recipe {
    /// The roles that work again with the new fields and collections of all tabs, see
    /// [`Catalog::roles_changed`]. Their clients get their rights back, so ask the owner before the
    /// import. `tables` comes from [`Recipe::tables`]. Only the owner may see the result.
    pub fn roles_changed(&self, catalog: &Catalog, tables: &[Source]) -> Vec<RoleChange> {
        // An import for which there is no order fails before it writes.
        let Ok(order) = self.order() else { return Vec::new() };
        if catalog.broken_roles().is_empty() {
            return Vec::new();
        }
        let mut after = catalog.clone();
        for i in order {
            let Some(table) = tables.get(i) else { continue };
            let fields = self.tabs[i].adds(table, &after);
            after = after.with_fields(&self.tabs[i].into, &fields);
        }
        let mut changed = catalog.roles_changed(&after);
        // The database refuses a change after which a role stops working.
        changed.retain(|role| role.works);
        changed
    }
}

impl TabRecipe {
    /// Finds the columns that have no field. For a new collection there are none, because the import
    /// creates a field for each column.
    pub fn missing_fields(&self, table: &Source, catalog: &Catalog) -> Vec<NewField> {
        let Ok(collection) = catalog.collection(&self.into) else { return Vec::new() };
        let plan = Plan::new(table, &self.into, catalog);
        let columns = plan.targets.iter().enumerate();
        let missing = columns.filter_map(|(i, target)| {
            let field = target.field()?;
            let is_known = collection.fields.iter().any(|known| known.name == field.name)
                || collection.computed.iter().any(|known| known.name == field.name);
            if is_known {
                return None;
            }
            let link = self.links.iter().find(|link| link.column == table.names[i]);
            let ty = link.map_or_else(|| field.ty.clone(), |link| Type::Link(link.to.clone()));
            let example = table.rows.iter().map(|row| &row[i]).find(|cell| !cell.is_null());
            Some(NewField { name: field.name.clone(), ty, example: example.map(cell_text) })
        });
        missing.collect()
    }

    /// Finds the columns with the old name of a field, each with the name of the field today. This is
    /// `None` when the field is gone, or when more than one had the name. An import must refuse both.
    /// Only the owner may see them.
    pub fn renamed_fields(
        &self,
        table: &Source,
        catalog: &Catalog,
    ) -> Vec<(String, Option<String>)> {
        let Ok(collection) = catalog.collection(&self.into) else { return Vec::new() };
        let missing = self.missing_fields(table, catalog);
        let old = |name: &str| collection.old_names().iter().find(|old| old.name == name);
        let renamed = missing.into_iter().filter_map(|field| {
            let now = old(&field.name)?.to.clone();
            Some((field.name, now))
        });
        renamed.collect()
    }

    /// The missing fields that the recipe permits, so that the import adds them.
    pub fn fields_to_add(&self, table: &Source, catalog: &Catalog) -> Vec<NewField> {
        if self.new_fields.is_empty() {
            return Vec::new();
        }
        let mut fields = self.missing_fields(table, catalog);
        fields.retain(|field| self.new_fields.contains(&field.name));
        fields
    }

    /// The fields that the import adds: the ones that the recipe permits, or all of them for a new
    /// collection. There are none when the import would fail.
    pub fn adds(&self, table: &Source, catalog: &Catalog) -> Vec<Field> {
        let Ok(plan) = self.plan(catalog, table) else { return Vec::new() };
        let is_new = catalog.collection(&self.into).is_err();
        let fields = plan.fields().filter(|field| is_new || self.new_fields.contains(&field.name));
        fields.cloned().collect()
    }

    /// Adds the fields that the recipe permits and that the collection does not have. The records that
    /// are there get null.
    pub(crate) fn add_fields(&self, writer: &mut Writer<'_>, plan: &Plan) -> Result<()> {
        let Ok(collection) = writer.catalog().collection(&self.into) else { return Ok(()) };
        let is_new = |field: &&Field| {
            self.new_fields.contains(&field.name)
                && collection.fields.iter().all(|known| known.name != field.name)
        };
        let fields: Vec<Field> = plan.fields().filter(is_new).cloned().collect();
        if !fields.is_empty() {
            writer.add_fields(&self.into, fields, &Map::<String, Json>::new())?;
        }
        Ok(())
    }
}
