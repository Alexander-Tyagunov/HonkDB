//! Changes that run with all rules but are not saved, and complete records for a comparison.

use crate::record::Reader;
use crate::{Catalog, Choices, Collection, Database, Result, Snapshot, Value, Writer, keys};

/// The names and the values of all fields of a record. The computed fields are at the end.
pub type FullRecord = Vec<(String, Value<'static>)>;

impl Database {
    /// Runs changes, checks all rules and then discards the changes.
    ///
    /// `run` also gets the state before the changes. Other writers wait until it returns.
    pub fn dry_run<T>(
        &self,
        run: impl FnOnce(&Snapshot, &mut Writer<'_>) -> Result<T>,
    ) -> Result<T> {
        // No one can commit after the first line, so both have the same state.
        let mut writer = self.write()?;
        let before = self.read()?;
        let value = run(&before, &mut writer)?;
        writer.check_rules()?;
        Ok(value)
    }
}

impl Snapshot {
    /// Reads all fields of a record, also the computed ones.
    pub fn full_record(&self, collection: &str, id: u64) -> Result<Option<FullRecord>> {
        let collection = self.catalog().collection(collection)?;
        let bytes = self.records(collection)?.get(&keys::record(id))?;
        bytes.map(|bytes| full_record(self.catalog(), collection, id, &bytes)).transpose()
    }
}

impl Writer<'_> {
    /// Reads all fields of a record with the changes of this transaction, also the computed ones.
    pub fn full_record(&self, collection: &str, id: u64) -> Result<Option<FullRecord>> {
        let collection = self.catalog.collection(collection)?;
        let bytes = self.txn.tree(&collection.records_tree())?.get(&keys::record(id))?;
        bytes.map(|bytes| full_record(&self.catalog, collection, id, &bytes)).transpose()
    }
}

fn full_record(
    catalog: &Catalog,
    collection: &Collection,
    id: u64,
    bytes: &[u8],
) -> Result<FullRecord> {
    let mut reader = Reader::new(bytes, 0);
    let mut values = Vec::with_capacity(collection.fields.len());
    for field in &collection.fields {
        values.push(Choices::decode(reader.value()?, &field.ty)?.into_owned());
    }
    let mut computed = Vec::new();
    for (formula, column) in catalog.computed(collection)? {
        computed.push((column.name, formula.value(id, &values)?));
    }
    let names = collection.fields.iter().map(|field| field.name.clone());
    Ok(names.zip(values).chain(computed).collect())
}
