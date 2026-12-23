//! Runs `deploy/lobster-backup.sh` with a real server. A directory takes the place of the cloud.

#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Output, Stdio};

const LOBSTER: &str = env!("CARGO_BIN_EXE_lobster");

fn lobster(command: &[&str], db: &Path, args: &[&str]) -> String {
    let output = Command::new(LOBSTER).args(command).arg(db).args(args).output().unwrap();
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

    let mut server = Command::new(LOBSTER)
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
        Command::new("sh").arg(script).env("LOBSTER_CONF", &conf).output().unwrap()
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
