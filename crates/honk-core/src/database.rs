//! The database handle and read snapshots.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use std::{fs, io};

use honk_store::{
    Bytes, Error as StoreError, Feature, PAGE_SIZE, ReadTxn, Storage, Store, Tree, Usage,
    sync_parent,
};

use crate::ages::Ages;
use crate::catalog::INDEX_PREFIX;
use crate::check::{self, CheckReport};
use crate::crypt::{self, Secret};
use crate::error::{ErrorCode, InputError};
use crate::memory::Notes;
use crate::query::{self, Deadline, QueryOptions, QueryResult, RowSink};
use crate::record::Reader;
use crate::roles::{Access, Limits};
use crate::rule_time::RuleTime;
use crate::seen::LastChanges;
use crate::shared::Queue;
use crate::writer::{COMPACT_INDEXES, Writer};
use crate::{Catalog, Choices, Collection, Error, NoteRight, Result, Value, keys};

/// The tree for the schema and the id counters.
pub(crate) const SCHEMA_TREE: &str = "schema";
pub(crate) const CATALOG_KEY: &[u8] = b"catalog";
pub(crate) const VERSION_KEY: &[u8] = b"version";

/// The page cache of [`Database::open`] in bytes.
pub const DEFAULT_CACHE: usize = 1024 * PAGE_SIZE;

/// The least memory for the copy of the notes. It has a place for 10,000 short ones with the vectors of
/// the small model.
const LEAST_FOR_NOTES: usize = 16 << 20;

/// The encryption of a copy.
#[derive(Clone, Copy)]
pub(crate) enum Protect<'a> {
    /// As the original, with the same data key.
    Same,
    /// With a new data key and this secret, or without encryption.
    New(Option<&'a Secret>),
}

/// An open database. A clone shares the same file.
#[derive(Clone)]
pub struct Database {
    pub(crate) store: Store,
    /// The last decoded schema. A snapshot uses it only when the versions agree.
    catalog: Arc<Mutex<Arc<Catalog>>>,
    pub(crate) queue: Arc<Queue>,
    last_changes: LastChanges,
    pub(crate) ages: Ages,
    pub(crate) notes: Arc<Notes>,
}

impl Database {
    /// Creates a database file. It is an error if the file exists.
    pub fn create(path: impl AsRef<Path>) -> Result<Self> {
        Self::create_as(path, None)
    }

    /// Creates a database file, encrypted when there is a secret.
    pub fn create_as(path: impl AsRef<Path>, secret: Option<&Secret>) -> Result<Self> {
        Ok(Self::new(Store::create_with(path, |file| crypt::create(file, secret))?))
    }

    /// Opens a database file. One process can open a file at a time.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_as(path, None, DEFAULT_CACHE)
    }

    /// Opens an existing database with a page cache of `bytes`.
    pub fn open_with_cache(path: impl AsRef<Path>, bytes: usize) -> Result<Self> {
        Self::open_as(path, None, bytes)
    }

    /// The most bytes for a copy of the notes, beside a page cache of `cache` bytes. A recall uses the
    /// copy. When the notes need more, it reads them from the file, which is slower.
    pub fn memory_for_notes(cache: usize) -> usize {
        (cache / 2).max(LEAST_FOR_NOTES)
    }

    /// Opens an existing database with a page cache of `cache` bytes. An encrypted one needs its
    /// secret. With a secret, a database without encryption is an error, because somebody can have
    /// put it in the place of the encrypted one.
    pub fn open_as(path: impl AsRef<Path>, secret: Option<&Secret>, cache: usize) -> Result<Self> {
        let wrap = |file| crypt::open(file, secret);
        let notes = Arc::new(Notes::new(Self::memory_for_notes(cache)));
        Ok(Self { notes, ..Self::new(Store::open_with(path, cache / PAGE_SIZE, wrap)?) })
    }

    /// Replaces the password or the key file of an encrypted database. The data does not change, so
    /// a copy from before still opens with the old secret.
    ///
    /// After an error the file can have the old secret or the new one, so keep both until one opens it.
    pub fn change_secret(path: impl AsRef<Path>, old: &Secret, new: &Secret) -> Result<()> {
        // A file that does not open must keep its secret.
        let path = path.as_ref();
        drop(Store::open_with(path, 16, |file| crypt::open(file, Some(old)))?);
        Store::open_with(path, 16, |file| crypt::change(file, old, new))?;
        Ok(())
    }

    /// Returns `true` when the file is encrypted.
    pub fn is_encrypted(&self) -> bool {
        self.store.is_encrypted()
    }

    /// Creates a database in some storage, for example in one that fails for a test.
    pub fn create_in(storage: Box<dyn Storage>) -> Result<Self> {
        Ok(Self::new(Store::create_in(storage, 1024)?))
    }

    pub(crate) fn new(store: Store) -> Self {
        Self {
            store,
            catalog: Arc::default(),
            queue: Arc::default(),
            last_changes: LastChanges::default(),
            ages: Ages::default(),
            notes: Arc::new(Notes::new(LEAST_FOR_NOTES)),
        }
    }

    /// Takes a snapshot of the last commit. It does not wait for the writer.
    pub fn read(&self) -> Result<Snapshot> {
        let txn = self.store.read()?;
        let catalog = self.load_catalog(&txn.tree(SCHEMA_TREE)?)?;
        // A commit after the open can add the feature, and only the writer can see that without a wait.
        if self.store.opened_with(Feature::ChangedSchema) {
            catalog.check_retired(true)?;
        }
        let (last_changes, ages) = (self.last_changes.clone(), self.ages.clone());
        let kept = Arc::clone(&self.notes);
        Ok(Snapshot { txn, catalog, limits: None, hidden: None, last_changes, ages, kept })
    }

    /// Takes a snapshot that shows only what the role of the client permits.
    pub fn read_as(&self, access: Option<&Access>) -> Result<Snapshot> {
        let mut snapshot = self.read()?;
        if let Some(access) = access {
            let limits = snapshot.catalog.limits(access)?;
            snapshot.catalog = Arc::clone(&limits.catalog);
            snapshot.limits = Some(limits);
        }
        Ok(snapshot)
    }

    /// Starts the write transaction. It waits for the previous writer.
    pub fn write(&self) -> Result<Writer<'_>> {
        let txn = self.store.write()?;
        let catalog = self.load_catalog(&txn.tree(SCHEMA_TREE)?)?;
        catalog.check_retired(txn.has_feature(Feature::ChangedSchema))?;
        let (last_changes, ages) = (self.last_changes.clone(), self.ages.clone());
        Ok(Writer::new(txn, catalog, last_changes, ages, Arc::clone(&self.notes)))
    }

    /// Runs one query on a new snapshot.
    pub fn query(&self, text: &str, options: &QueryOptions) -> Result<QueryResult> {
        self.read()?.query(text, options)
    }

    /// Returns `true` when the file can be one commit older than the last one that returned. See
    /// [`Store::is_recovered`].
    pub fn is_recovered(&self) -> bool {
        self.store.is_recovered()
    }

    /// Reads the complete file and checks pages, records, indexes and links. Writers can work
    /// while it runs.
    pub fn check(&self) -> Result<CheckReport> {
        let report = self.store.check()?;
        let has_feature = || self.store.features().contains(&Feature::ChangedSchema);
        let had_feature = has_feature();
        let snapshot = self.read()?;
        // Another writer can add the feature at this moment.
        if had_feature == has_feature() {
            snapshot.catalog.check_retired(had_feature)?;
        }
        check::run(&report, &snapshot, &RuleTime::default())
    }

    /// Copies the last commit to a new file, and checks all of the copy. Writers can work while it
    /// runs. It is an error if the file exists.
    ///
    /// The copy has the name `path` with `.partial` until the check is complete. Thus a file with
    /// the name `path` is always a good backup.
    pub fn backup(&self, path: impl AsRef<Path>) -> Result<CheckReport> {
        self.backup_within(path, None, |_| Ok(()))
    }

    /// The same, but fails when the rules need more than this time to check the copy. The time to
    /// copy and to read the records does not count. A server needs such a limit for slow patterns.
    ///
    /// `finish` gets the complete copy before it has its name, for example to change who can read it.
    pub fn backup_within(
        &self,
        path: impl AsRef<Path>,
        rules: Option<Duration>,
        finish: impl FnOnce(&Path) -> io::Result<()>,
    ) -> Result<CheckReport> {
        self.copy_to(path.as_ref(), rules, |to| self.store.backup(to), finish)
    }

    /// Writes the last commit to a new file as [`Self::backup`] does, but in the newest format and
    /// without free pages.
    pub(crate) fn rebuild(&self, path: &Path, protect: Protect<'_>) -> Result<CheckReport> {
        let has_ids = |tree: &str| COMPACT_INDEXES && tree.starts_with(INDEX_PREFIX);
        let copy = |to: &Path| match protect {
            Protect::Same => self.store.rebuild(to, has_ids),
            Protect::New(secret) => {
                self.store.rebuild_with(to, has_ids, |file| crypt::create(file, secret))
            }
        };
        self.copy_to(path, None, copy, |_| Ok(()))
    }

    fn copy_to(
        &self,
        path: &Path,
        rules: Option<Duration>,
        copy: impl FnOnce(&Path) -> honk_store::Result<Store>,
        finish: impl FnOnce(&Path) -> io::Result<()>,
    ) -> Result<CheckReport> {
        if path.try_exists().map_err(StoreError::from)? {
            return Err(StoreError::from(io::Error::from(io::ErrorKind::AlreadyExists)).into());
        }
        let mut partial = path.as_os_str().to_owned();
        partial.push(".partial");
        let copy = Self::new(copy(partial.as_ref())?);
        let report = copy
            .store
            .check()
            .map_err(Error::from)
            .and_then(|pages| check::run(&pages, &copy.read()?, &RuleTime::new(rules)));
        drop(copy);
        let report = report.and_then(|report| {
            finish(partial.as_ref())
                .and_then(|()| fs::rename(&partial, path))
                .and_then(|()| sync_parent(path))
                .map_err(StoreError::from)?;
            Ok(report)
        });
        if report.is_err() {
            // The first error is the one to report.
            let _ = fs::remove_file(&partial);
        }
        report
    }

    /// Returns `true` when the file has the first format, which does not have choices and rules.
    /// [`Self::upgrade`] changes it.
    pub fn is_old_format(&self) -> bool {
        self.store.is_old_format()
    }

    /// The size and the use of the file. It waits for the current commit.
    pub fn usage(&self) -> Usage {
        self.store.usage()
    }

    fn load_catalog(&self, schema: &Tree<'_>) -> Result<Arc<Catalog>> {
        let Some(version) = schema.get(VERSION_KEY)? else { return Ok(Arc::default()) };
        let version = decode_u64(&version)?;
        let lock = || self.catalog.lock().unwrap_or_else(PoisonError::into_inner);
        let cached = Arc::clone(&lock());
        if cached.version == version {
            return Ok(cached);
        }
        let bytes = schema.get(CATALOG_KEY)?.ok_or_else(damaged_schema)?;
        let catalog: Catalog = serde_json::from_slice(&bytes).map_err(|_| damaged_schema())?;
        let valid = catalog.validate();
        if let Err(error) = &valid
            && error.by_version
        {
            // Another version had other limits or other patterns. The file is good.
            let hint = "another version saved it, and this one refuses it. To see and remove what \
                        this version refuses: honk repair FILE";
            return Err(InputError::new(&error.message).hint(hint).into());
        }
        if valid.is_err() || catalog.version != version {
            return Err(damaged_schema());
        }
        let catalog = Arc::new(catalog);
        *lock() = Arc::clone(&catalog);
        Ok(catalog)
    }
}

pub(crate) fn decode_u64(bytes: &[u8]) -> Result<u64> {
    let bytes = bytes.try_into().map_err(|_| damaged_schema())?;
    Ok(u64::from_le_bytes(bytes))
}

pub(crate) fn damaged_schema() -> Error {
    honk_store::Error::Corrupt("the schema is not valid".into()).into()
}

/// A consistent view of the database at one commit.
pub struct Snapshot {
    txn: ReadTxn,
    /// For a client with a role, only the collections that it can see.
    catalog: Arc<Catalog>,
    pub(crate) limits: Option<Limits>,
    /// The memory, when the client must not learn that it is there. The history leaves its notes out.
    pub(crate) hidden: Option<Collection>,
    last_changes: LastChanges,
    pub(crate) ages: Ages,
    pub(crate) kept: Arc<Notes>,
}

/// The trees that a query reads: a snapshot, or a transaction with its changes until now.
pub(crate) trait View {
    fn tree(&self, name: &str) -> Result<Tree<'_>>;

    fn records(&self, collection: &Collection) -> Result<Tree<'_>> {
        self.tree(&collection.records_tree())
    }

    /// The number of records in a collection.
    fn count(&self, collection: &Collection) -> Result<u64> {
        Ok(self.records(collection)?.len())
    }
}

impl View for Snapshot {
    fn tree(&self, name: &str) -> Result<Tree<'_>> {
        Ok(self.txn.tree(name)?)
    }
}

impl Snapshot {
    /// Without a right, the memory is not in the schema, so no query, link, export or list can find it.
    pub(crate) fn limit_notes(&mut self, notes: NoteRight) {
        if notes == NoteRight::Write {
            return;
        }
        let memory = self.catalog.memory().cloned();
        // Also without a memory, because the first note of a client with the right makes it.
        Arc::make_mut(&mut self.catalog).notes = notes;
        let Some(memory) = memory.filter(|_| notes == NoteRight::None) else { return };
        Arc::make_mut(&mut self.catalog).collections.retain(|collection| !collection.memory);
        self.hidden = Some(memory);
    }

    /// The schema at this commit.
    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    /// The number of this commit.
    pub(crate) fn commit(&self) -> u64 {
        self.txn.txid()
    }

    /// For the schema and for each collection: a number that changes when it changes.
    pub(crate) fn versions_of(&self, collections: &BTreeSet<u32>) -> Vec<u64> {
        let now = self.txn.txid();
        let last = collections.iter().map(|number| self.last_changes.of(*number, now));
        std::iter::once(self.catalog.version).chain(last).collect()
    }

    /// A number that is the same as long as the records of a collection are the same.
    pub(crate) fn last_change_of(&self, collection: u32) -> u64 {
        self.last_changes.of(collection, self.txn.txid())
    }

    /// The number of records in a collection. It is an error when [`Self::sees_all`] is `false`.
    pub fn count(&self, collection: &Collection) -> Result<u64> {
        if !self.sees_all(collection) {
            self.refuse_role()?;
        }
        Ok(self.records(collection)?.len())
    }

    /// Finds a record by id.
    pub fn get(&self, collection: &str, id: u64) -> Result<Option<Record<'_>>> {
        let collection = self.catalog.collection(collection)?;
        Ok(self.stored(collection, id)?.map(|bytes| Record { collection, bytes }))
    }

    /// The bytes of a record, or `None` when it does not exist for this client.
    pub(crate) fn stored(&self, collection: &Collection, id: u64) -> Result<Option<Bytes>> {
        self.stored_until(collection, id, Deadline::for_one_record())
    }

    /// The same, when the condition of a role must stop at a time.
    pub(crate) fn stored_until(
        &self,
        collection: &Collection,
        id: u64,
        end: Deadline,
    ) -> Result<Option<Bytes>> {
        let bytes = self.records(collection)?.get(&keys::record(id))?;
        if let (Some(limits), Some(bytes)) = (&self.limits, &bytes)
            && !limits.shows(collection, id, bytes, end)?
        {
            return Ok(None);
        }
        Ok(bytes)
    }

    /// Fails for a client with a role.
    pub(crate) fn refuse_role(&self) -> Result<()> {
        match self.limits {
            Some(_) => Err(InputError::new("a client with a role cannot read this")
                .code(ErrorCode::NotAllowed)
                .into()),
            None => Ok(()),
        }
    }

    /// Runs a HonkQuery.
    pub fn query(&self, text: &str, options: &QueryOptions) -> Result<QueryResult> {
        query::run(self, text, options, None)
    }

    /// Runs a HonkQuery and gives each row to `sink`. The result has no rows.
    pub fn query_into(
        &self,
        text: &str,
        options: &QueryOptions,
        sink: &mut dyn RowSink,
    ) -> Result<QueryResult> {
        query::run(self, text, options, Some(sink))
    }

    pub(crate) fn tree(&self, name: &str) -> Result<Tree<'_>> {
        Ok(self.txn.tree(name)?)
    }

    pub(crate) fn records(&self, collection: &Collection) -> Result<Tree<'_>> {
        self.tree(&collection.records_tree())
    }
}

/// One record. It borrows the cached page, so a read makes no copy.
#[derive(Debug)]
pub struct Record<'s> {
    collection: &'s Collection,
    bytes: Bytes,
}

impl Record<'_> {
    /// Reads one field.
    pub fn value(&self, field: &str) -> Result<Value<'_>> {
        let index = self.collection.field(field)?;
        Choices::decode(Reader::new(&self.bytes, 0).nth(index)?, &self.collection.fields[index].ty)
    }
}
