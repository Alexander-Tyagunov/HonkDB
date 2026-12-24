//! The folders of the tests leave nothing behind.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

#[path = "../../test_dir.rs"]
mod test_dir;

use std::fs;

use test_dir::TestDir;

#[test]
fn a_failed_test_leaves_no_folder() {
    let dir = TestDir::new("fails");
    let path = dir.to_path_buf();
    let result = std::thread::spawn(move || {
        fs::write(dir.join("a.lobster"), "a").unwrap();
        panic!("this test fails on purpose");
    })
    .join();
    assert!(result.is_err());
    assert!(!path.exists());
}

#[cfg(unix)]
#[test]
fn only_old_folders_of_tests_are_removed() {
    use std::time::{Duration, SystemTime};

    let temp = TestDir::new("old");
    let two_days_ago = SystemTime::now() - Duration::from_secs(2 * 24 * 60 * 60);
    let names = [
        "lobster-serve-123-0",
        "lobster-serve-123-1",
        "lobster-serve-123-2",
        "lobster-browser-Ab12",
        "lobster-123-4",
        "other-serve-123-0",
    ];
    for name in names {
        fs::create_dir(temp.join(name)).unwrap();
    }
    // A test still writes to this one.
    fs::write(temp.join("lobster-serve-123-1/shop.lobster"), "new").unwrap();
    for name in names.iter().filter(|name| !name.ends_with("123-2")) {
        let dir = fs::File::open(temp.join(name)).unwrap();
        dir.set_modified(two_days_ago).unwrap();
    }
    test_dir::remove_old(&temp);
    let left: Vec<_> = names.into_iter().filter(|name| temp.join(name).exists()).collect();
    assert_eq!(left, names[1..]);
}
