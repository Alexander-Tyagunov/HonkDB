//! Files that try to use all of the memory.
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::fs::{self, File};
use std::path::PathBuf;

use lobster_import::Source;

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
