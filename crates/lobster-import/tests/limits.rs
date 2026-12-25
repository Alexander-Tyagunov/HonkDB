//! Files that try to use all of the memory.
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

#[path = "../../test_dir.rs"]
mod test_dir;

use std::fs::{self, File};
use std::io::Write;
use std::time::{Duration, Instant};

use lobster_core::{Database, Field, Type, Value};
use lobster_import::{Plan, Source, read_tabs};
use test_dir::TestDir;
use zip::write::{SimpleFileOptions, ZipWriter};

fn read(name: &str, content: &str) -> Result<usize, String> {
    let dir = TestDir::new("import");
    let path = dir.join(name);
    fs::write(&path, content).unwrap();
    Source::read(&path).map(|source| source.rows.len()).map_err(|e| e.to_string())
}

#[test]
fn records_with_different_fields_do_not_fill_the_memory() {
    let records: String = (0..100_000).map(|i| format!("{{\"field{i}\":1}}\n")).collect();
    assert!(read("wide.jsonl", &records).unwrap_err().contains("cells"));
    let header = vec!["a"; 1001].join(",");
    assert!(read("wide.csv", &header).unwrap_err().contains("columns"));
}

#[test]
fn deep_json_gives_an_error() {
    let deep = format!("[{{\"a\":{}1{}}}]", "[".repeat(100_000), "]".repeat(100_000));
    assert!(read("deep.json", &deep).unwrap_err().contains("recursion"));
    assert_eq!(read("good.json", "[{\"a\":[[1]]},{\"a\":2}]"), Ok(2));
}

/// The reader takes a few more levels than a field, so the import itself has the limit too.
#[test]
fn an_import_saves_at_most_64_levels() {
    let dir = TestDir::new("import-levels");
    let db = Database::create(dir.join("a.lobster")).unwrap();
    for name in ["a.json", "a.jsonl"] {
        for (levels, is_good) in [(64, true), (65, false)] {
            let record = format!("{{\"a\":{}1{}}}", "[".repeat(levels), "]".repeat(levels));
            let text = if name == "a.json" { format!("[{record}]") } else { record };
            let path = dir.join(name);
            fs::write(&path, text).unwrap();
            let source = Source::read(&path).unwrap();
            let into = format!("{}_{levels}", name.replace('.', "_"));
            let plan = Plan::new(&source, &into, db.read().unwrap().catalog());
            let result = plan.run(&db, &source, |_| true).map_err(|error| error.to_string());
            if is_good {
                assert_eq!(result, Ok(1), "{into}");
            } else {
                assert!(result.unwrap_err().contains("more than 64 lists"), "{into}");
                assert!(db.read().unwrap().catalog().collection(&into).is_err(), "{into}");
            }
        }
    }
}

/// Who knows the hash of a file does not get its content into another record.
#[test]
fn an_import_does_not_take_a_hash_for_a_file() {
    let dir = TestDir::new("import-hash");
    let db = Database::create(dir.join("a.lobster")).unwrap();
    let file = lobster_core::File::new("a.txt", None, &b"BobMarker"[..]).unwrap();
    let hash = file.sha256_text();
    db.change(move |writer| {
        writer.create_collection("papers", vec![Field::new("scan", Type::File)])?;
        writer.insert("papers", None, &[Value::File(Box::new(file.clone()))]).map(drop)
    })
    .unwrap();
    for scan in [
        format!("\"{hash}\""),
        format!("{{\"sha256\":\"{hash}\"}}"),
        format!("{{\"name\":\"a.txt\",\"type\":\"text/plain\",\"size\":9,\"sha256\":\"{hash}\"}}"),
        format!("{{\"name\":\"a.txt\",\"text\":\"x\",\"sha256\":\"{hash}\"}}"),
    ] {
        let path = dir.join("a.jsonl");
        fs::write(&path, format!("{{\"scan\":{scan}}}")).unwrap();
        let source = Source::read(&path).unwrap();
        let plan = Plan::new(&source, "papers", db.read().unwrap().catalog());
        assert!(plan.run(&db, &source, |_| true).is_err(), "{scan}");
        let papers = db.read().unwrap();
        let collection = papers.catalog().collection("papers").unwrap();
        assert_eq!(papers.count(collection).unwrap(), 1, "{scan}");
    }
}

#[test]
fn a_large_file_or_a_device_is_refused() {
    let dir = TestDir::new("import");
    let large = dir.join("large.csv");
    // Windows reserves the space, so the file is only a little larger than the limit.
    File::create(&large).unwrap().set_len(257 << 20).unwrap();
    let error = Source::read(&large).unwrap_err().to_string();
    assert!(error.contains("larger than"), "{error}");

    #[cfg(unix)]
    {
        let link = dir.join("zero.csv");
        std::os::unix::fs::symlink("/dev/zero", &link).unwrap();
        let error = Source::read(&link).unwrap_err().to_string();
        assert!(error.contains("not a normal file"), "{error}");
    }
}

#[test]
fn a_small_excel_file_cannot_unpack_to_a_large_one() {
    let dir = TestDir::new("import");
    let path = dir.join("bomb.xlsx");
    let mut zip = ZipWriter::new(File::create(&path).unwrap());
    zip.start_file("xl/sharedStrings.xml", SimpleFileOptions::default()).unwrap();
    let part = vec![b' '; 1 << 20];
    for _ in 0..257 {
        zip.write_all(&part).unwrap();
    }
    zip.finish().unwrap();
    assert!(fs::metadata(&path).unwrap().len() < 1 << 20);
    let error = read_tabs(&path).unwrap_err().to_string();
    assert!(error.contains("unpacks to too much data"), "{error}");
}

/// Reads a workbook with this content of its one sheet.
fn read_sheet(name: &str, content: &str) -> Result<usize, String> {
    let dir = TestDir::new("import");
    let path = dir.join(name);
    let mut zip = ZipWriter::new(File::create(&path).unwrap());
    let kind = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet";
    let links = format!(
        r#"<Relationships><Relationship Id="r1" Type="{kind}" Target="worksheets/a.xml"/></Relationships>"#
    );
    let start =
        links.replace("worksheet\"", "officeDocument\"").replace("worksheets/a", "xl/workbook");
    let book = r#"<workbook xmlns:r="r"><sheets><sheet name="A" sheetId="1" r:id="r1"/></sheets></workbook>"#;
    let sheet = &format!("<worksheet>{content}</worksheet>");
    for (name, text) in [
        ("_rels/.rels", &start[..]),
        ("xl/_rels/workbook.xml.rels", &links),
        ("xl/workbook.xml", book),
        ("xl/worksheets/a.xml", sheet),
    ] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    let tabs = read_tabs(&path);
    let source = tabs.and_then(|tabs| tabs[0].source(tabs[0].header));
    source.map(|source| source.rows.len()).map_err(|e| e.to_string())
}

#[test]
fn a_cell_that_covers_the_sheet_does_not_fill_the_memory() {
    let sheet = r#"<sheetData><row r="1"><c r="A1"><v>7</v></c><c r="XFD1"><v>1</v></c></row>
        <row r="90000"><c r="A90000"><v>1</v></c></row></sheetData>
        <mergeCells><mergeCell ref="A1:XFC89999"/></mergeCells>"#;
    let error = read_sheet("merged.xlsx", sheet).unwrap_err();
    assert!(error.contains("too many cells"), "{error}");
}

/// WEB-21: one cell in the last row makes a million rows from a file of 1 KB.
#[test]
fn a_far_cell_does_not_keep_the_program_busy() {
    let start = Instant::now();
    let names = r#"<c r="A1" t="str"><v>a</v></c><c r="B1" t="str"><v>b</v></c>"#;
    let sheet = |row: usize, column: &str| {
        format!(
            r#"<sheetData><row r="1">{names}</row><row r="2"><c r="A2"><v>1</v></c></row>
            <row r="{row}"><c r="{column}{row}"><v>1</v></c></row></sheetData>"#
        )
    };
    let error = read_sheet("last-row.xlsx", &sheet(1_048_576, "A")).unwrap_err();
    assert!(error.contains("row 1048576 is after 1048573 empty rows"), "{error}");
    // The last column and many rows, below the limit for the gap.
    assert_eq!(read_sheet("far-cell.xlsx", &sheet(100_000, "XFD")), Ok(2));
    let first = read_sheet(
        "first-row.xlsx",
        r#"<sheetData><row r="1048576"><c r="A1048576"><v>1</v></c></row></sheetData>"#,
    );
    assert!(first.unwrap_err().contains("empty rows"));
    assert!(start.elapsed() < Duration::from_secs(10), "{:?}", start.elapsed());
}
