//! Reads any text as a recipe, and applies it to a small file. The written form of a recipe must
//! mean the same.
#![no_main]

#[path = "../../crates/test_dir.rs"]
mod test_dir;

use std::sync::LazyLock;

use libfuzzer_sys::fuzz_target;
use lobster_core::{Database, Params};
use lobster_import::{Export, FileKind, Recipe, Tab, read_tabs};
use test_dir::TestDir;

const TABLE: &str = "id,name,total,placed,note\n\
    1,Ann Lee,\"$1,234.50\",31.12.2026,=1+1\n\
    2, Bo ,(5),1/2/2026 6:30 PM,\n\
    3,Cy,7,2026-02-03,\"a, b\"\n\
    3,,,,x\n";

static TABS: LazyLock<Vec<Tab>> = LazyLock::new(|| {
    let dir = TestDir::new("fuzz-recipe");
    std::fs::write(dir.join("a.csv"), TABLE).unwrap();
    read_tabs(&dir.join("a.csv")).unwrap()
});

fuzz_target!(|text: &str| {
    let Ok(recipe) = Recipe::read(text) else { return };
    let written = recipe.to_string();
    let again = Recipe::read(&written).unwrap_or_else(|error| panic!("{error}: {written}"));
    assert_eq!(again, recipe, "{written}");

    // One folder for each input, because a static value never goes away.
    let dir = TestDir::new("fuzz-recipe");
    let db = Database::create(dir.join("db.lobster")).unwrap();
    let zone = db.read().unwrap().catalog().zone().unwrap();
    let Ok(tables) = recipe.tables(&TABS, zone) else { return };
    if recipe.run(&db, tables, |_| true).is_err() {
        assert!(db.read().unwrap().catalog().collections.is_empty());
        return;
    }
    db.check().unwrap();
    let snapshot = db.read().unwrap();
    for (tab, kind) in recipe.tabs.iter().zip(FileKind::ALL.into_iter().cycle()) {
        let (query, params) = (tab.into.clone(), Params::default());
        let export = Export { query, steps: Vec::new(), kind, params, zone: None };
        export.run(&snapshot, std::io::sink(), |_| true).unwrap();
    }
});
