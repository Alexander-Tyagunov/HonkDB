//! Runs `deploy/lobster-backup.sh` with a real server. A directory takes the place of the cloud.

#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::fs;
use std::io::{BufRead, BufReader};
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
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("backup-script");
    let _ = fs::remove_dir_all(&dir);
    let [conf, local, cloud] = ["conf", "local", "cloud"].map(|name| dir.join(name));
    for dir in [&conf, &local, &cloud] {
        fs::create_dir_all(dir).unwrap();
    }
    let db = dir.join("main.lobster");
    lobster(&["new"], &db, &[]);
    let token = lobster(&["token", "add"], &db, &["backup", "--role", "admin"]);

    let mut server = common::lobster()
        .arg("serve")
        .arg(&db)
        .args(["--listen", "127.0.0.1:0", "--backup-dir"])
        .arg(&local)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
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
    let run = || -> Output {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../deploy/lobster-backup.sh");
        let tools = ["curl", "sed", "cp", "ls", "grep", "sort", "tail", "rm", "false"];
        let mut command = common::script(&script, &tools, &dir.join("bin"));
        command.env("LOBSTER_CONF", &conf).output().unwrap()
    };

    fs::write(local.join("notes.txt"), "not a backup").unwrap();
    settings(&format!("cp \"$1\" '{}'", cloud.display()));
    for _ in 0..5 {
        let output = run();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    }
    let uploaded = files(&cloud);
    assert_eq!(uploaded.len(), 5);
    assert_eq!(files(&local), [&uploaded[2..], &["notes.txt".to_owned()]].concat());
    lobster(&["check"], &cloud.join(&uploaded[4]), &[]);

    // An upload that fails is an error, and it removes nothing.
    settings("false");
    assert!(!run().status.success());
    assert_eq!(files(&local).len(), 5);
    // So is a token that is not valid.
    fs::write(conf.join("backup.header"), "Authorization: Bearer lob_0\n").unwrap();
    let output = run();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("valid token"));

    server.kill().unwrap();
    server.wait().unwrap();
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_key_script_keeps_only_a_complete_key() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("key-script");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let run = |load: &str| {
        fs::write(dir.join("key.conf"), format!("load() {{ {load}; }}\n")).unwrap();
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../deploy/lobster-key.sh");
        let tools =
            ["cat", "chmod", "grep", "id", "mkdir", "mv", "printf", "rm", "seq", "tr", "wc"];
        let mut command = common::script(&script, &tools, &dir.join("bin"));
        command.env("LOBSTER_CONF", &dir).env("LOBSTER_RUN", dir.join("run"));
        command.env("LOBSTER_TRIES", "1").output().unwrap().status.success()
    };
    let key = dir.join("run/key");
    for wrong in [
        "false",
        "echo",
        "echo 1234",
        "printf 'g%.0s' $(seq 64)",
        "printf 'a%.0s' $(seq 64); echo; echo b",
    ] {
        assert!(!run(wrong) && !key.exists(), "{wrong}");
    }
    let new = dir.join("new.key");
    lobster(&["key", "new"], &new, &[]);
    // A cloud gives the text with or without the end of the line.
    assert!(run(&format!("tr -d '\\n' <'{}'", new.display())));
    lobster(&["new"], &dir.join("a.lobster"), &["--key-file", key.to_str().unwrap()]);
    assert!(run(&format!("cat '{}'", new.display())));
    let mode = std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&key).unwrap().permissions());
    assert_eq!(mode & 0o777, 0o400);
}
