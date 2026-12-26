//! Runs `deploy/lobster-backup.sh` with a real server. A directory takes the place of the cloud.

#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::fs;
use std::io::{BufRead, BufReader, ErrorKind};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Output, Stdio};

fn lobster(command: &[&str], db: &Path, args: &[&str]) -> String {
    let output = common::lobster().args(command).arg(db).args(args).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).unwrap()
}

fn files(dir: &Path) -> Vec<String> {
    let names = fs::read_dir(dir).unwrap().map(|file| file.unwrap().file_name());
    let mut names: Vec<_> = names.map(|name| name.into_string().unwrap()).collect();
    names.sort();
    names
}

#[test]
fn the_backup_script_uploads_and_keeps_three_copies() {
    let dir = common::directory("backup-script");
    let [conf, local, upload, cloud] =
        ["conf", "local", "upload", "cloud"].map(|name| dir.join(name));
    for dir in [&conf, &local, &upload, &cloud] {
        fs::create_dir_all(dir).unwrap();
    }
    let db = dir.join("main.lobster");
    lobster(&["new"], &db, &[]);
    let token = lobster(&["token", "add"], &db, &["backup", "--role", "admin"]);

    let child = common::lobster()
        .arg("serve")
        .arg(&db)
        .args(["--listen", "127.0.0.1:0", "--backup-dir"])
        .arg(&local)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut server = common::Server(child);
    let mut log = BufReader::new(server.stderr.take().unwrap());
    let mut line = String::new();
    log.read_line(&mut line).unwrap();
    let port = line.split("127.0.0.1:").nth(1).unwrap().split('"').next().unwrap();

    let settings = |upload: &str| {
        let local = local.display();
        let text = format!(
            "BACKUP_DIR='{local}'\nLOBSTER_URL=http://127.0.0.1:{port}\nupload() {{ {upload}; }}\n"
        );
        fs::write(conf.join("backup.conf"), text).unwrap();
    };
    fs::write(conf.join("backup.header"), format!("Authorization: Bearer {token}")).unwrap();
    let run_with = |variables: &[(&str, &str)]| -> Output {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../deploy/lobster-backup.sh");
        let tools = ["curl", "sed", "cp", "ln", "ls", "grep", "sort", "tail", "rm", "false"];
        let mut command = common::script(&script, &tools, &dir.join("bin"));
        command.env("LOBSTER_CONF", &conf).envs(variables.iter().copied()).output().unwrap()
    };
    let run = || run_with(&[]);

    fs::write(local.join("notes.txt"), "not a backup").unwrap();
    // A run that stopped in the middle left this.
    fs::write(upload.join("main-20260101T000000Z.lobster"), "old").unwrap();
    settings(&format!("cp \"$1\" '{}'", cloud.display()));
    for _ in 0..5 {
        let output = run();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    }
    let uploaded = files(&cloud);
    assert_eq!(uploaded.len(), 5);
    assert_eq!(files(&local), [&uploaded[2..], &["notes.txt".to_owned()]].concat());
    lobster(&["check"], &cloud.join(&uploaded[4]), &[]);

    // Settings of a person do not change where the script connects.
    let other = TcpListener::bind("127.0.0.1:0").unwrap();
    other.set_nonblocking(true).unwrap();
    let proxy = format!("http://{}", other.local_addr().unwrap());
    let output = run_with(&[("http_proxy", &proxy), ("all_proxy", &proxy), ("ALL_PROXY", &proxy)]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let home = dir.join("home");
    fs::create_dir_all(&home).unwrap();
    fs::write(home.join(".curlrc"), format!("proxy = \"{proxy}\"\n")).unwrap();
    let output = run_with(&[("HOME", home.to_str().unwrap())]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(other.accept().unwrap_err().kind(), ErrorKind::WouldBlock);

    // An upload that fails is an error, and it removes nothing.
    settings("false");
    assert!(!run().status.success());
    assert_eq!(files(&local).len(), 5);
    assert!(files(&upload).is_empty());
    // So is a token that is not valid.
    fs::write(conf.join("backup.header"), "Authorization: Bearer lob_0\n").unwrap();
    let output = run();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("valid token"));

    server.kill().unwrap();
    server.wait().unwrap();
}

#[test]
fn the_backup_script_uploads_no_link() {
    let dir = common::directory("backup-link");
    let [local, upload, cloud] = ["local", "upload", "cloud"].map(|name| dir.join(name));
    for dir in [&local, &upload, &cloud, &dir.join("bin")] {
        fs::create_dir_all(dir).unwrap();
    }
    // This stands in for curl and a server whose container somebody else controls.
    let name = "main-20260101T000000Z.lobster";
    let curl = dir.join("bin/curl");
    fs::write(&curl, format!("#!/bin/sh\necho '{{\"file\":\"{name}\"}}'\n")).unwrap();
    fs::set_permissions(&curl, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    fs::write(dir.join("backup.header"), "Authorization: Bearer lob_0\n").unwrap();
    let run_with = |from: &str| {
        let to = cloud.display();
        let text = format!("BACKUP_DIR='{from}'\nupload() {{ cp \"$1\" '{to}'; }}\n");
        fs::write(dir.join("backup.conf"), text).unwrap();
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../deploy/lobster-backup.sh");
        let tools = ["sed", "cp", "ln", "ls", "grep", "sort", "tail", "rm"];
        let mut command = common::script(&script, &tools, &dir.join("bin"));
        command.env("LOBSTER_CONF", &dir).output().unwrap()
    };
    let run = || run_with(local.to_str().unwrap());

    std::os::unix::fs::symlink(dir.join("backup.header"), local.join(name)).unwrap();
    let output = run();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("is not a normal file"));
    assert!(files(&cloud).is_empty() && files(&upload).is_empty());

    fs::remove_file(local.join(name)).unwrap();
    fs::write(local.join(name), "a backup").unwrap();
    let output = run();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(files(&cloud), [name]);
    assert!(files(&upload).is_empty());

    // The container can make a folder in the backups, and a slash at the end must not lead there.
    let inside = local.join("upload");
    fs::create_dir(&inside).unwrap();
    fs::write(inside.join("other.lobster"), "of the container").unwrap();
    for end in ["/", "//", "/."] {
        let output = run_with(&format!("{}{end}", local.display()));
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        assert_eq!(files(&inside), ["other.lobster"]);
    }

    // The script deletes what is in "upload", so that must not be the folder of the backups.
    let refused = |from: &Path, kept: &Path| {
        let output = run_with(from.to_str().unwrap());
        assert!(!output.status.success());
        let error = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(error.contains("must be a directory of its own"), "{error}");
        assert!(kept.exists());
    };
    let backup = upload.join(name);
    fs::write(&backup, "a backup").unwrap();
    refused(&upload, &backup);
    fs::remove_dir_all(&upload).unwrap();
    refused(&local, &local.join(name));
    std::os::unix::fs::symlink(&local, &upload).unwrap();
    refused(&local, &local.join(name));
}

#[test]
fn the_backup_script_uses_http_only_on_this_computer() {
    let dir = common::directory("backup-address");
    let local = dir.join("local");
    for dir in [&local, &dir.join("upload"), &dir.join("bin")] {
        fs::create_dir_all(dir).unwrap();
    }
    fs::write(dir.join("backup.header"), "Authorization: Bearer lob_0\n").unwrap();
    // `false` stands in for curl, so no address gets a connection.
    std::os::unix::fs::symlink(common::find("false"), dir.join("bin/curl")).unwrap();
    let run = |url: &str| {
        let from = local.display();
        let text = format!("BACKUP_DIR='{from}'\nLOBSTER_URL='{url}'\nupload() {{ false; }}\n");
        fs::write(dir.join("backup.conf"), text).unwrap();
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../deploy/lobster-backup.sh");
        let mut command = common::script(&script, &[], &dir.join("bin"));
        let output = command.env("LOBSTER_CONF", &dir).output().unwrap();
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
        assert!(answer.starts_with("LOBSTER_URL must start with"), "{bad}: {answer}");
    }
}

#[test]
fn the_key_script_keeps_only_a_complete_key() {
    let dir = common::directory("key-script");
    let run = |load: &str| {
        fs::write(dir.join("key.conf"), format!("load() {{ {load}; }}\n")).unwrap();
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../deploy/lobster-key.sh");
        let tools = ["cat", "chmod", "id", "mkdir", "mv", "seq", "tr"];
        let mut command = common::script(&script, &tools, &dir.join("bin"));
        command.env("LOBSTER_CONF", &dir).env("LOBSTER_RUN", dir.join("run"));
        let output = command.env("LOBSTER_TRIES", "1").output().unwrap();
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
    lobster(&["key", "new"], &new, &[]);
    // A cloud gives the text without the end of the line, or adds another one.
    assert!(run(&format!("tr -d '\\n' <'{}'", new.display())).0);
    lobster(&["new"], &dir.join("a.lobster"), &["--key-file", key.to_str().unwrap()]);
    assert!(run(&format!("cat '{}'; echo", new.display())).0);
    assert_eq!(fs::read(&key).unwrap().len(), 65);
    assert!(run(&format!("cat '{}'", new.display())).0);
    let mode = std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&key).unwrap().permissions());
    assert_eq!(mode & 0o777, 0o400);
}
