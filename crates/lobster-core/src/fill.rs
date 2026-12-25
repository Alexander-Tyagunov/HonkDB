//! Fills an index from all records of a collection, or empties it, one part at a time. A part has a
//! fixed size, so the keys of a large collection are never all in the memory.

use lobster_store::Direction;

use crate::database::damaged_schema;
use crate::writer::{KeyChanges, Writer};
use crate::{Collection, Result, keys};

/// The bytes for the keys of one part. The tree gets them in their order, so more of them are faster.
const MAX_PART: usize = if cfg!(test) { 2_000 } else { 16 << 20 };
/// The bytes that a key needs in the memory, more than its own.
const KEY_COST: usize = 48;

/// The keys of one part, and the first key of the next one.
type Part = (KeyChanges, Option<Vec<u8>>);

impl Writer<'_> {
    /// Adds the key of each record to an index. `key` gets the id and the bytes of a record, and
    /// returns `None` for a record that is not in the index. The index must be empty.
    pub(crate) fn fill_index(
        &mut self,
        c: usize,
        slot: usize,
        key: impl Fn(&Collection, u64, &[u8]) -> Result<Option<Vec<u8>>>,
    ) -> Result<()> {
        let mut next = Some(Vec::new());
        while let Some(start) = next {
            let part = self.read_part(c, &start, &key).inspect_err(|_| {
                // The parts before this one are in the tree already.
                if !start.is_empty() {
                    self.change.work.stop();
                }
            });
            let (entries, rest) = part?;
            self.index_changes.insert((c, slot), entries);
            self.write_index(c, slot)?;
            next = rest;
        }
        Ok(())
    }

    fn read_part(
        &self,
        c: usize,
        start: &[u8],
        key: &impl Fn(&Collection, u64, &[u8]) -> Result<Option<Vec<u8>>>,
    ) -> Result<Part> {
        let collection = &self.catalog.collections[c];
        let records = self.txn.tree(&collection.records_tree())?;
        let mut range = records.range(start, None, Direction::Forward)?;
        let (mut entries, mut used) = (Vec::new(), 0);
        while let Some(entry) = range.next_entry()? {
            let id = keys::id_of(entry.key()).ok_or_else(damaged_schema)?;
            let bytes = entry.value()?;
            let new = key(collection, id, &bytes)?;
            // The commit writes the key too.
            let len = new.as_ref().map_or(0, Vec::len);
            self.change.work.step(bytes.len() + len)?;
            let Some(new) = new else { continue };
            entries.push((new, true));
            used += len + KEY_COST;
            if used >= MAX_PART {
                let next = id.checked_add(1).map(|id| keys::record(id).to_vec());
                return Ok((entries, next));
            }
        }
        Ok((entries, None))
    }

    /// Removes all entries of an index, also the ones that wait for a write.
    pub(crate) fn clear_index(&mut self, c: usize, slot: usize) -> Result<()> {
        self.index_changes.remove(&(c, slot));
        loop {
            let entries = self.first_keys(c, slot)?;
            if entries.is_empty() {
                return Ok(());
            }
            self.index_changes.insert((c, slot), entries);
            self.write_index(c, slot)?;
        }
    }

    /// The first keys of an index, to remove them.
    fn first_keys(&self, c: usize, slot: usize) -> Result<KeyChanges> {
        let tree = self.txn.tree(&self.catalog.collections[c].index_tree(slot))?;
        let mut range = tree.range(&[], None, Direction::Forward)?;
        let (mut entries, mut used) = (Vec::new(), 0);
        while used < MAX_PART
            && let Some(entry) = range.next_entry()?
        {
            let key = entry.key();
            self.change.work.step(key.len())?;
            used += key.len() + KEY_COST;
            entries.push((key.to_vec(), false));
        }
        Ok(entries)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use crate::test_dir::TestDir;
    use crate::{Database, Field, QueryOptions, Replace, Type, Value};

    /// One part has about 30 keys here, so the indexes below need many parts.
    #[test]
    fn an_index_of_many_parts_has_each_record_one_time() {
        let dir = TestDir::new("fill-parts");
        let db = Database::create(dir.join("a.lobster")).unwrap();
        db.change(|w| {
            let fields = vec![Field::new("name", Type::String), Field::new("n", Type::Int)];
            w.create_collection("a", fields)?;
            for n in 0..1_000_i64 {
                // The order of the names is not the order of the ids.
                let name = format!("name {}", n * 7 % 10);
                w.insert("a", None, &[Value::Str(name.into()), Value::Int(n * 13 % 1_000)])?;
            }
            Ok(())
        })
        .unwrap();
        let rows = |query: &str| {
            let answer = db.query(query, &QueryOptions::default()).unwrap();
            answer.rows.len()
        };
        db.change(|w| {
            w.create_index("a", "name")?;
            w.create_index("a", "n")?;
            w.set_unique_together("a", vec![vec!["name".into(), "n".into()]])
        })
        .unwrap();
        db.check().unwrap();
        assert_eq!(rows("a | where name = \"name 3\" | select id"), 100);
        assert_eq!(rows("a | where n >= 990 | select id"), 10);

        // The keys of the texts go away, and the keys of the choices come.
        db.change(|w| {
            let names: Vec<String> = (0..9).map(|n| format!("name {n}")).collect();
            let replace = Replace::from([("name 9".to_owned(), None)]);
            w.set_choices("a", "name", &names, &replace)
        })
        .unwrap();
        db.check().unwrap();
        assert_eq!(rows("a | where name = \"name 3\" | select id"), 100);
        assert_eq!(rows("a | where name = null | select id"), 100);

        db.change(|w| w.set_unique_together("a", Vec::new())).unwrap();
        db.check().unwrap();
    }

    /// The first parts of the index are in the transaction when the long text comes.
    #[test]
    fn nobody_can_save_a_part_of_an_index() {
        let dir = TestDir::new("fill-error");
        let db = Database::create(dir.join("a.lobster")).unwrap();
        db.change(|w| {
            w.create_collection("a", vec![Field::new("name", Type::String)])?;
            for n in 0..200 {
                let name = if n == 199 { "x".repeat(2_000) } else { n.to_string() };
                w.insert("a", None, &[Value::Str(name.into())])?;
            }
            Ok(())
        })
        .unwrap();
        let error = db
            .change(|w| {
                assert!(w.create_index("a", "name").unwrap_err().to_string().contains("too long"));
                Ok(())
            })
            .unwrap_err();
        assert!(error.to_string().contains("stopped before its end"), "{error}");
        db.check().unwrap();
    }
}
