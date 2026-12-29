//! Opens the files that released programs wrote, and works with them. From 0.4.0 on, each version must
//! read all data of the files of each earlier release, also the memory and the website content.
//!
//! `scripts/old_files.py` makes the files with the program of a release. Never replace one. A change that
//! cannot keep a test here needs the approval of the owner, and a tested way to move the data.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use common::{TestDir, directory};
use serde_json::{Value as Json, json};

/// Each release with files to download. A new release adds its number here.
const RELEASES: [&str; 2] = ["0.4.0", "0.4.1"];
/// The password in `scripts/old_files.py`.
const PASSWORD: &str = "only for this test";

/// A copy of one file, with the secret that opens it.
struct Old {
    dir: TestDir,
    is_encrypted: bool,
}

impl Old {
    fn new(test: &str, release: &str, is_encrypted: bool) -> Self {
        let end = if is_encrypted { "-encrypted" } else { "" };
        let dir = directory(&format!("release-{release}-{test}"));
        fs::copy(file(&format!("release-{release}{end}.honk")), dir.join("a.honk")).unwrap();
        fs::write(dir.join("password"), PASSWORD).unwrap();
        Self { dir, is_encrypted }
    }

    #[track_caller]
    fn run(&self, args: &[&str]) -> String {
        let mut command = common::honk();
        command.current_dir(&self.dir).args(args);
        if self.is_encrypted {
            command.args(["--password-file", "password"]);
        }
        let output = command.output().unwrap();
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{args:?}: {error}");
        String::from_utf8(output.stdout).unwrap()
    }

    #[track_caller]
    fn json(&self, args: &[&str]) -> Json {
        serde_json::from_str(&self.run(args)).unwrap()
    }

    #[track_caller]
    fn rows(&self, db: &str, query: &str) -> Json {
        self.json(&["query", db, query])["rows"].clone()
    }

    #[track_caller]
    fn ask(&self, db: &str, question: &Json) -> Json {
        self.json(&["content", "read", db, &question.to_string()])
    }

    #[track_caller]
    fn write(&self, changes: &Json, more: &[&str]) -> Json {
        fs::write(self.dir.join("changes.json"), changes.to_string()).unwrap();
        let args = ["content", "write", "a.honk", "changes.json"];
        self.json(&[&args, more].concat())["content"][0].clone()
    }

    /// Looks at all kinds of data. A page is the HTML that visitors see.
    #[track_caller]
    fn look(&self, db: &str) {
        let bills = "bills | where total > 37.25 | sort -total \
                     | select number, customer.full_name, due, total, with_tax, meeting";
        let meeting = "2027-03-01T09:30:00[Europe/Paris]";
        assert_eq!(
            self.rows(db, bills),
            json!([
                ["INV-0007", "Ada", "2026-12-15", "1000.00", "1190", meeting],
                ["INV-0150", "Chloé Šimić", "2026-12-15", "37.50", "44.625", meeting],
            ])
        );
        let customers = self.rows(db, "customers | select full_name, plan");
        assert_eq!(customers, json!([["Chloé Šimić", "free"], ["Ada", "pro"]]));
        assert_eq!(self.rows(db, "log | agg count()"), json!([["150"]]));
        let history = self.json(&["history", db, "bills", "7"]);
        assert_eq!(history["changes"][0]["before"]["total"], json!(1.75), "{history}");
        let _ = fs::remove_file(self.dir.join("scan.txt"));
        self.run(&["file", "get", db, "bills", "1", "scan", "scan.txt"]);
        assert_eq!(fs::read(self.dir.join("scan.txt")).unwrap(), b"long text ".repeat(900));

        assert!(self.run(&["zone", db]).contains("Europe/Berlin"));
        assert!(self.run(&["trigger", db]).contains("insert log { text: number }"));
        assert!(self.run(&["schedule", db]).contains("every day at 09:00"));
        assert!(self.run(&["role", db]).contains("write bills where owner = me()"));

        let notes = self.json(&["memory", "recall", db, "refund"]);
        assert_eq!(notes["notes"][0]["text"], "We refund a bill for 14 days.", "{notes}");
        let notes = self.json(&["memory", "recall", db, "scan"]);
        assert!(notes.to_string().contains("The scan is long."), "{notes}");

        let draft = self.ask(db, &json!({ "ask": "outline", "path": "index" }));
        assert!(draft["outline"].as_str().unwrap().contains("Not published yet"), "{draft}");
        for (version, path, text) in [
            (1, "index", "<h1>Fresh bread</h1><p>Baked <strong>today</strong></p>"),
            (1, "gone", "<h1>Only in the first version</h1>"),
            (2, "index", "<h1>Fresh bread every day</h1>"),
            (2, "blog/first", "<h1>We are open</h1>"),
        ] {
            let page = self.ask(db, &json!({ "ask": "pages", "path": path, "version": version }));
            let html = page["pages"][0]["html"].as_str().unwrap();
            assert!(html.contains(text) && html.contains("--gap:1rem"), "{html}");
        }
        let check = self.run(&["check", db]);
        assert!(check.contains("no damage"), "{check}");
        assert!(check.contains("2 documents with 4 blocks, and 2 versions"), "{check}");
    }

    /// Changes records, a note, a type and a draft, and publishes them.
    #[track_caller]
    fn change(&self) {
        let bill = r#"insert bills { total: 2, rate: 0.5, owner: "ada", customer: 1, month: 500 }"#;
        self.run(&["write", "a.honk", bill]);
        let last = self.rows("a.honk", "bills | sort -id | take 1 | select number, due");
        assert_eq!(last[0][0], "INV-0151");
        assert_eq!(self.rows("a.honk", "log | agg count()"), json!([["151"]]));
        self.run(&["undo", "a.honk", "9"]);
        assert_eq!(self.rows("a.honk", "bills | where id = 7 | select total"), json!([["1.75"]]));

        self.write(
            &json!([
                { "op": "set_type", "name": "text", "definition": {
                    "settings": [{ "name": "text", "type": "text" }],
                    "template": [{ "tag": "p", "children": [{ "value": "text" }] }] } },
                { "op": "set_block", "block": 2, "seen": 3, "settings": { "text": "Bread and cake" } },
                { "op": "add_blocks", "at": { "after": 2 },
                  "blocks": [{ "type": "text", "settings": { "text": "New" } }] },
            ]),
            &[],
        );
        // The deleted page comes back from the version of the old program.
        self.write(&json!([{ "op": "restore_document", "document": 3, "version": 1 }]), &[]);
        let mut publish = json!({ "op": "publish", "documents": [1, 3], "expected": 2 });
        publish["sha256"] = self.write(&json!([publish]), &["--dry-run"])["sha256"].clone();
        let version = self.write(&json!([publish]), &[])["version"].clone();
        for (path, text) in [("index", "<p>New</p>"), ("gone", "Only in the first version")] {
            let page = self.ask("a.honk", &json!({ "ask": "pages", "path": path }));
            assert!(page.to_string().contains(text), "{page}");
        }
        self.write(&json!([{ "op": "go_back", "version": 1, "expected": version }]), &[]);
        let page = self.ask("a.honk", &json!({ "ask": "pages", "path": "index" }));
        assert!(page.to_string().contains("<h1>Fresh bread</h1>"), "{page}");
        assert!(self.run(&["check", "a.honk"]).contains("and 3 versions"));
    }
}

fn file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../honk-core/tests/files").join(name)
}

#[test]
fn a_file_of_each_release_keeps_all_its_data() {
    for release in RELEASES {
        let old = Old::new("plain", release, false);
        old.look("a.honk");
        old.run(&["backup", "a.honk", "copy.honk"]);
        old.look("copy.honk");
        old.run(&["restore", "copy.honk", "restored.honk"]);
        old.look("restored.honk");
        old.change();
        let changed = old.rows("a.honk", "bills");
        fs::rename(old.dir.join("restored.honk"), old.dir.join("a.honk")).unwrap();
        old.run(&["upgrade", "a.honk"]);
        old.look("a.honk");
        old.change();
        assert_eq!(old.rows("a.honk", "bills"), changed);
    }
}

/// Each command needs time for the password, so this has fewer of them.
#[test]
fn an_encrypted_file_of_each_release_keeps_all_its_data() {
    for release in RELEASES {
        let old = Old::new("encrypted", release, true);
        old.run(&["backup", "a.honk", "copy.honk"]);
        old.run(&["upgrade", "copy.honk"]);
        old.look("copy.honk");
        old.change();
    }
}

/// The site in the folder is the same for the program that wrote the versions and for this one.
#[cfg(unix)]
#[test]
fn the_folder_of_a_site_has_each_version_with_its_picture() {
    for release in RELEASES {
        let old = Old::new("folder", release, false);
        for (version, pages) in [("1", 3), ("2", 2)] {
            let text = ["content", "publish", "a.honk", "--to", version, "--site-version", version];
            let text = old.run(&text);
            assert!(text.contains(&format!("{pages} pages")), "{text}");
            let folder = old.dir.join(version);
            let picture = fs::read_dir(folder.join("media")).unwrap().next().unwrap().unwrap();
            assert!(fs::read(picture.path()).unwrap().starts_with(b"\x89PNG"));
            let html = fs::read_to_string(folder.join("index.html")).unwrap();
            assert!(html.contains(picture.file_name().to_str().unwrap()), "{html}");
        }
    }
}

/// `DB.users` is beside the database, and its tokens stay valid.
#[test]
fn the_users_of_each_release_can_still_use_the_server() {
    for release in RELEASES {
        let old = Old::new("users", release, false);
        let users = format!("release-{release}.honk.users");
        fs::copy(file(&users), old.dir.join("a.honk.users")).unwrap();
        let token = fs::read_to_string(file(&format!("release-{release}.token"))).unwrap();
        let list = old.run(&["user", "list", "a.honk"]);
        assert!(list.contains("website") && list.contains("sales"), "{list}");

        let child = common::honk()
            .current_dir(&old.dir)
            .args(["serve", "a.honk", "--listen", "127.0.0.1:0"])
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut server = common::Server(child);
        let log = BufReader::new(server.stderr.take().unwrap());
        let start =
            log.lines().map(Result::unwrap).find(|line| line.contains("\"start\"")).unwrap();
        let address = start.split("http://").nth(1).unwrap().split('"').next().unwrap();
        let post =
            |path: &str, body: &Json| common::post(address, token.trim(), path, &body.to_string());
        assert_eq!(post("/v1/query", &json!({ "query": "bills | take 1" })), 200);
        assert_eq!(post("/v1/content", &json!({ "ask": "pages", "path": "index" })), 200);
        let add = json!([{ "op": "insert", "collection": "log", "record": { "text": "new" } }]);
        assert_eq!(post("/v1/write", &json!({ "changes": add })), 200);
        assert_eq!(common::post(address, "hnk_wrong", "/v1/query", "{}"), 401);
    }
}
