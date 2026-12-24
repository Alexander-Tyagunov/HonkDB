//! Reads any bytes as an Excel file, and imports what the reader finds.
//!
//! Random changes of a ZIP file only damage its checksums. So most inputs have the texts of the
//! inner parts, and this target packs them.
#![no_main]

use std::io::{Cursor, Write};
use std::path::PathBuf;
use std::sync::{LazyLock, Once};

use libfuzzer_sys::fuzz_target;
use lobster_core::Database;
use lobster_import::{read_tabs, suggest};
use lobster_store::Store;
use zip::write::{SimpleFileOptions, ZipWriter};

static DIR: LazyLock<PathBuf> = LazyLock::new(|| {
    std::env::temp_dir().join(format!("lobster-fuzz-excel-{}", std::process::id()))
});

/// The byte between two parts. It is never in UTF-8.
const END: u8 = 0xff;
const PARTS: [&str; 5] = [
    "xl/worksheets/sheet1.xml",
    "xl/sharedStrings.xml",
    "xl/styles.xml",
    "xl/workbook.xml",
    "xl/_rels/workbook.xml.rels",
];
const WORKBOOK: &str =
    r#"<workbook xmlns:r="r"><sheets><sheet name="A" sheetId="1" r:id="r1"/></sheets></workbook>"#;
const START: &str = r#"<Relationships><Relationship Id="b" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;
const LINKS: &str = r#"<Relationships><Relationship Id="r1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#;

/// The import catches a panic of the library that reads Excel files. The usual hook of a fuzz target
/// ends the process before that.
static HOOK: Once = Once::new();

fuzz_target!(|bytes: &[u8]| {
    HOOK.call_once(|| {
        std::panic::set_hook(Box::new(|info| {
            if !info.location().is_some_and(|place| place.file().contains("/calamine-")) {
                eprintln!("{info}");
                std::process::abort();
            }
        }));
    });
    std::fs::create_dir_all(&*DIR).unwrap();
    import(bytes);
    let _ = std::fs::remove_dir_all(&*DIR);
});

fn import(bytes: &[u8]) {
    let Some((format, content)) = bytes.split_first() else { return };
    let (name, packed) = match format % 4 {
        0 => ("file.xls", pack_old(content)),
        1 if content.starts_with(b"PK") => ("file.xlsx", content.to_vec()),
        1 => ("file.xls", content.to_vec()),
        _ => ("file.xlsx", pack(content)),
    };
    let path = DIR.join(name);
    std::fs::write(&path, packed).unwrap();
    let Ok(tabs) = read_tabs(&path) else { return };
    let database = DIR.join("db.lobster");
    let _ = std::fs::remove_file(&database);
    let db = Database::create(&database).unwrap();
    let suggestion = suggest(&tabs, db.read().unwrap().catalog());
    let Ok(suggestion) = suggestion else { return };
    let zone = db.read().unwrap().catalog().zone().unwrap();
    let Ok(tables) = suggestion.recipe.tables(&tabs, zone) else { return };
    if suggestion.recipe.run(&db, tables, |_| true).is_ok() {
        drop(db);
        Store::open(&database).unwrap().check().unwrap();
    }
}

/// The old format is one stream of records in a small file system.
fn pack_old(content: &[u8]) -> Vec<u8> {
    let mut file = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
    file.create_stream("/Workbook").unwrap().write_all(content).unwrap();
    file.flush().unwrap();
    file.into_inner().into_inner()
}

fn pack(content: &[u8]) -> Vec<u8> {
    let mut parts = content.split(|byte| *byte == END);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default();
    zip.start_file("_rels/.rels", options).unwrap();
    zip.write_all(START.as_bytes()).unwrap();
    for name in PARTS {
        let part = match (parts.next(), name) {
            (Some(part), _) if !part.is_empty() => part,
            (_, "xl/workbook.xml") => WORKBOOK.as_bytes(),
            (_, "xl/_rels/workbook.xml.rels") => LINKS.as_bytes(),
            _ => continue,
        };
        zip.start_file(name, options).unwrap();
        zip.write_all(part).unwrap();
    }
    zip.finish().unwrap().into_inner()
}
