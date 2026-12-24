//! Changes that run with all rules but are not saved, and complete records for a comparison.

use lobster_store::Bytes;

use crate::query::Deadline;
use crate::record::Reader;
use crate::{Access, Catalog, Choices, Collection, Database, Result, Snapshot, Value, Writer};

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
        self.dry_run_as(None, run)
    }

    /// The same for a client with a role. `run` sees and changes only what the role permits.
    pub fn dry_run_as<T>(
        &self,
        access: Option<&Access>,
        run: impl FnOnce(&Snapshot, &mut Writer<'_>) -> Result<T>,
    ) -> Result<T> {
        // No one can commit after the first line, so both have the same state.
        let mut writer = self.write()?;
        let before = self.read_as(access)?;
        if let Some(access) = access {
            writer.limit_to(access)?;
        }
        let value = run(&before, &mut writer)?;
        writer.end_change()?;
        Ok(value)
    }
}

impl Snapshot {
    /// Reads all fields of a record, also the computed ones.
    pub fn full_record(&self, collection: &str, id: u64) -> Result<Option<FullRecord>> {
        self.full_record_until(collection, id, Deadline::for_one_record())
    }

    fn full_record_until(
        &self,
        collection: &str,
        id: u64,
        end: Deadline,
    ) -> Result<Option<FullRecord>> {
        let collection = self.catalog().collection(collection)?;
        let bytes = self.stored_until(collection, id, end)?;
        bytes.map(|bytes| full_record(self.catalog(), collection, id, &bytes, end)).transpose()
    }
}

impl Writer<'_> {
    /// Reads all fields of a record with the changes of this transaction, also the computed ones.
    pub fn full_record(&self, collection: &str, id: u64) -> Result<Option<FullRecord>> {
        let c = self.catalog.position(collection)?;
        if self.is_hidden(c, id)? {
            return Ok(None);
        }
        let collection = &self.catalog.collections[c];
        let bytes = self.stored(c, id)?;
        let read = |bytes: Bytes| {
            self.in_time(|end| full_record(&self.catalog, collection, id, &bytes, end))
        };
        bytes.map(read).transpose()
    }

    /// Reads a record as it is in `before`, in the time for the rules of this change.
    pub fn full_record_before(
        &self,
        before: &Snapshot,
        collection: &str,
        id: u64,
    ) -> Result<Option<FullRecord>> {
        self.in_time(|end| before.full_record_until(collection, id, end))
    }

    /// The fields of a new record that tell how many records there are: the automatic numbers, and
    /// the computed fields that use one of them or the id.
    pub fn counting_fields(&self, collection: &str) -> Result<Vec<String>> {
        let collection = self.catalog.collection(collection)?;
        let counts = |field: &&crate::Field| field.auto.is_some();
        let mut found: Vec<_> =
            collection.fields.iter().filter(counts).map(|field| field.name.clone()).collect();
        for (formula, column) in self.catalog.computed(collection)? {
            if formula.uses_a_count(collection) {
                found.push(column.name);
            }
        }
        Ok(found)
    }
}

fn full_record(
    catalog: &Catalog,
    collection: &Collection,
    id: u64,
    bytes: &[u8],
    end: Deadline,
) -> Result<FullRecord> {
    let mut reader = Reader::new(bytes, 0);
    let mut values = Vec::with_capacity(collection.fields.len());
    for field in &collection.fields {
        values.push(Choices::decode(reader.value()?, &field.ty)?.into_owned());
    }
    let mut computed = Vec::new();
    for (formula, column) in catalog.computed(collection)? {
        computed.push((column.name, formula.value(id, &values, end)?));
    }
    let names = collection.fields.iter().map(|field| field.name.clone());
    Ok(names.zip(values).chain(computed).collect())
}
