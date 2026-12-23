//! The records of an earlier time: `orders as of "2026-12-01"`.
//!
//! The file has the records of today, and the history has the state before each change. Thus the
//! records of an earlier time are those of today, except for the ones that changed later. The first
//! state of such a record after that time is what it was. A query with `as of` reads all records,
//! because the indexes know only the values of today.

use std::collections::{BTreeMap, HashSet, btree_map::Entry};

use lobster_store::{Direction, Tree};

use super::ast::AsOf;
use super::bind::{self, Binder, Bound};
use super::budget::Budget;
use super::expr::Expr;
use super::parser::AS_OF;
use crate::database::damaged_schema;
use crate::history::{State, all_of, parts};
use crate::{
    Catalog, Collection, InputError, Result, Snapshot, Timestamp, Type, Value, Zone, keys, record,
};

/// An earlier state of the database.
#[derive(Debug)]
pub(crate) enum Moment {
    /// After the change with this number.
    After(u64),
    /// After the last change that is not later than this.
    At(Timestamp),
}

/// Reads the time of a query.
pub(super) fn moment(
    catalog: &Catalog,
    source: &Collection,
    as_of: &AsOf,
    zone: Zone,
) -> bind::Result<Moment> {
    let expr = match as_of {
        AsOf::Change(change) => return Ok(Moment::After(*change)),
        AsOf::Time(expr) => expr,
    };
    // The time is the same for all records, so it cannot use a field.
    let mut binder = Binder::new(catalog, source, zone);
    binder.scope.clear();
    binder.source = None;
    let wrong =
        || InputError::new("as of needs a date or a time").hint(AS_OF).at(expr.span.clone());
    let value = match binder.expr(expr).map_err(|error| error.hint(AS_OF))?.0 {
        Expr::Const(value) => value,
        _ => return Err(wrong()),
    };
    let value = match &value {
        Value::Str(text) => Value::from_text(text, &Type::Date, zone)
            .or_else(|_| Value::from_text(text, &Type::Timestamp, zone))
            .map_err(|_| wrong())?,
        other => other.borrow(),
    };
    match value {
        Value::Date(date) => Ok(Moment::At(zone.last_moment(date))),
        Value::Timestamp(at) => Ok(Moment::At(at)),
        _ => Err(wrong()),
    }
}

/// The memory of one record without its bytes.
const ENTRY: usize = 64;

/// The records of a collection that changed later. `None` did not exist at that time.
type Records = BTreeMap<u64, Option<Vec<u8>>>;

/// What is different at an earlier time.
#[derive(Default)]
pub(crate) struct Past {
    /// The records by the number of their collection.
    records: BTreeMap<u32, Records>,
    /// For each link that `has()` uses: the number of its collection, and the targets of the
    /// changed records.
    reverse: Vec<(u32, HashSet<i64>)>,
    /// How many records are missing, because somebody removed their states for ever.
    purged: u64,
    /// The last change that the query sees.
    change: u64,
}

impl Past {
    pub(super) fn read(
        snapshot: &Snapshot,
        bound: &Bound<'_>,
        moment: &Moment,
        budget: &mut Budget,
    ) -> Result<Self> {
        let change = match moment {
            Moment::After(change) => snapshot.known_change(*change)?,
            Moment::At(at) => snapshot.change_at(*at)?,
        };
        let mut past = Self { change, ..Self::default() };
        let reverse = bound.reverse.iter().map(|(collection, _)| *collection);
        for collection in bound.linked.iter().copied().chain(reverse).chain([bound.source]) {
            if !past.records.contains_key(&collection.number) {
                let records = past.changed(snapshot, collection, budget)?;
                past.records.insert(collection.number, records);
            }
        }
        for (collection, field) in &bound.reverse {
            let mut targets = HashSet::new();
            for bytes in past.records[&collection.number].values().flatten() {
                if let Value::Int(id) = record::Reader::new(bytes, 0).nth(*field)? {
                    budget.take(ENTRY)?;
                    targets.insert(id);
                }
            }
            past.reverse.push((collection.number, targets));
        }
        Ok(past)
    }

    fn changed(
        &mut self,
        snapshot: &Snapshot,
        collection: &Collection,
        budget: &mut Budget,
    ) -> Result<Records> {
        let mut records = Records::new();
        let tree = snapshot.tree(&collection.history_tree())?;
        let mut range = tree.range(&all_of(self.change).end, None, Direction::Forward)?;
        while let Some(entry) = range.next_entry()? {
            let (_, first) = parts(entry.key())?;
            let (count, state) = collection.entry(&entry.value()?)?;
            let bytes = match state {
                State::Record(fields) => {
                    let values: Vec<_> = fields.into_iter().map(|(_, value)| value).collect();
                    Some(record::encode(&collection.fields, &values))
                }
                State::Absent => None,
                State::Purged => {
                    self.purged += u64::from(!records.contains_key(&first));
                    None
                }
            };
            let end = first.checked_add(count).ok_or_else(damaged_schema)?;
            for id in first..end {
                budget.step()?;
                // The first change after the time has the state of that time.
                if let Entry::Vacant(place) = records.entry(id) {
                    budget.take(ENTRY + bytes.as_ref().map_or(0, Vec::len))?;
                    place.insert(bytes.clone());
                }
            }
        }
        Ok(records)
    }

    /// The text for the plan.
    pub(super) fn describe(&self) -> String {
        let mut text = format!(" as of change {}", self.change);
        if self.purged > 0 {
            text.push_str(&format!(", records removed for ever: {}", self.purged));
        }
        text
    }

    /// The record at the earlier time, or `None` when it is the one of today.
    pub(super) fn get(&self, collection: &Collection, id: u64) -> Option<Option<&[u8]>> {
        let record = self.records.get(&collection.number)?.get(&id)?;
        Some(record.as_deref())
    }

    /// Finds a record that had a link to `id`. `index` is the index of the link, as of today.
    pub(super) fn has(&self, reverse: usize, index: &Tree<'_>, id: &Value<'_>) -> Result<bool> {
        let (collection, targets) = &self.reverse[reverse];
        if matches!(id, Value::Int(id) if targets.contains(id)) {
            return Ok(true);
        }
        let changed = &self.records[collection];
        let mut start = Vec::new();
        keys::encode(id, &mut start);
        let end = keys::successor(start.clone());
        let mut range = index.range(&start, end.as_deref(), Direction::Forward)?;
        while let Some(entry) = range.next_entry()? {
            let from = keys::id_of(entry.key()).ok_or_else(damaged_schema)?;
            if !changed.contains_key(&from) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Reads all records of a collection in the order of their ids, until `visit` returns `false`.
    pub(super) fn scan(
        &self,
        records: &Tree<'_>,
        collection: &Collection,
        mut visit: impl FnMut(u64, &[u8]) -> Result<bool>,
    ) -> Result<()> {
        let mut changed = self.records[&collection.number].iter().peekable();
        let mut entries = records.range(&[], None, Direction::Forward)?;
        while let Some(entry) = entries.next_entry()? {
            let id = keys::id_of(entry.key()).ok_or_else(damaged_schema)?;
            while let Some((before, bytes)) = changed.next_if(|(before, _)| **before < id) {
                if let Some(bytes) = bytes
                    && !visit(*before, bytes)?
                {
                    return Ok(());
                }
            }
            let more = match changed.next_if(|(changed, _)| **changed == id) {
                Some((_, Some(bytes))) => visit(id, bytes)?,
                Some((_, None)) => true,
                None => visit(id, &entry.value()?)?,
            };
            if !more {
                return Ok(());
            }
        }
        for (id, bytes) in changed {
            if let Some(bytes) = bytes
                && !visit(*id, bytes)?
            {
                break;
            }
        }
        Ok(())
    }
}
