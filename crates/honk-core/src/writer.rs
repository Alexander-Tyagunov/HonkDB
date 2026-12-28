//! The write transaction: records, indexes, links and schema changes.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

use honk_store::{Bytes, Error as StoreError, Feature, WriteTxn};
use serde_json::{Map, Value as Json};

use crate::ages::Ages;
use crate::catalog::check_indexable;
use crate::conditions::Formulas;
use crate::database::{CATALOG_KEY, SCHEMA_TREE, VERSION_KEY, damaged_schema, decode_u64};
use crate::error::{ErrorCode, InputError, cut};
use crate::file::FileUses;
use crate::fill::key_cost;
use crate::history::OpenChange;
use crate::memory::{Notes, check_free};
use crate::numbers::{self, Numbers};
use crate::pattern_rules::PatternsInUse;
use crate::query::On;
use crate::record::{self, Reader};
use crate::rules::check_required;
use crate::seen::LastChanges;
use crate::{
    Catalog, Choices, Collection, Field, ID, Result, Type, Value, Zone, json_limits, keys,
};

/// Ids are positive and fit in an [`i64`], also after an increment.
const MAX_ID: u64 = i64::MAX as u64 - 1;

/// New indexes keep a value one time with a list of its ids.
pub(crate) const COMPACT_INDEXES: bool = true;

/// The changes of one index that wait for the next write to its tree. More of them need more memory,
/// and fewer are slower: one write can change many ids of a value.
const MAX_INDEX_CHANGES: usize = 1 << 16;

/// The bytes of a record in [`Writer::link_targets`], with the free places of the set.
const LINK_COST: usize = 64;

/// Keys of an index, with `true` to add the key and `false` to remove it.
pub(crate) type KeyChanges = Vec<(Vec<u8>, bool)>;

/// For names of `json` fields: the value as the client wrote it, without spaces between its parts. A
/// parser rounds some numbers, and the text has all their digits. It must be the same value as in the
/// record.
pub type JsonTexts = BTreeMap<String, String>;

/// A record position: the collection position and the id.
type RecordRef = (usize, u64);

/// The write transaction. Drop it without [`Writer::commit`] to discard all changes.
///
/// Links and unique values are checked at commit. Thus records can link to each other in any
/// order inside one transaction, and two records can exchange a unique value.
pub struct Writer<'s> {
    pub(crate) txn: WriteTxn<'s>,
    pub(crate) catalog: Catalog,
    pub(crate) schema_changed: bool,
    /// The schema changed after the last look at its formulas.
    pub(crate) must_check_all: bool,
    /// The schema at the last call of [`Writer::change_schema`], or of the last commit.
    pub(crate) last_schema: Arc<Catalog>,
    /// The schema at the end of the last change, for [`Writer::check_places_of_roles`].
    pub(crate) checked_schema: Arc<Catalog>,
    /// The collections whose records can break a check or a computed field after a change of the schema.
    pub(crate) must_read: BTreeSet<usize>,
    /// The next free id of each collection that this transaction used.
    next_ids: BTreeMap<usize, u64>,
    /// For a collection and a field, or a group of fields: the keys to add and to remove, in the order of the changes.
    pub(crate) index_changes: BTreeMap<(usize, usize), KeyChanges>,
    /// Values of unique fields that were in two records. The commit checks them again.
    pub(crate) doubts: BTreeSet<(usize, usize, Vec<u8>)>,
    /// Records that got a new link or were deleted. The commit checks them.
    pub(crate) link_targets: HashSet<RecordRef>,
    pub(crate) numbers: Numbers,
    /// The files that records and the history begin or stop to use.
    pub(crate) file_uses: FileUses,
    /// The same, only for the open change.
    pub(crate) change_files: FileUses,
    /// The checks and the computed fields of the collections that this transaction used.
    pub(crate) formulas: BTreeMap<usize, Formulas>,
    pub(crate) patterns: PatternsInUse,
    pub(crate) change: OpenChange,
    /// JSON numbers for decimals are errors.
    needs_exact: bool,
    last_changes: LastChanges,
    pub(crate) ages: Ages,
    kept: Arc<Notes>,
    /// The notes of the memory that this transaction wrote or deleted.
    pub(crate) changed_notes: BTreeSet<u64>,
    /// It removes records for ever, so no copy of them can stay in memory.
    pub(crate) is_purge: bool,
}

impl<'s> Writer<'s> {
    pub(crate) fn new(
        txn: WriteTxn<'s>,
        catalog: Arc<Catalog>,
        last_changes: LastChanges,
        ages: Ages,
        kept: Arc<Notes>,
    ) -> Self {
        Self {
            txn,
            catalog: Catalog::clone(&catalog),
            schema_changed: false,
            must_check_all: false,
            last_schema: Arc::clone(&catalog),
            checked_schema: catalog,
            must_read: BTreeSet::new(),
            next_ids: BTreeMap::new(),
            index_changes: BTreeMap::new(),
            doubts: BTreeSet::new(),
            link_targets: HashSet::new(),
            numbers: Numbers::new(),
            file_uses: FileUses::new(),
            change_files: FileUses::new(),
            formulas: BTreeMap::new(),
            patterns: PatternsInUse::default(),
            change: OpenChange::default(),
            needs_exact: false,
            last_changes,
            ages,
            kept,
            changed_notes: BTreeSet::new(),
            is_purge: false,
        }
    }

    /// The schema, with the changes of this transaction. For a client with a role, it has only what
    /// the client can see.
    pub fn catalog(&self) -> &Catalog {
        self.change.limits.as_ref().map_or(&self.catalog, |limits| &limits.catalog)
    }

    /// Adds a collection.
    pub fn create_collection(&mut self, name: &str, fields: Vec<Field>) -> Result<()> {
        check_free(name)?;
        self.add_collection(name, fields)
    }

    /// The same, also for the memory.
    pub(crate) fn add_collection(&mut self, name: &str, fields: Vec<Field>) -> Result<()> {
        for field in &fields {
            if let Some(default) = &field.default {
                let exact = self.check_exact(&field.ty, default);
                exact.map_err(|error| error.context(format!("field '{}'", cut(&field.name))))?;
            }
        }
        self.check_new_collection(name, None)?;
        // The patterns in the default values need time to build.
        let mut catalog = std::mem::take(&mut self.catalog);
        let added = self.in_time(|_| Ok(catalog.add(name, fields)?));
        self.catalog = catalog;
        added?;
        self.change_schema();
        self.use_rules(self.catalog.collections.len() - 1)
    }

    /// Adds an index to a field and fills it from the records.
    pub fn create_index(&mut self, collection: &str, field: &str) -> Result<()> {
        let c = self.catalog.position(collection)?;
        let f = self.catalog.collections[c].field(field)?;
        let target = &self.catalog.collections[c];
        if target.fields[f].indexed {
            return Ok(());
        }
        check_indexable(&target.fields[f].clone().indexed())?;
        self.build_index(c, f)?;
        self.catalog.collections[c].fields[f].indexed = true;
        self.change_schema();
        Ok(())
    }

    /// Fills the empty index of a field from the records.
    pub(crate) fn build_index(&mut self, c: usize, f: usize) -> Result<()> {
        self.fill_index(c, f, |collection, id, bytes| {
            let field = &collection.fields[f];
            let value = Choices::decode(Reader::new(bytes, 0).nth(f)?, &field.ty)?;
            check_index_text(&field.name, &value)?;
            Ok(Some(keys::index(&value, id)))
        })
    }

    /// Adds a record. Without an id, it gets the next free id. Returns the id.
    ///
    /// `values` has one value for each field, in schema order. An automatic number must be null.
    pub fn insert(
        &mut self,
        collection: &str,
        id: Option<u64>,
        values: &[Value<'_>],
    ) -> Result<u64> {
        self.insert_values(collection, id, values, &[])
    }

    /// The same. `is_checked` has `true` for each value that [`Writer::fields_from_json`] made, because
    /// that looked at the limits of `json` values already. Without an entry, a value gets the check here.
    fn insert_values(
        &mut self,
        collection: &str,
        id: Option<u64>,
        values: &[Value<'_>],
        is_checked: &[bool],
    ) -> Result<u64> {
        let c = self.writable(collection)?;
        self.note_touched(c);
        self.check_note(c, None, Some(values))?;
        self.check_content(c)?;
        if id.is_some() {
            self.refuse_id()?;
        }
        let next = self.next_id(c)?;
        let id = id.unwrap_or(next);
        if id == 0 || id > MAX_ID {
            return Err(InputError::new(format!("{id} is not a valid id"))
                .hint("use a positive integer")
                .into());
        }
        let mut with_numbers;
        let (mut values, mut used) = (values, Vec::new());
        // A record can be older than the numbers. An undo of its delete gives it back without one.
        let is_older = |value: &Value<'_>| self.change.gives_back && value.is_null();
        let fields = self.catalog.collections[c].fields.iter();
        if fields.zip(values).any(|(field, value)| field.auto.is_some() && !is_older(value)) {
            with_numbers = values.to_vec();
            used = self.next_numbers(c, &mut with_numbers)?;
            values = &with_numbers;
        }
        if id >= next {
            // Before the first check, because an error must not have the new id.
            self.change.added_from.entry(c).or_insert(next);
        }
        check_values(&self.catalog.collections[c], values)?;
        if !self.change.gives_back {
            let is_checked = |f: usize| is_checked.get(f) == Some(&true);
            json_limits::check_new(&self.catalog.collections[c].fields, None, values, is_checked)?;
        }
        self.check_new(c, id, None, values)?;
        self.check_conditions(c, id, values)?;
        let is_new = id >= next;
        self.keep(c, id, None, is_new)?;
        let target = &self.catalog.collections[c];
        let tree = target.records_tree();
        if id < next && self.exists(c, id)? {
            return Err(InputError::new(format!("{collection} has a record {id} already"))
                .code(ErrorCode::IdExists)
                .hint("use an update to change it")
                .into());
        }
        let bytes = record::encode(&target.fields, values);
        self.change.work.add(bytes.len());
        self.txn.put(&tree, &keys::record(id), &bytes)?;
        for (f, value) in values.iter().enumerate() {
            self.add_to_index(c, f, value, id)?;
        }
        self.add_files(values)?;
        self.change_groups(c, id, None, Some(values))?;
        if id >= next {
            self.next_ids.insert(c, id + 1);
        }
        self.use_numbers(c, used);
        if self.has_triggers(c) {
            let new: Vec<_> = values.iter().map(|value| value.clone().into_owned()).collect();
            self.fire(c, On::Insert, id, None, Some(&new))?;
        }
        Ok(id)
    }

    /// Changes the given fields of a record and keeps the others.
    pub fn update(
        &mut self,
        collection: &str,
        id: u64,
        changes: &[(usize, Value<'_>)],
    ) -> Result<()> {
        self.update_values(collection, id, changes, false)
    }

    /// The same. `is_checked` is only `true` when all changes come from [`Writer::fields_from_json`],
    /// because that looked at the limits of `json` values already.
    fn update_values(
        &mut self,
        collection: &str,
        id: u64,
        changes: &[(usize, Value<'_>)],
        is_checked: bool,
    ) -> Result<()> {
        let c = self.writable(collection)?;
        self.note_touched(c);
        let old = self.load(c, id)?;
        self.check_old(c, id, &old)?;
        let mut new = old.clone();
        for (f, value) in changes {
            new[*f] = value.clone().into_owned();
        }
        self.check_note(c, Some(&old), Some(&new))?;
        self.check_content(c)?;
        let target = &self.catalog.collections[c];
        numbers::check_update(&target.fields, &old, &new)?;
        check_values(target, &new)?;
        if !self.change.gives_back {
            json_limits::check_new(&target.fields, Some(&old), &new, |_| is_checked)?;
        }
        self.check_new(c, id, Some(&old), &new)?;
        self.check_conditions(c, id, &new)?;
        if old != new {
            self.keep(c, id, Some(&old), false)?;
        }
        let target = &self.catalog.collections[c];
        let bytes = record::encode(&target.fields, &new);
        self.change.work.add(bytes.len());
        self.txn.put(&target.records_tree(), &keys::record(id), &bytes)?;
        for (f, (old, new)) in old.iter().zip(&new).enumerate() {
            if old != new {
                self.remove_from_index(c, f, old, id)?;
                self.add_to_index(c, f, new, id)?;
            }
        }
        self.add_files(&new)?;
        self.remove_files(&old);
        self.change_groups(c, id, Some(&old), Some(&new))?;
        if old == new {
            return Ok(());
        }
        self.fire(c, On::Update, id, Some(&old), Some(&new))
    }

    /// Removes a record. The commit fails if another record still links to it.
    pub fn delete(&mut self, collection: &str, id: u64) -> Result<()> {
        let c = self.writable(collection)?;
        self.note_touched(c);
        let old = self.load(c, id)?;
        self.check_old(c, id, &old)?;
        self.check_note(c, Some(&old), None)?;
        self.check_content(c)?;
        numbers::check_delete(&self.catalog.collections[c], id, &old)?;
        self.keep(c, id, Some(&old), false)?;
        self.txn.delete(&self.catalog.collections[c].records_tree(), &keys::record(id))?;
        for (f, value) in old.iter().enumerate() {
            self.remove_from_index(c, f, value, id)?;
        }
        self.remove_files(&old);
        self.change_groups(c, id, Some(&old), None)?;
        self.note_link(c, id);
        self.fire(c, On::Delete, id, Some(&old), None)
    }

    /// Reads the fields of a JSON object. [`Value::from_sent`] and [`Value::from_json`] refuse a `json`
    /// value outside its limits, so the writer does not look at these values again.
    fn fields_from_json<'j>(
        &self,
        collection: &'j Collection,
        object: &'j Map<String, Json>,
        texts: &'j JsonTexts,
        zone: Zone,
    ) -> Result<Vec<(usize, Value<'j>)>> {
        let mut values = Vec::with_capacity(object.len());
        for (name, json) in object.iter().filter(|(name, _)| *name != ID) {
            let f = collection.field(name)?;
            let ty = &collection.fields[f].ty;
            let value = match texts.get(name) {
                Some(text) if *ty == Type::Json => Value::from_sent(json, text),
                _ => self.check_exact(ty, json).and_then(|()| Value::from_json(json, ty, zone)),
            };
            values.push((f, value.map_err(|error| error.context(format!("field '{name}'")))?));
        }
        Ok(values)
    }

    /// Refuses a JSON number for a decimal or an amount in this transaction. A program can have
    /// changed its digits already, and JSON does not tell it.
    pub fn refuse_inexact(&mut self) {
        self.needs_exact = true;
    }

    pub(crate) fn check_exact(
        &self,
        ty: &Type,
        json: &Json,
    ) -> std::result::Result<(), InputError> {
        if self.needs_exact && json.is_number() && matches!(ty, Type::Decimal | Type::Money(_)) {
            return Err(inexact());
        }
        Ok(())
    }

    /// Adds a record from a JSON object. Missing fields get their default, or null.
    pub fn insert_json(&mut self, collection: &str, object: &Map<String, Json>) -> Result<u64> {
        self.insert_texts(collection, object, &JsonTexts::new())
    }

    pub(crate) fn insert_texts(
        &mut self,
        collection: &str,
        object: &Map<String, Json>,
        texts: &JsonTexts,
    ) -> Result<u64> {
        let target = self.catalog.collections[self.writable(collection)?].clone();
        let zone = self.catalog.zone()?;
        let mut values = target.defaults(zone)?;
        let given = self.fields_from_json(&target, object, texts, zone)?;
        let mut is_given = vec![false; values.len()];
        for (f, value) in given {
            values[f] = value;
            is_given[f] = true;
        }
        self.calculate_defaults(collection, &mut values, |f| is_given[f])?;
        // A default did not come from the caller, so it gets the check of the writer.
        self.insert_values(collection, id_from_json(object)?, &values, &is_given)
    }

    /// Changes the fields of a record that are in the JSON object.
    pub fn update_json(
        &mut self,
        collection: &str,
        id: u64,
        object: &Map<String, Json>,
    ) -> Result<()> {
        self.update_texts(collection, id, object, &JsonTexts::new())
    }

    pub(crate) fn update_texts(
        &mut self,
        collection: &str,
        id: u64,
        object: &Map<String, Json>,
        texts: &JsonTexts,
    ) -> Result<()> {
        let target = self.catalog.collections[self.writable(collection)?].clone();
        if id_from_json(object)?.is_some_and(|new| new != id) {
            return Err(InputError::new("the id of a record cannot change").into());
        }
        let zone = self.catalog.zone()?;
        let changes = self.fields_from_json(&target, object, texts, zone)?;
        self.update_values(collection, id, &changes, true)
    }

    /// Checks all links, unique values and changed rules, and makes the changes durable.
    pub fn commit(mut self) -> Result<()> {
        self.end_change()?;
        self.save_file_uses()?;
        self.write_all_indexes()?;
        for (c, next) in std::mem::take(&mut self.next_ids) {
            let key = self.catalog.collections[c].next_id_key();
            self.txn.put(SCHEMA_TREE, key.as_bytes(), &next.to_le_bytes())?;
        }
        self.save_numbers()?;
        if self.schema_changed {
            if self.catalog.has_exponent() {
                self.txn.use_feature(Feature::QueryExponents)?;
            }
            self.use_patterns()?;
            // A schema that the next look at the file refuses would close the file for everybody.
            self.catalog.validate()?;
            self.catalog.version =
                self.catalog.version.checked_add(1).ok_or_else(damaged_schema)?;
            let bytes = serde_json::to_vec(&self.catalog).map_err(|_| damaged_schema())?;
            self.txn.put(SCHEMA_TREE, CATALOG_KEY, &bytes)?;
            self.txn.put(SCHEMA_TREE, VERSION_KEY, &self.catalog.version.to_le_bytes())?;
        }
        let changed = self.catalog.collections.iter();
        let changed = changed.filter(|c| self.txn.has_changed(&c.records_tree()));
        self.last_changes.add(changed.map(|c| c.number), self.txn.next_txid());
        let has_notes = |c: &Collection| self.is_purge || self.txn.has_changed(&c.records_tree());
        // A client without the right to the notes can also purge a record, with the notes about it.
        if self.catalog.collections.iter().find(|c| c.memory).is_some_and(has_notes) {
            let notes = if self.is_purge { BTreeSet::new() } else { self.changed_notes };
            self.kept.add(self.txn.next_txid(), notes);
        }
        self.txn.commit()?;
        if self.is_purge {
            self.kept.clear();
        }
        Ok(())
    }

    /// Checks all rules that wait for the end of a change, and writes its line in the history.
    pub(crate) fn end_change(&mut self) -> Result<()> {
        self.check_limits()?;
        self.check_roles_are_kept()?;
        if self.change.schema {
            self.catalog.check_memory()?;
        }
        self.check_links()?;
        self.check_unique()?;
        self.check_all_conditions()?;
        self.check_places_of_roles()?;
        self.check_required_inserts()?;
        self.forget_purged()?;
        if self.change.work.has_memory_limit() {
            // The pages of these writes count too, and after this change nobody looks at its limit.
            self.write_all_indexes()?;
        }
        self.finish_change()?;
        self.check_file_uses()
    }

    fn next_id(&self, c: usize) -> Result<u64> {
        if let Some(next) = self.next_ids.get(&c) {
            return Ok(*next);
        }
        let key = self.catalog.collections[c].next_id_key();
        let stored = self.txn.tree(SCHEMA_TREE)?.get(key.as_bytes())?;
        stored.map_or(Ok(1), |bytes| decode_u64(&bytes))
    }

    pub(crate) fn load(&self, c: usize, id: u64) -> Result<Vec<Value<'static>>> {
        let collection = &self.catalog.collections[c];
        let bytes = self.stored(c, id)?.ok_or_else(|| no_record(&collection.name, id))?;
        let mut reader = Reader::new(&bytes, 0);
        let read = |field: &Field| Ok(Choices::decode(reader.value()?, &field.ty)?.into_owned());
        collection.fields.iter().map(read).collect()
    }

    pub(crate) fn stored(&self, c: usize, id: u64) -> Result<Option<Bytes>> {
        let tree = self.catalog.collections[c].records_tree();
        let bytes = self.txn.tree(&tree)?.get(&keys::record(id))?;
        self.change.work.add(bytes.as_ref().map_or(0, |bytes| bytes.len()));
        Ok(bytes)
    }

    /// Notes a record that got a new link or went away, for the check at the end.
    pub(crate) fn note_link(&mut self, c: usize, id: u64) {
        if self.link_targets.insert((c, id)) {
            self.change.work.hold(LINK_COST);
        }
    }

    fn add_to_index(&mut self, c: usize, f: usize, value: &Value<'_>, id: u64) -> Result<()> {
        let field = &self.catalog.collections[c].fields[f];
        if !field.indexed {
            return Ok(());
        }
        if let (Type::Link(target), Value::Int(to)) = (&field.ty, value) {
            let target = self.catalog.position(target)?;
            self.note_link(target, *to as u64);
        }
        self.change_index(c, f, keys::index(value, id), true)
    }

    fn remove_from_index(&mut self, c: usize, f: usize, value: &Value<'_>, id: u64) -> Result<()> {
        if self.catalog.collections[c].fields[f].indexed {
            self.change_index(c, f, keys::index(value, id), false)?;
        }
        Ok(())
    }

    pub(crate) fn change_index(
        &mut self,
        c: usize,
        f: usize,
        key: Vec<u8>,
        add: bool,
    ) -> Result<()> {
        let most = self.change.work.most_keys(MAX_INDEX_CHANGES);
        self.change.work.hold(key_cost(&key));
        let changes = self.index_changes.entry((c, f)).or_default();
        changes.push((key, add));
        if changes.len() < most { Ok(()) } else { self.write_index(c, f) }
    }

    /// Writes the waiting changes of all indexes of a collection.
    pub(crate) fn write_indexes(&mut self, c: usize) -> Result<()> {
        let of_collection = self.index_changes.range((c, 0)..(c + 1, 0));
        let fields: Vec<usize> = of_collection.map(|((_, f), _)| *f).collect();
        fields.into_iter().try_for_each(|f| self.write_index(c, f))
    }

    /// Writes the waiting changes of an index into its tree.
    pub(crate) fn write_index(&mut self, c: usize, f: usize) -> Result<()> {
        let Some(mut changes) = self.take_keys(c, f) else { return Ok(()) };
        if COMPACT_INDEXES {
            match self.txn.use_feature(Feature::CompactIndexes) {
                // An old file keeps its format until an upgrade.
                Ok(()) | Err(StoreError::OldFormat(_)) => {}
                Err(error) => return Err(error.into()),
            }
        }
        let tree = self.catalog.collections[c].index_tree(f);
        self.txn.change_ids(&tree, &mut changes)?;
        let unique = self.catalog.collections[c].is_unique(f);
        if unique {
            self.note_repeated(c, f, &changes)?;
        }
        self.check_memory()
    }

    /// Writes the waiting changes of all indexes.
    fn write_all_indexes(&mut self) -> Result<()> {
        while let Some((c, f)) = self.index_changes.keys().next().copied() {
            self.write_index(c, f)?;
        }
        Ok(())
    }
}

pub(crate) fn no_record(collection: &str, id: u64) -> InputError {
    InputError::new(format!("{collection} has no record {id}")).code(ErrorCode::RecordNotFound)
}

pub(crate) fn check_index_text(field: &str, value: &Value<'_>) -> Result<()> {
    if matches!(value, Value::Str(_)) && keys::index(value, 0).len() > honk_store::MAX_KEY_LEN {
        return Err(InputError::new(format!("the text in '{field}' is too long for an index"))
            .code(ErrorCode::InvalidValue)
            .hint("an indexed text has a maximum of approximately 980 bytes")
            .into());
    }
    Ok(())
}

/// Makes sure that each value fits its field. This runs before the first change.
pub(crate) fn check_values(collection: &Collection, values: &[Value<'_>]) -> Result<()> {
    if values.len() != collection.fields.len() {
        let (n, name) = (collection.fields.len(), &collection.name);
        return Err(InputError::new(format!("a record of {name} has {n} values")).into());
    }
    for (field, value) in collection.fields.iter().zip(values) {
        if !value.fits(&field.ty) {
            return Err(InputError::new(format!(
                "{} is not a valid {} for field '{}'",
                cut(&value.to_string()),
                field.ty,
                field.name
            ))
            .public(format!("a value is not a valid {} for field '{}'", field.ty, field.name))
            .code(ErrorCode::InvalidValue)
            .into());
        }
        if field.indexed {
            check_index_text(&field.name, value)?;
        }
    }
    check_required(collection, values)
}

pub(crate) fn inexact() -> InputError {
    InputError::new("a decimal must be a text, so it keeps all its digits")
        .code(ErrorCode::InvalidValue)
}

/// Reads the text of an id. An id has only one text, so `07` is wrong.
pub fn id_from_text(text: &str) -> Option<u64> {
    text.parse().ok().filter(|id: &u64| id.to_string() == text)
}

fn id_from_json(object: &Map<String, Json>) -> Result<Option<u64>> {
    match object.get(ID) {
        None | Some(Json::Null) => Ok(None),
        Some(id) => {
            Ok(Some(id.as_u64().or_else(|| id_from_text(id.as_str()?)).ok_or_else(|| {
                InputError::new(format!("{} is not a valid id", cut(&id.to_string())))
                    .public("this is not a valid id")
                    .code(ErrorCode::InvalidValue)
                    .hint("use a positive integer")
            })?))
        }
    }
}
