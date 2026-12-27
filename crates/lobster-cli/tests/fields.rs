//! Runs `lobster field` and `lobster collection`, and imports with a column that has no field or that
//! has files.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::fs;
use std::path::Path;
use std::process::Stdio;

use common::{TestDir, directory};
use lobster_core::{Database, Field, File, Type, Value};
use lobster_store::Store;

/// Runs a command that nobody can answer. Returns whether it worked, and its text.
fn run(dir: &Path, args: &[&str]) -> (bool, String) {
    let mut command = common::lobster();
    let output = command.current_dir(dir).args(args).stdin(Stdio::null()).output().unwrap();
    let text = [output.stdout, output.stderr].concat();
    (output.status.success(), String::from_utf8(text).unwrap())
}

fn good(dir: &Path, args: &[&str]) -> String {
    let (is_good, text) = run(dir, args);
    assert!(is_good, "{args:?}: {text}");
    text
}

fn refused(dir: &Path, args: &[&str]) -> String {
    let (is_good, text) = run(dir, args);
    assert!(!is_good, "{args:?}: {text}");
    text
}

/// A database with two people and one bill.
fn shop(name: &str) -> TestDir {
    let dir = directory(name);
    fs::write(dir.join("people.csv"), "name\nAnn\nBo\n").unwrap();
    fs::write(dir.join("bills.csv"), "person,total\n1,5\n").unwrap();
    good(&dir, &["new", "a.lobster"]);
    good(&dir, &["import", "a.lobster", "people.csv", "--into", "people"]);
    let link = ["--into", "bills", "--link", "person=people"];
    good(&dir, &[&["import", "a.lobster", "bills.csv"], &link[..]].concat());
    dir
}

const ADD: [&str; 3] = ["field", "add", "a.lobster"];

fn add<'a>(rest: &[&'a str]) -> Vec<&'a str> {
    [&ADD[..], rest].concat()
}

#[test]
fn the_owner_adds_a_field() {
    let dir = shop("field-add");
    let text = good(&dir, &add(&["people", "score", "int", "--fill", "-5", "--required"]));
    assert!(text.contains("2 records of people get a value in score"), "{text}");
    let rows = good(&dir, &["query", "a.lobster", "people | where score = -5 | agg count()"]);
    assert!(rows.contains(r#"[["2"]]"#), "{rows}");

    let text = good(&dir, &add(&["bills", "paid_by", "link people"]));
    assert!(text.contains("has(bills.person)"), "{text}");
    good(&dir, &add(&["people", "plan", "choice [free, paid]", "--default", "free", "--indexed"]));

    let text = refused(&dir, &add(&["people", "code", "string", "--required"]));
    assert!(text.contains("2 records") && text.contains("fill"), "{text}");
    let text = refused(&dir, &add(&["people", "age", "int", "--fill", "old"]));
    assert!(text.contains("'old' is not a int"), "{text}");
    refused(&dir, &add(&["people", "True", "int"]));
    let schema = good(&dir, &["describe", "a.lobster"]);
    assert!(schema.contains("plan") && !schema.contains("code"), "{schema}");
    good(&dir, &["check", "a.lobster"]);
}

#[test]
fn a_script_must_say_yes_for_the_roles() {
    let dir = shop("field-roles");
    good(&dir, &["role", "a.lobster", "staff", "read people"]);
    let phone = add(&["people", "phone", "string"]);
    let text = refused(&dir, &phone);
    assert!(text.contains("staff") && text.contains("--roles-can-use"), "{text}");
    assert!(!good(&dir, &["describe", "a.lobster"]).contains("phone"));
    good(&dir, &[&phone[..], &["--roles-can-use"]].concat());
    // No role can use the other collection.
    good(&dir, &add(&["bills", "note", "string"]));
}

/// Changes the text of the saved schema, so that the rule of the role `staff` does not work. No version
/// of the program saves such a rule.
fn break_staff(dir: &Path, old: &str, new: &str) {
    let store = Store::open(dir.join("a.lobster")).unwrap();
    let bytes = store.read().unwrap().tree("schema").unwrap().get(b"catalog").unwrap().unwrap();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(text.contains(old), "{text}");
    let mut txn = store.write().unwrap();
    txn.put("schema", b"catalog", text.replace(old, new).as_bytes()).unwrap();
    txn.commit().unwrap();
}

/// A new name can be the one that the rule needs. Each way to add it must name the role first.
#[test]
fn a_role_works_again_only_after_a_yes() {
    let rule = ["role", "a.lobster", "staff", "read people where name = \"Ann\""];
    let files = |dir: &Path| {
        fs::write(dir.join("more.csv"), "name,phone\nCy,+46 70\n").unwrap();
        fs::write(dir.join("a.recipe"), "new fields phone\ninto people\n").unwrap();
    };
    let phone = add(&["people", "phone", "string"]);
    let more = ["import", "a.lobster", "more.csv"];
    let direct = [&more[..], &["--into", "people", "--add-fields"]].concat();
    let recipe = [&more[..], &["--recipe", "a.recipe"]].concat();
    let new = [&more[..], &["--into", "goods"]].concat();
    let field = ("where name", "where phone", "people | select phone");
    let collection = ("read people", "read goods", "goods | select name");
    let ways = [(phone, field), (direct, field), (recipe, field), (new, collection)];
    for (i, (args, (old, wrong, query))) in ways.into_iter().enumerate() {
        let dir = shop(&format!("field-role-works-{i}"));
        files(&dir);
        good(&dir, &rule);
        break_staff(&dir, old, wrong);
        let query = ["query", "a.lobster", query];
        let text = refused(&dir, &args);
        for part in ["the role 'staff' works again", "It can read: ", "--roles-can-use"] {
            assert!(text.contains(part), "{args:?}, {part}: {text}");
        }
        refused(&dir, &query);
        // A script has the names in its output too.
        let text = good(&dir, &[&args[..], &["--roles-can-use"]].concat());
        assert!(text.contains("the role 'staff' works again"), "{args:?}: {text}");
        good(&dir, &query);
        good(&dir, &["check", "a.lobster"]);
    }
}

#[test]
fn each_role_and_each_note_has_its_own_line() {
    let count = |text: &str, start: &str| text.lines().filter(|l| l.starts_with(start)).count();
    let phone = add(&["people", "phone", "string"]);
    let import = ["import", "a.lobster", "more.csv", "--into", "people", "--add-fields"];
    for (i, args) in [&phone[..], &import].into_iter().enumerate() {
        let dir = shop(&format!("field-lines-{i}"));
        fs::write(dir.join("more.csv"), "name,phone\nCy,+46 70\n").unwrap();
        for name in ["staff", "boss"] {
            good(&dir, &["role", "a.lobster", name, "read people where name = \"Ann\""]);
        }
        break_staff(&dir, "where name", "where phone");
        let asked = refused(&dir, args);
        let saved = good(&dir, &[args, &["--roles-can-use"]].concat());
        for text in [asked, saved] {
            for name in ["staff", "boss"] {
                let start = format!("with this change, the role '{name}' works again");
                assert_eq!(count(&text, &start), 1, "{text}");
            }
            assert!(!text.contains("\\u000a"), "{text}");
        }
    }

    // The first rename has two notes: the names outside of the file, and the older versions.
    let dir = shop("field-lines-rename");
    let rename = ["field", "rename", "a.lobster", "people", "name", "full_name"];
    let asked = refused(&dir, &rename);
    let saved = good(&dir, &[&rename[..], &["--yes"]].concat());
    for text in [asked, saved] {
        assert_eq!(count(&text, "note: "), 2, "{text}");
        assert!(!text.contains("\\u000a"), "{text}");
    }
}

#[test]
fn the_owner_renames_a_field_and_a_collection() {
    let dir = shop("field-rename");
    good(&dir, &["role", "a.lobster", "staff", "read people where name = \"Ann\""]);
    let field = ["field", "rename", "a.lobster", "people", "name", "full_name"];
    // Without an answer, the command only shows what would happen.
    let text = refused(&dir, &field);
    for part in ["the role 'staff'", "Older LobsterDB versions", "recipes", "--yes"] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert!(!good(&dir, &["describe", "a.lobster"]).contains("full_name"));
    good(&dir, &[&field[..], &["--yes"]].concat());
    let rename = ["collection", "rename", "a.lobster", "people", "persons", "--yes"];
    let text = good(&dir, &rename);
    assert!(text.contains("link fields that get the new name: 1"), "{text}");
    let query = "bills | where person.full_name = \"Ann\" | agg count()";
    let rows = good(&dir, &["query", "a.lobster", query]);
    assert!(rows.contains(r#"[["1"]]"#), "{rows}");

    // An old name comes back only with a clear wish.
    let old = ["field", "rename", "a.lobster", "bills", "total", "sum", "--yes"];
    good(&dir, &old);
    let again = add(&["bills", "total", "int"]);
    assert!(refused(&dir, &again).contains("used before"));
    good(&dir, &add(&["bills", "other", "int"]));
    let other = ["field", "rename", "a.lobster", "bills", "other", "total", "--yes"];
    assert!(refused(&dir, &other).contains("used before"));
    let text = good(&dir, &[&other[..], &["--reuse-name"]].concat());
    assert!(text.contains("published frame"), "{text}");
    good(&dir, &["check", "a.lobster"]);
}

#[test]
fn an_old_recipe_names_the_column_of_a_renamed_field() {
    let dir = shop("field-rename-recipe");
    good(&dir, &["field", "rename", "a.lobster", "people", "name", "full_name", "--yes"]);
    fs::write(dir.join("a.recipe"), "into people\n").unwrap();
    let import = ["import", "a.lobster", "people.csv", "--recipe", "a.recipe"];
    let with_yes = [&import[..], &["--add-fields"]].concat();
    for args in [&import[..], &with_yes] {
        let text = refused(&dir, args);
        assert!(text.contains("'name'") && text.contains("renamed to 'full_name'"), "{text}");
    }
    fs::write(dir.join("a.recipe"), "rename name to full_name\ninto people\n").unwrap();
    good(&dir, &import);
    let rows = good(&dir, &["query", "a.lobster", "people | agg count()"]);
    assert!(rows.contains(r#"[["4"]]"#), "{rows}");

    // After a second field had the name, it belongs to none of the two.
    good(&dir, &add(&["people", "nick", "string"]));
    let rename = ["field", "rename", "a.lobster", "people"];
    good(&dir, &[&rename[..], &["nick", "name", "--reuse-name", "--yes"]].concat());
    good(&dir, &[&rename[..], &["name", "alias", "--yes"]].concat());
    fs::write(dir.join("a.recipe"), "into people\n").unwrap();
    for args in [&import[..], &with_yes] {
        let text = refused(&dir, args);
        assert!(text.contains("'name'") && text.contains("belongs to no field"), "{text}");
    }
    let rows = good(&dir, &["query", "a.lobster", "people | agg count()"]);
    assert!(rows.contains(r#"[["4"]]"#), "{rows}");
}

#[test]
fn an_import_adds_no_field_without_a_yes() {
    let dir = shop("field-import");
    good(&dir, &["role", "a.lobster", "staff", "read people"]);
    fs::write(dir.join("more.csv"), "name,phone\nCy,+46 70\n").unwrap();
    let import = ["import", "a.lobster", "more.csv", "--into", "people"];
    let text = refused(&dir, &import);
    assert!(text.contains("phone: string, for example '+46 70'"), "{text}");
    assert!(text.contains("--add-fields"), "{text}");
    let text = refused(&dir, &[&import[..], &["--add-fields"]].concat());
    assert!(text.contains("staff") && text.contains("--roles-can-use"), "{text}");
    assert!(!good(&dir, &["describe", "a.lobster"]).contains("phone"));

    let text = good(&dir, &[&import[..], &["--add-fields", "--roles-can-use"]].concat());
    assert!(text.contains("new fields phone"), "{text}");
    let rows = good(&dir, &["query", "a.lobster", "people | sort id | select name, phone"]);
    assert!(rows.contains(r#"[["Ann",null],["Bo",null],["Cy","+46 70"]]"#), "{rows}");
}

/// The names of columns are clean, but the person writes the name of the collection.
#[test]
fn an_import_makes_no_collection_with_a_reserved_name() {
    let dir = shop("field-reserved");
    let before = good(&dir, &["describe", "a.lobster"]);
    for name in ["select", "And", "NOT", "Contains"] {
        let text = refused(&dir, &["import", "a.lobster", "people.csv", "--into", name]);
        assert!(text.contains("reserved"), "{name}: {text}");
    }
    assert_eq!(good(&dir, &["describe", "a.lobster"]), before);
    // A column with such a name gets another one.
    fs::write(dir.join("words.csv"), "And,Not,Old\n1,2,3\n").unwrap();
    good(&dir, &["import", "a.lobster", "words.csv", "--into", "words"]);
    let rows = good(&dir, &["query", "a.lobster", "words | select f_and, f_not, old"]);
    assert!(rows.contains(r#"[["1","2","3"]]"#), "{rows}");
}

#[test]
fn a_kept_yes_is_only_for_its_fields_and_never_for_a_role() {
    let dir = shop("field-recipe");
    fs::write(dir.join("a.recipe"), "new fields phone\ninto people\n").unwrap();
    fs::write(dir.join("more.csv"), "name,phone,salary\nCy,+46 70,100\n").unwrap();
    fs::write(dir.join("next.csv"), "name,phone\nCy,+46 70\n").unwrap();
    let import = |file| ["import", "a.lobster", file, "--recipe", "a.recipe"];

    let text = refused(&dir, &import("more.csv"));
    assert!(text.contains("salary: int") && !text.contains("phone:"), "{text}");
    good(&dir, &["role", "a.lobster", "staff", "read people"]);
    let text = refused(&dir, &import("next.csv"));
    assert!(text.contains("staff") && text.contains("--roles-can-use"), "{text}");
    let schema = good(&dir, &["describe", "a.lobster"]);
    assert!(!schema.contains("phone") && !schema.contains("salary"), "{schema}");

    good(&dir, &[&import("next.csv")[..], &["--roles-can-use"]].concat());
    let schema = good(&dir, &["describe", "a.lobster"]);
    assert!(schema.contains("phone") && !schema.contains("salary"), "{schema}");
}

/// The code, the note and the content of the file of each bill.
fn bills(dir: &Path) -> Vec<(String, String, Option<Vec<u8>>)> {
    let db = Database::open(dir.join("a.lobster")).unwrap();
    let view = db.read().unwrap();
    let mut bills = Vec::new();
    while let Some(bill) = view.get("bills", bills.len() as u64 + 1).unwrap() {
        let text = |field: &str| bill.value(field).unwrap().to_string();
        let file = view.file("bills", bills.len() as u64 + 1, "scan").ok();
        let content = file.map(|file| view.content(&file).unwrap());
        bills.push((text("code"), text("note"), content));
    }
    bills
}

#[test]
fn an_empty_cell_in_an_import_removes_no_file() {
    let dir = directory("import-files");
    {
        let db = Database::create(dir.join("a.lobster")).unwrap();
        db.change(|writer| {
            let texts = ["code", "note"].map(|name| Field::new(name, Type::String));
            let fields = texts.into_iter().chain([Field::new("scan", Type::File)]).collect();
            writer.create_collection("bills", fields)?;
            for (code, content) in [("a", Some("one")), ("b", Some("two")), ("c", None)] {
                let file =
                    content.map(|text| File::new("a.txt", None, text.as_bytes())).transpose()?;
                let file = file.map_or(Value::Null, |file| Value::File(Box::new(file)));
                writer.insert(
                    "bills",
                    None,
                    &[Value::Str(code.into()), Value::Str("old".into()), file],
                )?;
            }
            Ok(())
        })
        .unwrap();
    }
    let import = |name: &str, content: &str, step: &[&str]| {
        fs::write(dir.join(name), content).unwrap();
        let args = ["import", "a.lobster", name, "--into", "bills", "--update-by", "code"];
        run(&dir, &[&args[..], step].concat())
    };
    let before = bills(&dir);
    // The rows before the empty cell are good, and they are not saved either.
    let json = r#"[{"code":"d","note":"new"},{"code":"a","note":"new","scan":{"name":"n.txt","text":"three"}},
        {"code":"b","note":"new","scan":null}]"#;
    let csv = "code,note,scan\nd,new,\nc,new,\nb,new,\n";
    for (name, content) in [("bills.json", json), ("bills.csv", csv)] {
        let (is_good, text) = import(name, content, &[]);
        assert!(!is_good, "{text}");
        for part in ["record 3 of the file", "column 'scan'", "file of record 2", "'drop scan'"] {
            assert!(text.contains(part), "{part}: {text}");
        }
        assert_eq!(bills(&dir), before, "{name}");
    }

    // Without the column, the file stays.
    let (is_good, text) = import("bills.csv", "code,note,scan\nb,new,\n", &["--step", "drop scan"]);
    assert!(is_good, "{text}");
    assert!(!text.contains("replaced"), "{text}");
    // A record without a file, a new record, and a cell that replaces a file.
    let (is_good, text) =
        import("bills.json", &json.replace(r#""code":"b""#, r#""code":"c""#), &[]);
    assert!(is_good, "{text}");
    assert!(text.contains("imported 3 records into bills\nreplaced 1 file in bills\n"), "{text}");
    let bill = |code: &str, content: Option<&str>| {
        (code.to_owned(), "new".to_owned(), content.map(|text| text.as_bytes().to_vec()))
    };
    let after =
        [bill("a", Some("three")), bill("b", Some("two")), bill("c", None), bill("d", None)];
    assert_eq!(bills(&dir), after);
    // The same file again, a first file, and a record that two rows change.
    let row = |code: &str, text: &str| {
        format!(r#"{{"code":"{code}","note":"new","scan":{{"name":"n.txt","text":"{text}"}}}}"#)
    };
    let rows = [row("a", "three"), row("c", "four"), row("b", "five"), row("b", "six")];
    let (is_good, text) = import("bills.json", &format!("[{}]", rows.join(",")), &[]);
    assert!(is_good, "{text}");
    assert!(text.contains("imported 4 records into bills\nreplaced 1 file in bills\n"), "{text}");
    let (is_good, text) =
        import("bills.json", &format!("[{},{}]", row("a", "seven"), row("b", "eight")), &[]);
    assert!(is_good, "{text}");
    assert!(text.contains("replaced 2 files in bills\n"), "{text}");
    // A new name of the field protects its files too.
    good(&dir, &["field", "rename", "a.lobster", "bills", "scan", "paper", "--yes"]);
    let (is_good, text) = import("bills.csv", "code,paper\nb,\n", &[]);
    assert!(!is_good && text.contains("column 'paper': the empty cell would remove"), "{text}");
    good(&dir, &["check", "a.lobster"]);
}
