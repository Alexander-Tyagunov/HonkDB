//! The database of a window: a file on this computer, or a database on another one.
//!
//! The views read both in the same way. All that changes the structure needs the file itself, see
//! [`Database::file`].

use std::sync::Arc;

use honk_core::{
    Catalog, ChangeInfo, Collection, File, NoteRight, QueryOptions, QueryResult, RecordChange,
    Result, Value,
};

use crate::cloud::{Cloud, Row, View};

/// A cheap copy of the same database for work on another thread.
#[derive(Clone)]
pub enum Database {
    File(honk_core::Database),
    Cloud(Cloud),
}

impl From<honk_core::Database> for Database {
    fn from(db: honk_core::Database) -> Self {
        Self::File(db)
    }
}

impl Database {
    pub fn file(&self) -> Option<&honk_core::Database> {
        match self {
            Self::File(db) => Some(db),
            Self::Cloud(_) => None,
        }
    }

    pub fn cloud(&self) -> Option<&Cloud> {
        match self {
            Self::File(_) => None,
            Self::Cloud(cloud) => Some(cloud),
        }
    }

    /// The data for work on another thread. A remote database blocks this thread at each request.
    pub fn read(&self) -> Result<Snapshot> {
        Ok(match self {
            Self::File(db) => Snapshot::File(db.read()?.into()),
            Self::Cloud(cloud) => Snapshot::Cloud(cloud.read()),
        })
    }

    /// The data for the next frame of the window. It never waits, see [`crate::cloud::is_waiting`].
    pub fn look(&self) -> Result<Snapshot> {
        match self {
            Self::File(_) => self.read(),
            Self::Cloud(cloud) => Ok(Snapshot::Cloud(cloud.look())),
        }
    }

    /// Runs a query on the newest data. Only for work on another thread.
    pub fn query(&self, query: &str, options: &QueryOptions) -> Result<QueryResult> {
        self.read()?.query(query, options)
    }
}

/// What a window or some work reads.
pub enum Snapshot {
    File(Box<honk_core::Snapshot>),
    Cloud(View),
}

/// A record.
pub enum Record<'s> {
    File(honk_core::Record<'s>),
    Cloud(Arc<Row>),
}

impl Record<'_> {
    pub fn value(&self, field: &str) -> Result<Value<'_>> {
        match self {
            Self::File(record) => record.value(field),
            Self::Cloud(row) => row.value(field),
        }
    }
}

impl Snapshot {
    pub fn file(&self) -> Option<&honk_core::Snapshot> {
        match self {
            Self::File(snapshot) => Some(snapshot),
            Self::Cloud(_) => None,
        }
    }

    pub fn catalog(&self) -> &Catalog {
        match self {
            Self::File(snapshot) => snapshot.catalog(),
            Self::Cloud(view) => &view.schema().catalog,
        }
    }

    /// What the person can do with the notes of agents. The app does not show the ones of a database on
    /// another computer yet.
    pub fn note_right(&self) -> NoteRight {
        self.file().map_or(NoteRight::None, honk_core::Snapshot::note_right)
    }

    /// Whether the person can add, change and delete records of this collection.
    pub fn can_write(&self, collection: &str) -> bool {
        match self {
            Self::File(_) => true,
            Self::Cloud(view) => view.schema().writable.contains(collection),
        }
    }

    pub fn can_read_history(&self) -> bool {
        match self {
            Self::File(_) => true,
            Self::Cloud(view) => view.schema().can_read_history,
        }
    }

    pub fn query(&self, query: &str, options: &QueryOptions) -> Result<QueryResult> {
        match self {
            Self::File(snapshot) => snapshot.query(query, options),
            Self::Cloud(view) => view.query(query, options),
        }
    }

    pub fn get(&self, collection: &str, id: u64) -> Result<Option<Record<'_>>> {
        Ok(match self {
            Self::File(snapshot) => snapshot.get(collection, id)?.map(Record::File),
            Self::Cloud(view) => view.get(collection, id)?.map(Record::Cloud),
        })
    }

    pub fn computed_values(&self, collection: &str, id: u64) -> Result<Vec<Value<'static>>> {
        match self {
            Self::File(snapshot) => snapshot.computed_values(collection, id),
            Self::Cloud(view) => {
                Ok(view.get(collection, id)?.map(|row| row.computed().to_vec()).unwrap_or_default())
            }
        }
    }

    pub fn count(&self, collection: &Collection) -> Result<u64> {
        match self {
            Self::File(snapshot) => snapshot.count(collection),
            Self::Cloud(view) => view.count(collection),
        }
    }

    /// The content of the file in a field of a record.
    pub fn content(&self, place: (&str, u64, &str), file: &File) -> Result<Vec<u8>> {
        match self {
            Self::File(snapshot) => snapshot.content(file),
            Self::Cloud(view) => view.content(place.0, place.1, place.2, file),
        }
    }

    /// Another number when the data can be other data.
    pub fn last_change(&self) -> Option<u64> {
        match self {
            Self::File(snapshot) => snapshot.last_change().unwrap_or_default(),
            Self::Cloud(view) => Some(view.generation()),
        }
    }

    /// The last changes, the newest first.
    pub fn changes(&self, limit: usize) -> Result<Vec<ChangeInfo>> {
        match self {
            Self::File(snapshot) => snapshot.changes(None, limit),
            Self::Cloud(view) => view.changes(limit),
        }
    }

    pub fn changed_records(&self, change: u64, limit: usize) -> Result<Vec<RecordChange>> {
        match self {
            Self::File(snapshot) => snapshot.changed_records(change, limit),
            Self::Cloud(view) => view.changed_records(change, limit),
        }
    }

    pub fn record_history(&self, name: &str, id: u64, limit: usize) -> Result<Vec<RecordChange>> {
        match self {
            Self::File(snapshot) => snapshot.record_history(name, id, limit),
            Self::Cloud(view) => view.record_history(name, id, limit),
        }
    }
}
