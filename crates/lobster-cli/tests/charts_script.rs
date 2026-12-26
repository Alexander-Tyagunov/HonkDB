//! Runs `deploy/lobster-charts-copy.sh`. A directory takes the place of the cloud.

// The script needs `dd` and `stat` of Linux.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::fs::{self, File};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use lobster_plot::empty_live_page;

const TOOLS: [&str; 18] = [
    "cat", "cmp", "cp", "date", "dd", "false", "flock", "grep", "head", "ls", "mkdir", "mv", "rm",
    "sed", "sleep", "stat", "tr", "wc",
];

struct Copy(common::TestDir);

impl Copy {
    fn new(name: &str) -> Self {
        let dir = common::directory(name);
        for name in ["conf", "pages", "cloud", "state"] {
            fs::create_dir(dir.join(name)).unwrap();
        }
        Self(dir)
    }

    fn settings(&self, upload: &str, delete: &str) {
        let dir = self.0.display();
        let text = format!(
            "PAGES='{dir}/pages'\ncloud='{dir}/cloud'\nlist() {{ ls \"$cloud\"; }}\n\
             upload() {{ {upload}; }}\ndelete() {{ {delete}; }}\n"
        );
        fs::write(self.0.join("conf/charts.conf"), text).unwrap();
    }

    fn command(&self) -> Command {
        let script = Path::new(env!("CARGO_MANIFEST_DIR"));
        let script = script.join("../../deploy/lobster-charts-copy.sh");
        let mut command = common::script(&script, &TOOLS, &self.0.join("bin"));
        command.env("LOBSTER_CONF", self.0.join("conf"));
        command.env("STATE_DIRECTORY", self.0.join("state"));
        command
    }

    /// Runs the script, and returns its errors.
    fn run(&self) -> String {
        let output = self.command().output().unwrap();
        let errors = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.success(), errors.is_empty(), "{errors}");
        errors
    }

    fn page(&self, name: &str) -> PathBuf {
        self.0.join("pages").join(name)
    }

    fn there(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.0.join("cloud").join(name)).ok()
    }
}

/// A page with numbers has the same head as the empty one.
fn page(text: &str) -> String {
    empty_live_page(60).unwrap().replace("This chart is not available.", text)
}

fn name(sign: char) -> String {
    format!("{}.html", String::from(sign).repeat(32))
}

#[test]
fn the_storage_gets_only_the_pages_of_the_folder() {
    let copy = Copy::new("charts-same");
    let (good, gone) = (name('a'), name('b'));
    copy.settings("cp \"$1\" \"$cloud/$2\"", "rm \"$cloud/$1\"");
    fs::write(copy.page(&good), page("one")).unwrap();
    fs::write(copy.0.join("cloud").join(&gone), page("from a machine that is gone")).unwrap();
    fs::write(copy.0.join("cloud/logo.html"), "mine").unwrap();
    fs::write(copy.page("notes.html"), "private").unwrap();
    assert_eq!(copy.run(), "");
    assert_eq!(copy.there(&good).unwrap(), page("one"));
    assert_eq!((copy.there(&gone), copy.there("notes.html")), (None, None));
    assert_eq!(copy.there("logo.html").unwrap(), "mine");

    // Somebody deleted the page there, and later an upload fails.
    fs::remove_file(copy.0.join("cloud").join(&good)).unwrap();
    assert_eq!(copy.run(), "");
    assert!(copy.there(&good).is_some());
    copy.settings("false", "rm \"$cloud/$1\"");
    fs::write(copy.page(&good), empty_live_page(60).unwrap()).unwrap();
    assert!(copy.run().contains("cannot upload"));
    assert_eq!(copy.there(&good), None, "the old numbers stay");
    fs::write(copy.page(&good), page("one")).unwrap();
    copy.settings("cp \"$1\" \"$cloud/$2\"", "rm \"$cloud/$1\"");
    assert_eq!(copy.run(), "");

    fs::write(copy.page(&good), page("two")).unwrap();
    copy.settings("false", "false");
    assert!(copy.run().contains("cannot upload"));
    fs::remove_file(copy.page(&good)).unwrap();
    assert!(copy.run().contains("cannot delete"));
    copy.settings("cp \"$1\" \"$cloud/$2\"", "rm \"$cloud/$1\"");
    assert_eq!(copy.run(), "");
    assert_eq!(copy.there(&good), None);

    // A folder that is not there says nothing about the charts.
    fs::write(copy.page(&good), page("three")).unwrap();
    assert_eq!(copy.run(), "");
    fs::rename(copy.0.join("pages"), copy.0.join("away")).unwrap();
    assert!(!copy.run().is_empty());
    assert!(copy.there(&good).is_some());
}

#[test]
fn nothing_else_goes_out_under_the_name_of_a_page() {
    let copy = Copy::new("charts-wrong");
    let secret = copy.0.join("secret");
    // Also with the head of a page, a file behind a link stays here.
    fs::write(&secret, page("secret")).unwrap();
    symlink(&secret, copy.page(&name('1'))).unwrap();
    let pipe = Command::new(common::find("mkfifo")).arg(copy.page(&name('2'))).status().unwrap();
    assert!(pipe.success());
    fs::create_dir(copy.page(&name('3'))).unwrap();
    let old_policy = page("x").replace("default-src 'none'", "default-src *");
    let wrong = [
        page(&"x".repeat(256 << 10)),
        "<p>hello</p>".to_owned(),
        old_policy,
        page("<ScRipt src=//evil.example></ScRipt>"),
        page("<META http-equiv=\"refresh\" content=\"0;url=https://evil.example\">"),
    ];
    for (sign, text) in ('4'..).zip(wrong) {
        fs::write(copy.page(&name(sign)), text).unwrap();
    }
    // An old page of the same chart does not stay when the new one is wrong.
    fs::write(copy.0.join("cloud").join(name('5')), page("old")).unwrap();
    let good = name('a');
    fs::write(copy.page(&good), page("good")).unwrap();
    copy.settings("cp \"$1\" \"$cloud/$2\"", "rm \"$cloud/$1\"");
    let errors = copy.run();
    for sign in '1'..='8' {
        assert!(errors.contains(&format!("{} is not a page", name(sign))), "{sign}: {errors}");
    }
    let there = fs::read_dir(copy.0.join("cloud")).unwrap();
    let there: Vec<_> = there.map(|file| file.unwrap().file_name()).collect();
    assert_eq!(there, [good.as_str()]);
}

#[test]
fn old_numbers_go_away_when_the_writer_does_not_run() {
    let copy = Copy::new("charts-old");
    copy.settings("cp \"$1\" \"$cloud/$2\"", "rm \"$cloud/$1\"");
    let (numbers, empty) = (name('a'), name('b'));
    fs::write(copy.page(&numbers), page("5")).unwrap();
    fs::write(copy.page(&empty), empty_live_page(60).unwrap()).unwrap();
    let age = |hours: u64| {
        for name in [&numbers, &empty] {
            let file = File::options().write(true).open(copy.page(name)).unwrap();
            file.set_modified(SystemTime::now() - Duration::from_secs(hours * 3_600)).unwrap();
        }
    };
    age(2);
    assert_eq!(copy.run(), "");
    age(3);
    assert!(copy.run().contains("too old"));
    assert!(copy.there(&numbers).is_none() && copy.there(&empty).is_some());
}

#[test]
fn a_slow_copy_does_not_overwrite_a_newer_page() {
    let copy = Copy::new("charts-slow");
    let name = name('a');
    fs::write(copy.page(&name), page("old")).unwrap();
    copy.settings("cat \"$1\" > \"$cloud/$2\"; : > \"$cloud/begun\"; sleep 2", "rm \"$cloud/$1\"");
    let mut slow = copy.command().spawn().unwrap();
    while copy.there("begun").is_none() {
        std::thread::sleep(Duration::from_millis(20));
    }
    fs::write(copy.page(&name), page("new")).unwrap();
    assert!(copy.run().contains("another copy runs"));
    assert!(slow.wait().unwrap().success());
    assert_eq!(copy.run(), "");
    assert_eq!(copy.there(&name).unwrap(), page("new"));
}
