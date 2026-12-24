//! Files that try to use all of the memory.
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;

use lobster_import::{Source, read_tabs};
use zip::write::{SimpleFileOptions, ZipWriter};

fn read(name: &str, content: &str) -> Result<usize, String> {
    let path = path(name);
    fs::write(&path, content).unwrap();
    let result = Source::read(&path);
    fs::remove_file(&path).unwrap();
    result.map(|source| source.rows.len()).map_err(|e| e.to_string())
}

fn path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("lobster-import-{}-{name}", std::process::id()))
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

#[test]
fn a_large_file_or_a_device_is_refused() {
    let large = path("large.csv");
    // Windows reserves the space, so the file is only a little larger than the limit.
    File::create(&large).unwrap().set_len(257 << 20).unwrap();
    let error = Source::read(&large).unwrap_err().to_string();
    fs::remove_file(&large).unwrap();
    assert!(error.contains("larger than"), "{error}");

    #[cfg(unix)]
    {
        let link = path("zero.csv");
        std::os::unix::fs::symlink("/dev/zero", &link).unwrap();
        let error = Source::read(&link).unwrap_err().to_string();
        fs::remove_file(&link).unwrap();
        assert!(error.contains("not a normal file"), "{error}");
    }
}

#[test]
fn a_small_excel_file_cannot_unpack_to_a_large_one() {
    let path = path("bomb.xlsx");
    let mut zip = ZipWriter::new(File::create(&path).unwrap());
    zip.start_file("xl/sharedStrings.xml", SimpleFileOptions::default()).unwrap();
    let part = vec![b' '; 1 << 20];
    for _ in 0..257 {
        zip.write_all(&part).unwrap();
    }
    zip.finish().unwrap();
    assert!(fs::metadata(&path).unwrap().len() < 1 << 20);
    let error = read_tabs(&path).unwrap_err().to_string();
    fs::remove_file(&path).unwrap();
    assert!(error.contains("unpacks to too much data"), "{error}");
}

#[test]
fn a_cell_that_covers_the_sheet_does_not_fill_the_memory() {
    let path = path("merged.xlsx");
    let mut zip = ZipWriter::new(File::create(&path).unwrap());
    let kind = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet";
    let links = format!(
        r#"<Relationships><Relationship Id="r1" Type="{kind}" Target="worksheets/a.xml"/></Relationships>"#
    );
    let start =
        links.replace("worksheet\"", "officeDocument\"").replace("worksheets/a", "xl/workbook");
    let book = r#"<workbook xmlns:r="r"><sheets><sheet name="A" sheetId="1" r:id="r1"/></sheets></workbook>"#;
    let sheet = r#"<worksheet><sheetData><row r="1"><c r="A1"><v>7</v></c><c r="XFD1"><v>1</v></c></row>
        <row r="1048576"><c r="A1048576"><v>1</v></c></row></sheetData>
        <mergeCells><mergeCell ref="A1:XFC1048575"/></mergeCells></worksheet>"#;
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
    let error = read_tabs(&path).unwrap_err().to_string();
    fs::remove_file(&path).unwrap();
    assert!(error.contains("too many cells"), "{error}");
}
