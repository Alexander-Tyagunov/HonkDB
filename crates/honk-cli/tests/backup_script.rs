//! Runs the scripts of the Debian package, the backup with a real server. A directory takes the place of the cloud.
//! `packaging/deb/test/service.sh` tests their services.

#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::fs;
use std::io::{BufRead, BufReader, ErrorKind};
use std::net::TcpListener;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn honk(command: &[&str], db: &Path, args: &[&str]) -> String {
    let output = common::honk().args(command).arg(db).args(args).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).unwrap()
}

fn files(dir: &Path) -> Vec<String> {
    let names = fs::read_dir(dir).unwrap().map(|file| file.unwrap().file_name());
    let mut names: Vec<_> = names.map(|name| name.into_string().unwrap()).collect();
    names.sort();
    names
}

const TOOLS: [&str; 13] = [
    "cp", "curl", "false", "find", "grep", "ls", "mktemp", "mv", "rm", "sed", "sort", "stat",
    "tail",
];

fn program(path: &Path, text: &str) {
    fs::write(path, format!("#!/bin/sh\n{text}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// The folders of the service, as the package makes them, and one for the cloud.
struct Place {
    dir: common::TestDir,
    new: PathBuf,
    copies: PathBuf,
    cloud: PathBuf,
}

impl Place {
    fn new(name: &str) -> Self {
        let dir = common::directory(name);
        let [new, copies, cloud] = ["new", "copies", "cloud"].map(|name| dir.join(name));
        for folder in [&new, &copies, &cloud, &dir.join("bin"), &dir.join("conf")] {
            fs::create_dir(folder).unwrap();
        }
        fs::set_permissions(&new, fs::Permissions::from_mode(0o2770)).unwrap();
        // Each run is one second later, so the test does not wait for the clock.
        fs::write(dir.join("clock"), "10").unwrap();
        let clock = dir.join("clock");
        let clock = clock.display();
        let text =
            format!("read -r n <'{clock}'; echo $((n + 1)) >'{clock}'; echo 20260101T0000${{n}}Z");
        program(&dir.join("bin/date"), &text);
        Self { dir, new, copies, cloud }
    }

    fn settings(&self, header: &str, conf: &str) {
        fs::write(self.dir.join("conf/backup.header"), header).unwrap();
        fs::write(self.dir.join("conf/backup.conf"), conf).unwrap();
    }

    /// `upload` copies to the cloud.
    fn copies_to_cloud(&self, header: &str, url: &str) {
        let cloud = self.cloud.display();
        self.settings(header, &format!("HONK_URL={url}\nupload() {{ cp \"$1\" '{cloud}'; }}\n"));
    }

    /// This stands in for curl and a server that somebody else controls.
    fn answer(&self, name: &str) {
        program(&self.dir.join("bin/curl"), &format!("echo '{{\"file\":\"{name}\"}}'"));
    }

    fn command(&self) -> Command {
        let script =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/deb/honkdb-backup.sh");
        let mut command = common::script(&script, &TOOLS, &self.dir.join("bin"));
        command.env("CREDENTIALS_DIRECTORY", self.dir.join("conf"));
        command.env("HONK_BACKUPS", &*self.dir);
        command
    }

    fn run(&self) -> Output {
        self.command().output().unwrap()
    }

    fn works(&self) {
        let output = self.run();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    }

    fn fails(&self, reason: &str) {
        let output = self.run();
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success() && error.contains(reason), "{error}");
    }
}

#[test]
fn the_backup_script_uploads_and_keeps_three_copies() {
    let place = Place::new("backup-script");
    let db = place.dir.join("main.honk");
    honk(&["new"], &db, &[]);
    let token = honk(&["user", "add"], &db, &["backup", "--role", "backup"]);

    let child = common::honk()
        .arg("serve")
        .arg(&db)
        .args(["--listen", "127.0.0.1:0", "--backup-group-read", "--backup-dir"])
        .arg(&place.new)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut server = common::Server(child);
    let mut log = BufReader::new(server.stderr.take().unwrap());
    let mut line = String::new();
    // For root, a warning comes first.
    while !line.contains("127.0.0.1:") {
        line.clear();
        assert!(log.read_line(&mut line).unwrap() > 0);
    }
    let port = line.split("127.0.0.1:").nth(1).unwrap().split('"').next().unwrap();
    let url = format!("http://127.0.0.1:{port}");
    let header = format!("Authorization: Bearer {token}");
    place.copies_to_cloud(&header, &url);

    // What a run left that stopped in the middle, and a file of a person.
    fs::create_dir(place.copies.join("run.old")).unwrap();
    fs::write(place.copies.join("run.old/copy"), "old").unwrap();
    fs::write(place.copies.join("notes.txt"), "not a backup").unwrap();
    for _ in 0..5 {
        place.works();
    }
    let uploaded = files(&place.cloud);
    assert_eq!(uploaded.len(), 5);
    assert_eq!(files(&place.copies), [&uploaded[2..], &["notes.txt".to_owned()]].concat());
    // The server keeps only the time of the last one.
    assert_eq!(files(&place.new), ["main.last-backup"]);
    let copy = place.copies.join(&uploaded[4]);
    assert_eq!(fs::metadata(&copy).unwrap().mode() & 0o777, 0o640);
    honk(&["check"], &place.cloud.join(&uploaded[4]), &[]);

    // Settings of a person do not change where the script connects.
    let other = TcpListener::bind("127.0.0.1:0").unwrap();
    other.set_nonblocking(true).unwrap();
    let proxy = format!("http://{}", other.local_addr().unwrap());
    let home = place.dir.join("home");
    fs::create_dir(&home).unwrap();
    fs::write(home.join(".curlrc"), format!("proxy = \"{proxy}\"\n")).unwrap();
    let mut command = place.command();
    command.env("HOME", &home);
    for name in ["http_proxy", "all_proxy", "ALL_PROXY"] {
        command.env(name, &proxy);
    }
    let output = command.output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(other.accept().unwrap_err().kind(), ErrorKind::WouldBlock);

    // An upload that fails is an error, and it removes nothing.
    place.settings(&header, &format!("HONK_URL={url}\nupload() {{ false; }}\n"));
    place.fails("");
    assert_eq!(files(&place.copies).len(), 5);
    // So is a token that is not valid.
    place.copies_to_cloud("Authorization: Bearer hnk_0\n", &url);
    place.fails("valid token");

    server.kill().unwrap();
    server.wait().unwrap();
}

#[test]
fn a_server_that_somebody_took_over_cannot_choose_what_the_backup_uploads() {
    let place = Place::new("backup-link");
    place.copies_to_cloud("Authorization: Bearer hnk_0\n", "http://127.0.0.1:7600");
    let name = "main-99990101T000000Z.honk";
    let file = place.new.join(name);
    let secret = place.dir.join("conf/backup.header");

    place.answer(name);
    symlink(&secret, &file).unwrap();
    place.fails("is not a normal file");
    fs::create_dir(&file).unwrap();
    fs::write(file.join("a"), "").unwrap();
    place.fails("is not a normal file");
    assert!(Command::new(common::find("mkfifo")).arg(&file).status().unwrap().success());
    place.fails("is not a normal file");
    assert!(files(&place.cloud).is_empty() && files(&place.copies).is_empty());
    assert!(secret.exists());

    // Names that are not the ones of a backup, also of a file that exists.
    fs::write(place.dir.join("main-20260101T000000Z.honk"), "outside").unwrap();
    for wrong in [
        "",
        "../main-20260101T000000Z.honk",
        "main.honk",
        "-f",
        "main-20260101T000000Z.honk/",
        "main-20260101T000000Z.honk\"}\n{\"file\":\"a",
        "shop-20260101T000000Z.honk",
    ] {
        place.answer(wrong);
        place.fails("a wrong name");
    }

    // The clock of the backup gives the name, so no copy stays the newest for ever.
    place.answer(name);
    for _ in 0..4 {
        fs::write(&file, "a backup").unwrap();
        place.works();
    }
    let copies = files(&place.copies);
    assert_eq!(copies.len(), 3);
    assert!(copies.iter().all(|copy| copy.starts_with("main-20260101T0000")), "{copies:?}");

    // It never replaces a copy, also when the clock goes back.
    fs::write(place.dir.join("clock"), &copies[2][18..20]).unwrap();
    fs::write(&file, "another one").unwrap();
    place.fails("exists already");
    assert_eq!(fs::read(place.copies.join(&copies[2])).unwrap(), b"a backup");
    assert_eq!(files(&place.copies), copies);

    // What stays in the folder of the server for more than a day goes away, and a link leads nowhere.
    let old = ["main-1.honk", "main-2.honk.partial", "notes.txt"].map(|name| place.new.join(name));
    for file in &old {
        fs::write(file, "").unwrap();
    }
    symlink(&secret, place.new.join("main-3.honk")).unwrap();
    let touch = |date: &str, file: &Path| {
        let touch = Command::new(common::find("touch")).args(["-h", "-d", date]).arg(file).status();
        assert!(touch.unwrap().success());
    };
    for name in files(&place.new) {
        touch("2 days ago", &place.new.join(name));
    }
    fs::write(&file, "a backup").unwrap();
    fs::write(place.new.join("main-4.honk"), "of today").unwrap();
    place.works();
    assert_eq!(files(&place.new), ["main-4.honk", "notes.txt"]);
    assert!(secret.exists());
}

#[test]
fn the_backup_script_uses_http_only_on_this_computer() {
    let place = Place::new("backup-address");
    // This stands in for curl, so no address gets a connection. It is no link to `false`: on a new Ubuntu, that is one
    // program with many names, and it refuses the name of another program.
    program(&place.dir.join("bin/curl"), "exit 1");
    let run = |url: &str| {
        place.settings("", &format!("HONK_URL='{url}'\nupload() {{ false; }}\n"));
        let output = place.run();
        assert!(!output.status.success());
        String::from_utf8(output.stderr).unwrap()
    };
    for good in [
        "",
        "http://127.0.0.1",
        "http://127.0.0.1:7600",
        "http://[::1]",
        "http://[::1]:7600",
        "https://db.example.com:7600",
    ] {
        assert_eq!(run(good), "no backup: \n", "{good}");
    }
    for bad in [
        "http://db.example.com:7600",
        "HTTP://db.example.com:7600",
        "db.example.com:7600",
        "http://localhost:7600",
        "http://127.0.0.10:7600",
        "http://127.0.0.1.example.com",
        "http://127.0.0.1:7600@db.example.com",
        "http://[::1]:7600@db.example.com",
        "http://[::1].example.com",
        "https://",
        "ftp://127.0.0.1",
    ] {
        let answer = run(bad);
        assert!(answer.starts_with("HONK_URL must start with"), "{bad}: {answer}");
    }
}

#[test]
fn the_key_script_keeps_only_a_complete_key() {
    let dir = common::directory("key-script");
    fs::create_dir(dir.join("run")).unwrap();
    let run = |load: &str| {
        fs::write(dir.join("key.conf"), format!("load() {{ {load}; }}\n")).unwrap();
        let script =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/deb/honkdb-key.sh");
        let tools = ["cat", "chmod", "mv", "seq", "tr"];
        let mut command = common::script(&script, &tools, &dir.join("bin"));
        command.env("CREDENTIALS_DIRECTORY", &dir).env("RUNTIME_DIRECTORY", dir.join("run"));
        let output = command.env("HONK_TRIES", "1").output().unwrap();
        (output.status.success(), String::from_utf8(output.stderr).unwrap())
    };
    let key = dir.join("run/key");
    for wrong in [
        "false",
        "echo",
        "echo 1234",
        "printf 'g%.0s' $(seq 64)",
        "printf 'a%.0s' $(seq 64); echo; echo b",
    ] {
        assert!(!run(wrong).0 && !key.exists(), "{wrong}");
    }
    // The error helps to find the mistake, and does not show the text.
    let (_, error) = run("echo not-the-key");
    let hint = "load() gave 11 characters, and a key is 64 characters of 0-9 and a-f";
    assert!(error.contains(hint) && !error.contains("not-the-key"), "{error}");
    let new = dir.join("new.key");
    honk(&["key", "new"], &new, &[]);
    // A cloud gives the text without the end of the line, or adds another one.
    assert!(run(&format!("tr -d '\\n' <'{}'", new.display())).0);
    honk(&["new"], &dir.join("a.honk"), &["--key-file", key.to_str().unwrap()]);
    assert!(run(&format!("cat '{}'; echo", new.display())).0);
    assert_eq!(fs::read(&key).unwrap().len(), 65);
    assert!(run(&format!("cat '{}'", new.display())).0);
    assert_eq!(fs::metadata(&key).unwrap().mode() & 0o777, 0o440);
}
