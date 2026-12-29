//! Compares, saves and deletes the record of the panel, and writes its files on the disk.

use std::collections::HashMap;
use std::path::Path;
use std::{fs, io};

use honk_core::{Catalog, Collection, Database, File, InputError, Type, Value, Writer, write_copy};

use crate::history;

/// The text and the value of each field that the user saw before an edit. The text tells what the user
/// changed. The value tells what somebody else changed, also a file with the same name and size.
pub(super) type Start = Vec<(String, Value<'static>)>;

/// The result of a save or of a delete.
#[derive(Debug, PartialEq)]
pub(super) enum Saved {
    Done(u64),
    /// The record is not as the form knows it, and nothing is saved. These are its values now.
    Changed(Vec<Value<'static>>),
    /// Somebody deleted the record.
    Gone,
    /// Nothing is saved, for this reason.
    Refused(String),
    /// Another computer did not answer, so nobody knows.
    Unknown(String),
}

/// Returns `true` when the user changed the field. In a new record, that is each field.
pub(super) fn is_edited(
    f: usize,
    text: &str,
    start: &Start,
    files: &HashMap<usize, Option<File>>,
) -> bool {
    files.contains_key(&f) || start.get(f).is_none_or(|(old, _)| old != text)
}

/// Saves the fields that the user changed. An empty text is null.
///
/// The comparison with `start` is in the write transaction, so nobody can change the record between
/// the comparison and the commit. The collection can have more fields by then. The user did not see
/// them, so an update leaves them out, and a new record gets their defaults.
///
/// `seen` is the schema that the form knows. The collection can have another name by then.
pub(super) fn save(
    db: &Database,
    seen: &Catalog,
    schema: &Collection,
    id: Option<u64>,
    draft: &[String],
    start: &Start,
    files: &HashMap<usize, Option<File>>,
) -> honk_core::Result<Saved> {
    let zone = db.read()?.catalog().zone()?;
    let mut changes = Vec::with_capacity(draft.len());
    for (f, (field, text)) in schema.fields.iter().zip(draft).enumerate() {
        if !is_edited(f, text, start, files) {
            continue;
        }
        let value = if field.ty == Type::File {
            let file = files.get(&f).cloned().flatten();
            file.map_or(Value::Null, |file| Value::File(Box::new(file)))
        } else if text.is_empty() {
            Value::Null
        } else {
            Value::from_text(text, &field.ty, zone)?
        };
        changes.push((f, value));
    }
    let mut writer = db.write()?;
    writer.sign(history::BY, None);
    let name = &name_now(&writer, seen, &schema.name)?;
    let id = match id {
        Some(id) => {
            let Some(record) = writer.full_record(name, id)? else {
                return Ok(Saved::Gone);
            };
            // New fields and the computed ones come after the fields of the form.
            let now: Vec<_> =
                record.into_iter().take(start.len()).map(|(_, value)| value).collect();
            if !now.iter().eq(start.iter().map(|(_, value)| value)) {
                return Ok(Saved::Changed(now));
            }
            writer.update(name, id, &changes)?;
            id
        }
        None => {
            let mut values: Vec<_> = changes.into_iter().map(|(_, value)| value).collect();
            let fields = writer.catalog().collection(name)?.fields.clone();
            for field in fields.iter().skip(values.len()) {
                values.push(field.default_now(zone)?.into_owned());
            }
            let is_given = |f: usize| draft.get(f).is_some_and(|text| !text.is_empty());
            writer.calculate_defaults(name, &mut values, is_given)?;
            writer.insert(name, None, &values)?
        }
    };
    writer.commit()?;
    Ok(Saved::Done(id))
}

/// Finds the name that a collection of the schema `seen` has now. Another one can have its old name.
fn name_now(writer: &Writer<'_>, seen: &Catalog, name: &str) -> honk_core::Result<String> {
    let now = writer.catalog().same_collection(seen, name);
    let now = now.ok_or_else(|| InputError::new(format!("the collection {name} is gone")))?;
    Ok(now.name.clone())
}

/// Deletes the record when it still has the values that the user saw. Returns `false` when it has others.
pub(super) fn delete(
    db: &Database,
    catalog: &Catalog,
    collection: &str,
    id: u64,
    seen: &[Value<'static>],
    is_purge: bool,
) -> honk_core::Result<bool> {
    let mut writer = db.write()?;
    let collection = &name_now(&writer, catalog, collection)?;
    if let Some(record) = writer.full_record(collection, id)? {
        let now = record.iter().take(seen.len()).map(|(_, value)| value);
        if !now.eq(seen) {
            return Ok(false);
        }
    }
    writer.sign(history::BY, None);
    if is_purge {
        writer.purge(collection, id)?;
    } else {
        writer.delete(collection, id)?;
    }
    writer.commit()?;
    Ok(true)
}

/// The dialog asked before it gave the name of a file that exists. That file stays until all of the
/// new one is on the disk.
pub(super) fn replace_with(path: &Path, content: &[u8]) -> io::Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".part");
    let part = path.with_file_name(name);
    let result = write_copy(&part, content).and_then(|()| fs::rename(&part, path));
    // A file of this name that was there before is not ours.
    if result.as_ref().is_err_and(|error| error.kind() != io::ErrorKind::AlreadyExists) {
        let _ = fs::remove_file(&part);
    }
    result
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, reason = "a failure must stop the test")]

    use honk_core::Field;

    use super::super::RecordPanel;
    use super::*;
    use crate::test_dir::TestDir;

    /// The form after a click on "Edit".
    fn open(db: &Database, collection: &str, id: u64) -> RecordPanel {
        let snapshot = crate::data::Snapshot::File(db.read().unwrap().into());
        let record = snapshot.get(collection, id).unwrap().unwrap();
        let schema = snapshot.catalog().collection(collection).unwrap();
        let values: Vec<_> =
            schema.fields.iter().map(|field| record.value(&field.name).unwrap()).collect();
        let mut panel = RecordPanel::new(collection.into(), id);
        panel.edit(&values, &snapshot);
        panel
    }

    #[test]
    fn a_file_stays_until_the_user_changes_it() {
        let dir = std::env::temp_dir().join(format!("honk-app-save-file-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.pdf"), "one").unwrap();
        let db = Database::create(dir.join("a.honk")).unwrap();
        let fields = vec![Field::new("name", Type::String), Field::new("scan", Type::File)];
        db.change(move |writer| writer.create_collection("bills", fields.clone())).unwrap();
        let schema = db.read().unwrap().catalog().collection("bills").unwrap().clone();
        let scan = |id| {
            let snapshot = db.read().unwrap();
            let file = snapshot.file("bills", id, "scan").ok()?;
            Some((file.to_string(), snapshot.content(&file).unwrap()))
        };
        let one = File::from_disk(&dir.join("a.pdf"), None, None).unwrap();
        let shown = one.to_string();
        let draft = |name: &str| [name.to_owned(), shown.clone()];
        let new = HashMap::from([(1, Some(one.clone()))]);
        let saved = save(
            &db,
            db.read().unwrap().catalog(),
            &schema,
            None,
            &draft("a"),
            &Start::new(),
            &new,
        )
        .unwrap();
        let Saved::Done(id) = saved else { panic!("{saved:?}") };
        let change = |name: &str, files: &HashMap<usize, Option<File>>| {
            let start = open(&db, "bills", id).start;
            save(&db, db.read().unwrap().catalog(), &schema, Some(id), &draft(name), &start, files)
                .unwrap()
        };
        assert_eq!(change("b", &HashMap::new()), Saved::Done(id));
        assert_eq!(scan(id), Some(("a.pdf (3 bytes)".into(), b"one".to_vec())));
        assert_eq!(change("b", &HashMap::from([(1, None)])), Saved::Done(id));
        assert_eq!(scan(id), None);
        db.check().unwrap();

        // A copy on the disk is only for this user, also in place of an earlier file.
        let copy = dir.join("a.pdf");
        replace_with(&copy, b"two").unwrap();
        assert_eq!(fs::read(&copy).unwrap(), b"two");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&copy).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert!(!dir.join("a.pdf.part").exists());
        // Windows does not remove an open file.
        drop(db);
        fs::remove_dir_all(&dir).unwrap();
    }

    /// The field comes after the last frame of the form, so only the write transaction knows it.
    #[test]
    fn a_save_keeps_a_field_that_the_form_does_not_have() {
        let dir = TestDir::new("app-later");
        let db = Database::create(dir.join("a.honk")).unwrap();
        db.change_alone(|w| {
            w.create_collection("bills", vec![Field::new("name", Type::String)])?;
            w.insert("bills", None, &[Value::Str("a".into())])
        })
        .unwrap();
        let schema = db.read().unwrap().catalog().collection("bills").unwrap().clone();
        let start = open(&db, "bills", 1).start;
        db.change_alone(|w| {
            let level = Field::new("level", Type::String).default_value("new");
            let fill = [("level".to_owned(), "gold".into())];
            w.add_fields("bills", vec![level], &fill.into_iter().collect())
        })
        .unwrap();
        let none = HashMap::new();
        let old = save(
            &db,
            db.read().unwrap().catalog(),
            &schema,
            Some(1),
            &["b".to_owned()],
            &start,
            &none,
        )
        .unwrap();
        let new = save(
            &db,
            db.read().unwrap().catalog(),
            &schema,
            None,
            &["c".to_owned()],
            &Start::new(),
            &none,
        )
        .unwrap();
        assert_eq!((old, new), (Saved::Done(1), Saved::Done(2)));
        let snapshot = db.read().unwrap();
        for (id, values) in [(1, ["b", "gold"]), (2, ["c", "new"])] {
            let record = snapshot.get("bills", id).unwrap().unwrap();
            let found = ["name", "level"].map(|field| record.value(field).unwrap().to_string());
            assert_eq!(found, values);
        }
    }
}
