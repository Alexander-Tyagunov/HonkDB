//! Each example of LobsterQuery in the documents works.
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

#[path = "../../test_dir.rs"]
mod test_dir;

use std::fs;
use std::path::Path;

use lobster_core::{Database, Field, History, QueryOptions, Schedule, Trigger, Type};
use lobster_import::{Recipe, STEPS, Step, demo};
use test_dir::TestDir;

/// All lines in the code blocks of the documents, with their place. A block for the shell has none.
fn examples() -> Vec<(String, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let files = fs::read_dir(root.join("docs")).unwrap().map(|file| file.unwrap().path());
    // That one is a plan, with examples from before the features existed.
    let files = files.filter(|path| !path.ends_with("business-features.md"));
    // A test in `lobster-cli` compares the results of these two.
    let files = files
        .filter(|path| !path.ends_with("query-guide.md") && !path.ends_with("query-mistakes.md"));
    let files = files.filter(|path| path.extension().is_some_and(|name| name == "md"));
    let mut lines = Vec::new();
    for path in files.chain([root.join("README.md")]) {
        let mut language = None;
        for (i, line) in fs::read_to_string(&path).unwrap().lines().enumerate() {
            if let Some(name) = line.strip_prefix("```") {
                language = if language.is_none() { Some(name.trim().to_owned()) } else { None };
            } else if language.as_ref().is_some_and(|it| it != "bash") {
                let name = path.file_name().unwrap().display();
                lines.push((format!("{name}:{}", i + 1), line.to_owned()));
            }
        }
    }
    lines
}

/// Put the folder in the first variable, because the last one goes away first.
fn database(name: &str) -> (TestDir, Database) {
    let dir = TestDir::new(name);
    let db = Database::create(dir.join("shop.lobster")).unwrap();
    (dir, db)
}

#[test]
fn the_queries_in_the_documents_work() {
    let (_dir, db) = database("queries");
    db.change(|w| w.set_history(Some(History { days: None }))).unwrap();
    demo::fill(&db).unwrap();
    let mut count = 0;
    for (place, line) in examples() {
        let mut words = line.split_whitespace();
        let is_ours =
            ["customers", "orders", "items", "products"].map(Some).contains(&words.next());
        // Not a line of the grammar.
        if !is_ours || !["|", "as"].map(Some).contains(&words.next()) {
            continue;
        }
        // The demo shop has no history before this test.
        let query = line.replace("as of \"2025-01-31\"", "as of now()");
        let options = QueryOptions { max_rows: 10, ..Default::default() };
        let result = db.query(&query, &options);
        let result = result.unwrap_or_else(|error| panic!("{place}: {error}\n{line}"));
        assert!(line.contains("not has") || !result.rows.is_empty(), "{place} finds nothing");
        count += 1;
    }
    assert!(count >= 12, "only {count} queries");
}

#[test]
fn the_triggers_and_schedules_in_the_documents_work() {
    let (_dir, db) = database("rules");
    let collections = [
        ("products", "stock int"),
        (
            "orders",
            "status string, total decimal, product link products, quantity int, name string",
        ),
        ("payments", "order link orders, amount decimal, at timestamp"),
        ("notes", "order int"),
        ("log", "text string"),
        ("invoices", "status string, due date"),
        ("reports", "day date, kind string"),
        ("sessions", "ends timestamp"),
    ];
    db.change(move |w| {
        for (name, fields) in collections {
            let field = |text: &str| {
                let (name, ty) = text.trim().split_once(' ').unwrap();
                let link = ty.strip_prefix("link ").map(|to| Type::Link(to.to_owned()));
                Field::new(name, link.unwrap_or_else(|| ty.parse().unwrap()))
            };
            w.create_collection(name, fields.split(',').map(field).collect())?;
        }
        Ok(())
    })
    .unwrap();
    let mut count = [0, 0];
    for (place, rule) in examples() {
        let name = "example".to_owned();
        let shown = format!("{place}: {rule}");
        let result = if rule.starts_with("every ") {
            count[1] += 1;
            db.change(move |w| {
                w.set_schedules(vec![Schedule { name: name.clone(), rule: rule.clone() }])
            })
        } else if ["on insert ", "on update ", "on delete "].iter().any(|on| rule.starts_with(on)) {
            count[0] += 1;
            db.change(move |w| {
                w.set_triggers("orders", vec![Trigger { name: name.clone(), rule: rule.clone() }])
            })
        } else {
            continue;
        };
        result.unwrap_or_else(|error| panic!("{shown}: {error}"));
    }
    assert!(count[0] >= 3 && count[1] >= 3, "{count:?}");
}

#[test]
fn the_steps_and_the_recipe_in_the_guide_work() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/import.md");
    // Git on Windows can change the line ends.
    let text = fs::read_to_string(path).unwrap().replace("\r\n", "\n");
    let recipe = text.split("```").find(|block| block.starts_with("text\ntab ")).unwrap();
    let recipe = recipe.strip_prefix("text\n").unwrap();
    assert_eq!(Recipe::read(recipe).unwrap().to_string(), recipe);

    let lines = text.lines().filter_map(|line| line.strip_prefix("| `")?.split_once("` |"));
    let mut steps = 0;
    for (line, _) in lines {
        Recipe::read(&format!("{line}\ninto a")).unwrap();
        steps += usize::from(Step::read(line).is_ok());
    }
    assert_eq!(steps, STEPS.len());
}
