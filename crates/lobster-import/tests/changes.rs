//! An import through a server: the changes must do the same as an import into the file.
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::fs::{self, File};
use std::path::PathBuf;

use lobster_core::{Database, QueryOptions, Value, Zone};
use lobster_import::{Existing, Recipe, Step, Tab, read_tabs_of, suggest};
use serde_json::{Value as Json, json};

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("lobster-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn tabs(&self, name: &str, content: &str) -> Vec<Tab> {
        let path = self.0.join("content");
        fs::write(&path, content).unwrap();
        let (name, extension) = name.split_once('.').unwrap();
        read_tabs_of(File::open(&path).unwrap(), name, extension).unwrap()
    }

    fn database(&self, name: &str) -> Database {
        Database::create(self.0.join(name)).unwrap()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Reads what the import needs, as a client of the server does.
fn existing(db: &Database, recipe: &Recipe) -> Existing {
    let view = db.read().unwrap();
    let mut existing = Existing::new(recipe);
    let options = QueryOptions::default();
    let ids: Vec<String> = existing.ids().into_iter().map(str::to_owned).collect();
    let names = existing.keys().map(|(c, f)| (c.to_owned(), f.to_owned()));
    let names: Vec<(String, String)> = names.collect();
    for name in ids.iter().filter(|name| view.catalog().collection(name).is_ok()) {
        let last = view.query(&format!("{name} | sort -id | take 1 | select id"), &options);
        let last = match last.unwrap().rows.first().map(|row| row[0].clone()) {
            Some(Value::Int(id)) => id.unsigned_abs(),
            _ => 0,
        };
        existing.set_last_id(name, last);
    }
    for (name, field) in names.iter().filter(|(name, _)| view.catalog().collection(name).is_ok()) {
        let answer = view.query(&format!("{name} | select id, {field}"), &options).unwrap();
        for row in &answer.rows {
            let Value::Int(id) = row[0] else { panic!("an id is an int") };
            let mut key = String::new();
            row[1].write_exact_json(&answer.columns[1].ty, &mut key);
            let key = serde_json::from_str(&key).unwrap();
            existing.add(view.catalog(), name, field, id.unsigned_abs(), &key).unwrap();
        }
    }
    existing
}

/// Does what the server does with the changes.
fn save(db: &Database, tabs: &[Tab], recipe: &Recipe) -> Result<(usize, usize), String> {
    let catalog = db.read().unwrap().catalog().clone();
    let tables = recipe.tables(tabs, catalog.zone().unwrap()).unwrap();
    let mut lines = Vec::new();
    let mut out = |line: &str| {
        lines.push(serde_json::from_str::<Json>(line).unwrap());
        Ok(())
    };
    let changes = recipe.changes(&catalog, existing(db, recipe), tables, &mut out);
    let changes = changes.map_err(|error| error.to_string())?;
    let saved = db.change(|writer| {
        for change in &changes.schema {
            let into = change["collection"].as_str().unwrap();
            match change["op"].as_str().unwrap() {
                "create_collection" => {
                    let fields = serde_json::from_value(change["fields"].clone()).unwrap();
                    writer.create_collection(into, fields)?;
                }
                _ => writer.create_index(into, change["field"].as_str().unwrap())?,
            }
        }
        for change in &lines {
            let into = change["collection"].as_str().unwrap();
            let record = change["record"].as_object().unwrap();
            if change["op"] == "insert" {
                writer.insert_json(into, record)?;
            } else {
                let id = change["id"].as_str().unwrap().parse().unwrap();
                writer.update_json(into, id, record)?;
            }
        }
        Ok(())
    });
    saved.map_err(|error| error.to_string())?;
    Ok((changes.inserted, changes.updated))
}

fn all(db: &Database) -> Vec<String> {
    let view = db.read().unwrap();
    let names = view.catalog().collections.iter().map(|collection| collection.name.clone());
    let read = |name| view.query(&name, &QueryOptions::default()).unwrap().into_json();
    names.map(read).collect()
}

const RECIPE: &str = "\
number total
link boss to people by email
update by email
into people
";

#[test]
fn the_changes_do_the_same_as_an_import_into_the_file() {
    let dir = Dir::new("changes-same");
    let (direct, served) = (dir.database("direct.lobster"), dir.database("served.lobster"));
    let recipe = Recipe::read(RECIPE).unwrap();
    let first = "email,name,boss,total\nada@x.org,Ada,bo@x.org,\"$1,200.50\"\nbo@x.org,Bo,,3\n";
    // One person is new, one changes, and the new one is there two times.
    let second = "email,name,boss,total\ncy@x.org,Cy,ada@x.org,1\nbo@x.org,Bob,cy@x.org,\n\
                  cy@x.org,Cyd,bo@x.org,2\n";
    for (content, counts) in [(first, (2, 0)), (second, (1, 2))] {
        let tabs = dir.tabs("people.csv", content);
        let tables = recipe.tables(&tabs, Zone::UTC).unwrap();
        recipe.run(&direct, tables, |_| true).unwrap();
        assert_eq!(save(&served, &tabs, &recipe), Ok(counts));
        assert_eq!(all(&direct), all(&served));
    }
}

#[test]
fn a_file_without_keys_lets_the_server_give_the_ids() {
    let dir = Dir::new("changes-ids");
    let tabs = dir.tabs("things.csv", "name\na\n\nb\n");
    let recipe = Recipe::read("into things").unwrap();
    let catalog = dir.database("a.lobster").read().unwrap().catalog().clone();
    let tables = recipe.tables(&tabs, Zone::UTC).unwrap();
    let mut lines = Vec::new();
    let mut out = |line: &str| {
        lines.push(line.to_owned());
        Ok(())
    };
    recipe.changes(&catalog, Existing::new(&recipe), tables, &mut out).unwrap();
    assert!(lines.iter().all(|line| !line.contains("\"id\"")), "{lines:?}");
}

#[test]
fn a_wrong_value_or_link_names_its_row() {
    let dir = Dir::new("changes-wrong");
    let db = dir.database("a.lobster");
    let good = dir.tabs("people.csv", "email,boss\nada@x.org,\n");
    let recipe = Recipe::read("link boss to people by email\ninto people").unwrap();
    save(&db, &good, &recipe).unwrap();
    let before = all(&db);
    let wrong = dir.tabs("people.csv", "email,boss\nbo@x.org,ada@x.org\ncy@x.org,zed@x.org\n");
    let error = save(&db, &wrong, &recipe).unwrap_err();
    assert!(error.contains("row 2") && error.contains("zed@x.org"), "{error}");
    assert_eq!(all(&db), before);
}

#[test]
fn numbers_in_quotes_are_an_offer_and_codes_stay_text() {
    let dir = Dir::new("changes-offers");
    let records = json!([
        { "count": "981", "zip": "02134", "phone": "+46701234567", "total": "1874.35", "mix": "7" },
        { "count": "17", "zip": "90210", "phone": "+46707654321", "total": "20.10", "mix": "a" },
        { "count": null, "zip": "10001", "phone": "+46700000000", "total": "0.50", "mix": "9" },
    ]);
    let tabs = dir.tabs("orders.json", &records.to_string());
    let catalog = dir.database("a.lobster").read().unwrap().catalog().clone();
    let suggestion = suggest(&tabs, &catalog).unwrap();
    let offers: Vec<String> = suggestion.offers.iter().map(|o| o.step.to_string()).collect();
    assert_eq!(offers.len(), 1, "{offers:?}");
    assert_eq!(suggestion.offers[0].column, "count");
    let steps = &suggestion.recipe.tabs[0].steps;
    // The amounts have a decimal point, so their step is in the recipe, where a person sees it.
    let number = |step: &Step| matches!(step, Step::Number { column, .. } if column == "total");
    assert!(steps.iter().any(number), "{steps:?}");
    let codes = ["zip", "phone", "count", "mix"];
    assert!(!steps.iter().any(|step| codes.iter().any(|c| step.to_string().contains(c))));
}

/// A code with a zero at the start stays text, also when other values look like amounts.
#[test]
fn a_zero_at_the_start_stops_the_suggestion_of_a_number() {
    let dir = Dir::new("changes-zeros");
    let tabs = dir.tabs("parts.csv", "part,name\n02134,a\n\"1,234\",b\n");
    let catalog = dir.database("a.lobster").read().unwrap().catalog().clone();
    let suggestion = suggest(&tabs, &catalog).unwrap();
    assert_eq!(suggestion.recipe.tabs[0].steps, []);
}
