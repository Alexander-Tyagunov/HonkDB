//! Reads any text as a recipe, and applies it to a small file. The written form of a recipe must
//! mean the same.
#![no_main]

use std::path::PathBuf;
use std::sync::LazyLock;

use libfuzzer_sys::fuzz_target;
use lobster_core::Database;
use lobster_import::{Export, FileKind, Recipe, Tab, read_tabs};

const TABLE: &str = "id,name,total,placed,note\n\
    1,Ann Lee,\"$1,234.50\",31.12.2026,=1+1\n\
    2, Bo ,(5),1/2/2026 6:30 PM,\n\
    3,Cy,7,2026-02-03,\"a, b\"\n\
    3,,,,x\n";

struct Input {
    tabs: Vec<Tab>,
    dir: PathBuf,
}

static INPUT: LazyLock<Input> = LazyLock::new(|| {
    let dir = std::env::temp_dir().join(format!("lobster-fuzz-recipe-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.csv"), TABLE).unwrap();
    Input { tabs: read_tabs(&dir.join("a.csv")).unwrap(), dir }
});

fuzz_target!(|text: &str| {
    let Ok(recipe) = Recipe::read(text) else { return };
    let written = recipe.to_string();
    let again = Recipe::read(&written).unwrap_or_else(|error| panic!("{error}: {written}"));
    assert_eq!(again, recipe, "{written}");

    let path = INPUT.dir.join("db.lobster");
    let _ = std::fs::remove_file(&path);
    let db = Database::create(&path).unwrap();
    let zone = db.read().unwrap().catalog().zone().unwrap();
    let Ok(tables) = recipe.tables(&INPUT.tabs, zone) else { return };
    if recipe.run(&db, tables, |_| true).is_err() {
        assert!(db.read().unwrap().catalog().collections.is_empty());
        return;
    }
    db.check().unwrap();
    let snapshot = db.read().unwrap();
    for (tab, kind) in recipe.tabs.iter().zip(FileKind::ALL.into_iter().cycle()) {
        let export = Export { query: tab.into.clone(), steps: Vec::new(), kind };
        export.run(&snapshot, std::io::sink(), |_| true).unwrap();
    }
});
