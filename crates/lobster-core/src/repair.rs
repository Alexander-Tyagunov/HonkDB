//! Removes definitions that an earlier version accepted and that this one refuses, because their
//! expressions have too many levels. Without this, the database would not open any more.

use std::path::PathBuf;
use std::{fmt, fs, io, path::Path};

use lobster_store::{Error as StoreError, Feature};

use crate::database::{CATALOG_KEY, DEFAULT_CACHE, SCHEMA_TREE, VERSION_KEY, damaged_schema};
use crate::error::InputError;
use crate::query::TOO_DEEP;
use crate::upgrade::with_suffix;
use crate::{Catalog, Computed, Database, Result, Secret, schedules};

/// A definition that this version refuses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    /// The place, for example `the trigger 'paid' of orders`.
    pub place: String,
    /// The complete text, to write it again in a simpler form.
    pub text: String,
    /// Why this version refuses it.
    pub reason: String,
    /// Why the file cannot keep the name of a computed field that goes away. Then nothing refuses
    /// another field with this name, and a program that still uses it gets other data.
    pub lost_name: Option<String>,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.place, self.text)
    }
}

impl Database {
    /// Finds the definitions with too many levels, those that use them, and the roles whose rule does
    /// not work. With `remove`, it copies the database to a new file, `path` with `.before-repair`, and
    /// removes them. No record changes. The names of computed fields that go away stay in the list of
    /// old names, as after [`crate::Writer::set_computed`], so older programs cannot open the file.
    ///
    /// Returns them, and the path of the copy.
    pub fn repair(
        path: impl AsRef<Path>,
        secret: Option<&Secret>,
        remove: bool,
    ) -> Result<(Vec<Refused>, Option<PathBuf>)> {
        let path = fs::canonicalize(path).map_err(StoreError::from)?;
        let db = Self::open_as(&path, secret, DEFAULT_CACHE)?;
        // The lock of the file stops other programs until the end.
        let txn = db.store.read()?;
        let schema = txn.tree(SCHEMA_TREE)?;
        let Some(bytes) = schema.get(CATALOG_KEY)? else { return Ok((Vec::new(), None)) };
        let old: Catalog = serde_json::from_slice(&bytes).map_err(|_| damaged_schema())?;
        match old.validate() {
            Ok(()) if old.check_roles().is_ok() => return Ok((Vec::new(), None)),
            Ok(()) => {}
            Err(error) if is_too_deep(&error) => {}
            Err(_) => return Err(damaged_schema()),
        }
        old.check_retired(db.store.opened_with(Feature::ChangedSchema))?;
        let (mut new, refused) = without_refused(&old)?;
        if !remove {
            return Ok((refused, None));
        }
        let copy = copy_beside(&db, &path)?;
        let mut txn = db.store.write()?;
        if new.has_old_names() {
            // It can be the first old name in the file.
            txn.use_feature(Feature::ChangedSchema)?;
        }
        new.version = old.version.checked_add(1).ok_or_else(damaged_schema)?;
        let bytes = serde_json::to_vec(&new).map_err(|_| damaged_schema())?;
        txn.put(SCHEMA_TREE, CATALOG_KEY, &bytes)?;
        txn.put(SCHEMA_TREE, VERSION_KEY, &new.version.to_le_bytes())?;
        for gone in old.schedules.iter().filter(|old| !new.schedules.contains(old)) {
            txn.delete(SCHEMA_TREE, schedules::key(&gone.name).as_bytes())?;
        }
        txn.commit()?;
        Ok((refused, Some(copy)))
    }
}

/// Copies the database to a new file that only its owner can read. It never replaces a file and
/// never follows a link, so an earlier copy stays: the next one is `.before-repair-2`.
fn copy_beside(db: &Database, path: &Path) -> Result<PathBuf> {
    let mut number = 1;
    loop {
        let end = if number == 1 { String::new() } else { format!("-{number}") };
        let copy = with_suffix(path, &format!(".before-repair{end}"));
        match db.store.backup(&copy) {
            Ok(_) => return Ok(copy),
            Err(StoreError::Io(error)) if error.kind() == io::ErrorKind::AlreadyExists => {
                number += 1;
            }
            Err(error) => return Err(error.into()),
        }
    }
}

pub(crate) fn is_too_deep(error: &InputError) -> bool {
    error.message.ends_with(TOO_DEEP)
}

/// Starts without a definition and adds one after the other. Thus it also finds a check that uses a
/// computed field that is gone.
fn without_refused(old: &Catalog) -> Result<(Catalog, Vec<Refused>)> {
    let mut new = Catalog { schedules: Vec::new(), roles: Vec::new(), ..old.clone() };
    for collection in &mut new.collections {
        collection.computed.clear();
        collection.checks.clear();
        collection.triggers.clear();
        for field in &mut collection.fields {
            field.default_expression = None;
        }
    }
    // The problem must be in the definitions.
    new.validate().map_err(|_| damaged_schema())?;
    let mut refused = Vec::new();
    let mut attempt = |place: String, text: &str, add: &dyn Fn(&mut Catalog)| {
        let mut next = new.clone();
        add(&mut next);
        match next.validate().and_then(|()| next.check_roles()) {
            Ok(()) => new = next,
            Err(error) => {
                let (text, reason) = (text.to_owned(), error.message);
                refused.push(Refused { place, text, reason, lost_name: None });
            }
        }
    };
    for (c, from) in old.collections.iter().enumerate() {
        let of = &from.name;
        for one in &from.computed {
            attempt(place_of(one, of), &one.expression, &|new| {
                new.collections[c].computed.push(one.clone());
            });
        }
        for (f, field) in from.fields.iter().enumerate() {
            let Some(text) = &field.default_expression else { continue };
            attempt(format!("the default of '{}' of {of}", field.name), text, &|new| {
                new.collections[c].fields[f].default_expression = Some(text.clone());
            });
        }
        for one in &from.checks {
            attempt(format!("a check of {of}"), &one.condition, &|new| {
                new.collections[c].checks.push(one.clone());
            });
        }
    }
    // An action of a trigger can write to a later collection.
    for (c, from) in old.collections.iter().enumerate() {
        for one in &from.triggers {
            attempt(format!("the trigger '{}' of {}", one.name, from.name), &one.rule, &|new| {
                new.collections[c].triggers.push(one.clone());
            });
        }
    }
    for one in &old.schedules {
        attempt(format!("the scheduled action '{}'", one.name), &one.rule, &|new| {
            new.schedules.push(one.clone());
        });
    }
    for one in &old.roles {
        attempt(format!("the role '{}'", one.name), &one.rule, &|new| {
            new.roles.push(one.clone());
        });
    }
    // Programs can still use the name of a computed field that is gone.
    for (c, from) in old.collections.iter().enumerate() {
        for one in &from.computed {
            if new.collections[c].computed.contains(one) {
                continue;
            }
            // A full list must not stop the repair, but the owner must know it.
            if let Err(error) = new.retire(Some(c), &one.name, None, true) {
                let place = place_of(one, &from.name);
                let found = refused.iter_mut().find(|refused| refused.place == place);
                if let Some(refused) = found {
                    refused.lost_name = Some(error.message);
                }
            }
        }
    }
    Ok((new, refused))
}

fn place_of(computed: &Computed, collection: &str) -> String {
    format!("the computed field '{}' of {collection}", computed.name)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::test_dir::TestDir;
    use crate::{Check, Field, QueryOptions, Role, Schedule, Trigger, Type, Value};

    /// The names of the refused definitions, by the start of their places.
    fn places(refused: &[Refused]) -> Vec<&str> {
        refused.iter().map(|one| one.place.as_str()).collect()
    }

    /// Writes a catalog that no function of this version saves.
    pub(crate) fn save_catalog(db: &Database, catalog: &mut Catalog) {
        catalog.version += 1;
        let mut txn = db.store.write().unwrap();
        let bytes = serde_json::to_vec(catalog).unwrap();
        txn.put(SCHEMA_TREE, CATALOG_KEY, &bytes).unwrap();
        txn.put(SCHEMA_TREE, VERSION_KEY, &catalog.version.to_le_bytes()).unwrap();
        txn.commit().unwrap();
    }

    #[test]
    fn a_repair_finds_a_role_that_does_not_work() {
        let dir = TestDir::new("repair-role");
        let path = dir.join("a.lobster");
        let db = Database::create(&path).unwrap();
        db.change(|w| w.create_collection("a", vec![Field::new("n", Type::Int)])).unwrap();
        let mut catalog = db.read().unwrap().catalog().clone();
        for (name, rule) in [("broken", "read a where gone = 1"), ("good", "read a")] {
            catalog.roles.push(Role { name: name.into(), rule: rule.into() });
        }
        save_catalog(&db, &mut catalog);
        drop(db);
        let (refused, copy) = Database::repair(&path, None, false).unwrap();
        assert_eq!((places(&refused), copy), (vec!["the role 'broken'"], None));
        Database::repair(&path, None, true).unwrap();
        let roles = Database::open(&path).unwrap().read().unwrap().catalog().roles.clone();
        assert_eq!(roles.iter().map(|role| role.name.as_str()).collect::<Vec<_>>(), ["good"]);
    }

    /// The list of old names does not exist before, or it is full.
    #[test]
    fn a_repair_keeps_the_name_of_a_computed_field_or_tells_that_it_cannot() {
        for renames in [0, 100] {
            let dir = TestDir::new(&format!("repair-names-{renames}"));
            let path = dir.join("a.lobster");
            let db = Database::create(&path).unwrap();
            db.change_alone(|w| {
                w.create_collection("a", vec![Field::new("n0", Type::Int)])?;
                (0..renames).try_for_each(|i| {
                    w.rename_field("a", &format!("n{i}"), &format!("n{}", i + 1)).map(drop)
                })?;
                // The file has the feature for computed fields.
                let one = Computed { name: "good".into(), expression: "id + 1".into() };
                w.set_computed("a", vec![one])
            })
            .unwrap();
            let mut catalog = db.read().unwrap().catalog().clone();
            let expression = format!("id{}", " + 1".repeat(240));
            catalog.collections[0].computed.push(Computed { name: "deep".into(), expression });
            save_catalog(&db, &mut catalog);
            drop(db);

            let is_full = renames > 0;
            for remove in [false, true] {
                let (refused, _) = Database::repair(&path, None, remove).unwrap();
                assert_eq!(places(&refused), ["the computed field 'deep' of a"]);
                let lost = refused[0].lost_name.as_deref();
                assert_eq!(lost.is_some_and(|text| text.contains("at most 100")), is_full);
                let store = lobster_store::Store::open(&path).unwrap();
                // Without a change, an older program can still open the first file.
                assert_eq!(store.opened_with(Feature::ChangedSchema), remove || is_full);
            }
            let db = Database::open(&path).unwrap();
            db.check().unwrap();
            let add = db.change_alone(|w| {
                let fields = vec![Field::new("deep", Type::Int)];
                w.add_fields("a", fields, &serde_json::Map::new()).map(drop)
            });
            assert_eq!(add.is_ok(), is_full);
        }
    }

    #[test]
    fn a_file_with_deep_definitions_gives_an_error_and_can_be_repaired() {
        let dir = TestDir::new("repair");
        let path = dir.join("a.lobster");
        let db = Database::create(&path).unwrap();
        db.change(|w| {
            w.create_collection("a", vec![Field::new("n", Type::Int)])?;
            w.insert("a", None, &[Value::Int(1)])?;
            w.set_checks("a", vec![Check { condition: "n > 0".into(), message: None }])
        })
        .unwrap();
        assert!(Database::repair(dir.join("b"), None, false).is_err());

        let every = |text: &str| format!("every day at 09:00 do delete a where {text}");
        let schedule = |name: &str, text: &str| Schedule { name: name.into(), rule: every(text) };
        let both = vec![schedule("deep", "n > 5"), schedule("good", "n > 5")];
        db.change(move |w| w.set_schedules(both.clone())).unwrap();

        // A repair keeps the list of old names.
        db.change_alone(|w| {
            w.rename_field("a", "n", "m")?;
            w.rename_field("a", "m", "n").map(drop)
        })
        .unwrap();

        // What an earlier version could save. The text of a rule can be longer.
        let deep = format!("n{} > 0", " + 1".repeat(240));
        let deepest = format!("n{} > 0", " + 1".repeat(900));
        let sum = format!("n{}", " + 1".repeat(240));
        let mut catalog = db.read().unwrap().catalog().clone();
        catalog.schedules[0] = schedule("deep", &deepest);
        let a = &mut catalog.collections[0];
        a.computed.push(Computed { name: "good".into(), expression: "n + 1".into() });
        a.computed.push(Computed { name: "deep".into(), expression: sum.clone() });
        a.fields[0].default_expression = Some(format!("1{}", " + 1".repeat(240)));
        a.checks.push(Check { condition: deep.clone(), message: None });
        a.checks.push(Check { condition: "deep > 0".into(), message: None });
        let rule = |text: &str| format!("on delete when {text} do delete a where false");
        a.triggers.push(Trigger { name: "deep".into(), rule: rule(&deepest) });
        a.triggers.push(Trigger { name: "good".into(), rule: rule("n > 0") });
        catalog.roles.push(Role { name: "deep".into(), rule: format!("read a where {deepest}") });
        catalog.roles.push(Role { name: "good".into(), rule: "read a".into() });
        save_catalog(&db, &mut catalog);
        drop(db);

        // A thread with a small stack, because the first read of the file is the worst place to stop.
        let work = move || {
            let db = Database::open(&path).unwrap();
            for error in [db.read().err(), db.write().err(), db.check().err()] {
                let error = error.unwrap().to_string();
                assert!(error.contains("'deep'") && error.contains("lobster repair"), "{error}");
            }
            drop(db);
            let expected = [
                "the computed field 'deep' of a",
                "the default of 'n' of a",
                "a check of a",
                "a check of a",
                "the trigger 'deep' of a",
                "the scheduled action 'deep'",
                "the role 'deep'",
            ];
            let (refused, copy) = Database::repair(&path, None, false).unwrap();
            assert_eq!((places(&refused), copy), (expected.to_vec(), None));
            assert_eq!((&refused[0].text, &refused[2].text), (&sum, &deep));
            assert!(Database::open(&path).unwrap().read().is_err());

            let (refused, copy) = Database::repair(&path, None, true).unwrap();
            assert_eq!(places(&refused), expected);
            let copy = copy.unwrap();
            assert!(Database::open(&copy).unwrap().read().is_err());
            let db = Database::open(&path).unwrap();
            let snapshot = db.read().unwrap();
            let a = &snapshot.catalog().collections[0];
            let names = (a.computed.len(), a.checks.len(), a.triggers.len());
            assert_eq!(names, (1, 1, 1));
            // The computed field that is gone is in the list too.
            let old: Vec<_> =
                a.old_names().iter().map(|one| (one.name.as_str(), one.to.as_deref())).collect();
            assert_eq!(old, [("m", Some("n")), ("deep", None)]);
            assert_eq!(snapshot.catalog().roles[0].name, "good");
            assert_eq!(snapshot.catalog().schedules[0].name, "good");
            assert_eq!(db.query("a", &QueryOptions::default()).unwrap().rows.len(), 1);
            assert_eq!(db.check().unwrap().records, 1);
            drop((snapshot, db));
            assert_eq!(Database::repair(&path, None, true).unwrap(), (Vec::new(), None));

            // A second repair keeps the first copy, and does not follow a link.
            let first = fs::read(&copy).unwrap();
            fs::copy(&copy, &path).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::{PermissionsExt, symlink};
                fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
                symlink(dir.join("elsewhere"), with_suffix(&path, ".before-repair-2")).unwrap();
            }
            let (_, second) = Database::repair(&path, None, true).unwrap();
            let second = second.unwrap();
            assert_eq!(fs::read(&copy).unwrap(), first);
            #[cfg(unix)]
            {
                assert!(second.to_str().unwrap().ends_with(".before-repair-3"));
                assert!(!dir.join("elsewhere").exists());
                for file in [&copy, &second] {
                    let mode = std::os::unix::fs::PermissionsExt::mode(
                        &fs::metadata(file).unwrap().permissions(),
                    );
                    assert_eq!(mode & 0o777, 0o600);
                }
            }
            assert!(Database::open(&second).unwrap().read().is_err());
        };
        std::thread::Builder::new().stack_size(1 << 20).spawn(work).unwrap().join().unwrap();
    }
}
