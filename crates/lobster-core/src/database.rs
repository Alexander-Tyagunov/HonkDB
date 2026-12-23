//! The database handle and read snapshots.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::{fs, io};

use lobster_store::{
    Bytes, Error as StoreError, PAGE_SIZE, ReadTxn, Storage, Store, Tree, Usage, sync_parent,
};

use crate::catalog::INDEX_PREFIX;
use crate::check::{self, CheckReport};
use crate::error::InputError;
use crate::query::{self, QueryOptions, QueryResult};
use crate::record::Reader;
use crate::roles::{Access, Limits};
use crate::shared::Queue;
use crate::writer::{COMPACT_INDEXES, Writer};
use crate::{Catalog, Choices, Collection, Result, Value, keys};

/// The tree for the schema and the id counters.
pub(crate) const SCHEMA_TREE: &str = "schema";
pub(crate) const CATALOG_KEY: &[u8] = b"catalog";
pub(crate) const VERSION_KEY: &[u8] = b"version";

/// An open database. A clone shares the same file.
#[derive(Clone)]
pub struct Database {
    store: Store,
    /// The last decoded schema. A snapshot uses it only when the versions agree.
    catalog: Arc<Mutex<Arc<Catalog>>>,
    pub(crate) queue: Arc<Queue>,
}

impl Database {
    /// Creates a database file. It is an error if the file exists.
    pub fn create(path: impl AsRef<Path>) -> Result<Self> {
        Ok(Self::new(Store::create(path)?))
    }

    /// Opens a database file. One process can open a file at a time.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Ok(Self::new(Store::open(path)?))
    }

    /// Opens an existing database with a page cache of `bytes`.
    pub fn open_with_cache(path: impl AsRef<Path>, bytes: usize) -> Result<Self> {
        Ok(Self::new(Store::open_with_cache(path, bytes / PAGE_SIZE)?))
    }

    /// Creates a database in some storage, for example in one that fails for a test.
    pub fn create_in(storage: Box<dyn Storage>) -> Result<Self> {
        Ok(Self::new(Store::create_in(storage, 1024)?))
    }

    fn new(store: Store) -> Self {
        Self { store, catalog: Arc::default(), queue: Arc::default() }
    }

    /// Takes a snapshot of the last commit. It does not wait for the writer.
    pub fn read(&self) -> Result<Snapshot> {
        let txn = self.store.read()?;
        let catalog = self.load_catalog(&txn.tree(SCHEMA_TREE)?)?;
        Ok(Snapshot { txn, catalog, limits: None })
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
        Ok(Writer::new(txn, Arc::unwrap_or_clone(catalog)))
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
        check::run(&self.store.check()?, &self.read()?)
    }

    /// Copies the last commit to a new file, and checks all of the copy. Writers can work while it
    /// runs. It is an error if the file exists.
    ///
    /// The copy has the name `path` with `.partial` until the check is complete. Thus a file with
    /// the name `path` is always a good backup.
    pub fn backup(&self, path: impl AsRef<Path>) -> Result<CheckReport> {
        self.copy_to(path.as_ref(), |to| self.store.backup(to))
    }

    /// Writes the last commit to a new file as [`Self::backup`] does, but in the newest format and
    /// without free pages.
    pub(crate) fn rebuild(&self, path: &Path) -> Result<CheckReport> {
        self.copy_to(path, |to| {
            self.store.rebuild(to, |tree| COMPACT_INDEXES && tree.starts_with(INDEX_PREFIX))
        })
    }

    fn copy_to(
        &self,
        path: &Path,
        copy: impl FnOnce(&Path) -> lobster_store::Result<Store>,
    ) -> Result<CheckReport> {
        if path.try_exists().map_err(StoreError::from)? {
            return Err(StoreError::from(io::Error::from(io::ErrorKind::AlreadyExists)).into());
        }
        let mut partial = path.as_os_str().to_owned();
        partial.push(".partial");
        let copy = Self::new(copy(partial.as_ref())?);
        let report = copy.check();
        drop(copy);
        let report = report.and_then(|report| {
            fs::rename(&partial, path)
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
        if catalog.validate().is_err() || catalog.version != version {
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

pub(crate) fn damaged_schema() -> crate::Error {
    lobster_store::Error::Corrupt("the schema is not valid".into()).into()
}

/// A consistent view of the database at one commit.
pub struct Snapshot {
    txn: ReadTxn,
    /// For a client with a role, only the collections that it can see.
    catalog: Arc<Catalog>,
    pub(crate) limits: Option<Limits>,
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
    /// The schema at this commit.
    pub fn catalog(&self) -> &Catalog {
        &self.catalog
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
        let bytes = self.records(collection)?.get(&keys::record(id))?;
        if let (Some(limits), Some(bytes)) = (&self.limits, &bytes)
            && !limits.shows(collection, id, bytes)?
        {
            return Ok(None);
        }
        Ok(bytes)
    }

    /// Fails for a client with a role.
    pub(crate) fn refuse_role(&self) -> Result<()> {
        match self.limits {
            Some(_) => Err(InputError::new("a client with a role cannot read this").into()),
            None => Ok(()),
        }
    }

    /// Runs a LobsterQuery.
    pub fn query(&self, text: &str, options: &QueryOptions) -> Result<QueryResult> {
        query::run(self, text, options)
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
