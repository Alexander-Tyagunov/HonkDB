//! Fields that a query computes from the other fields of the record, such as `net * 1.2`.

use lobster_store::Feature;
use serde::{Deserialize, Serialize};

use crate::catalog::validate_new_name;
use crate::conditions::check_text;
use crate::database::Snapshot;
use crate::error::InputError;
use crate::query::{Deadline, Formula};
use crate::record::Reader;
use crate::writer::Writer;
use crate::{Catalog, Choices, Collection, Column, Result, Value};

/// The most computed fields of a collection.
pub(crate) const MAX_COMPUTED: usize = 100;

/// A field that nobody can write. Its value comes from the record at the time of the query, so it
/// takes no space and is never old.
///
/// The expression is LobsterQuery. It uses only stored fields of the same record, and it can use
/// `today()`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Computed {
    /// The name in queries.
    pub name: String,
    /// The expression, for example `status = "sent" and due < today()`.
    pub expression: String,
}

impl Catalog {
    /// Checks the types in the computed fields of a collection.
    pub(crate) fn computed(
        &self,
        collection: &Collection,
    ) -> std::result::Result<Vec<(Formula, Column)>, InputError> {
        let one = |field: &Computed| {
            check_text(&field.expression, || format!("the computed field '{}'", field.name))?;
            let (formula, ty) = Formula::computed(self, collection, field)?;
            Ok((formula, Column { name: field.name.clone(), ty }))
        };
        collection.computed.iter().map(one).collect()
    }

    /// The names and the types of the computed fields of a collection.
    pub fn computed_columns(
        &self,
        collection: &Collection,
    ) -> std::result::Result<Vec<Column>, InputError> {
        Ok(self.computed(collection)?.into_iter().map(|(_, column)| column).collect())
    }
}

impl Snapshot {
    /// The values of the computed fields of a record, in the order of the schema. A record that
    /// does not exist has none.
    pub fn computed_values(&self, collection: &str, id: u64) -> Result<Vec<Value<'static>>> {
        let collection = self.catalog().collection(collection)?;
        let formulas = self.catalog().computed(collection)?;
        if formulas.is_empty() {
            return Ok(Vec::new());
        }
        let end = Deadline::for_one_record();
        let Some(bytes) = self.stored_until(collection, id, end)? else {
            return Ok(Vec::new());
        };
        let mut reader = Reader::new(&bytes, 0);
        let fields = collection.fields.iter();
        let values = fields.map(|field| Choices::decode(reader.value()?, &field.ty));
        let values = values.collect::<Result<Vec<_>>>()?;
        formulas.iter().map(|(formula, _)| formula.value(id, &values, end)).collect()
    }
}

impl Writer<'_> {
    /// Replaces the computed fields of a collection. The commit fails when a value of one of them
    /// is too large, because no query could read the record.
    ///
    /// The name of a field that is gone stays in a list of the file, as after
    /// [`Writer::rename_field`]. After the first name in this list, older programs cannot open the
    /// file.
    pub fn set_computed(&mut self, collection: &str, computed: Vec<Computed>) -> Result<()> {
        let c = self.catalog.position(collection)?;
        let old = &self.catalog.collections[c].computed;
        // The caller can send the fields of an old file again, and their names are not new.
        for field in computed.iter().filter(|new| old.iter().all(|old| old.name != new.name)) {
            validate_new_name(&field.name)?;
            self.check_not_retired(Some(c), &field.name, None)?;
        }
        let new = Collection { computed, ..self.catalog.collections[c].clone() };
        new.validate()?;
        new.check_patterns()?;
        self.in_time(|_| Ok(self.catalog.computed(&new)?))?;
        if new == self.catalog.collections[c] {
            return Ok(());
        }
        // A program can still use the name of a field that is gone.
        let is_gone = |old: &&Computed| new.computed.iter().all(|one| one.name != old.name);
        let gone: Vec<String> =
            old.iter().filter(is_gone).map(|field| field.name.clone()).collect();
        let mut after = self.catalog.clone();
        if !new.computed.is_empty() {
            // Older programs would remove the fields from the schema.
            self.txn.use_feature(Feature::Computed)?;
        }
        after.collections[c] = new;
        for name in &gone {
            after.retire(Some(c), name, None, self.is_owner())?;
        }
        if !gone.is_empty() {
            self.use_changed_schema()?;
        }
        self.catalog = after;
        self.change_schema();
        Ok(())
    }
}
