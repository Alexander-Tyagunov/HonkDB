//! A directory for one test, which goes away together with the test.

use std::io::Write;
use std::ops::Deref;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::{env, fs};

/// The input of the guard closes when the test ends, also when somebody kills it. Then the guard
/// ends the programs of the test and removes the directory. The system can give the number of a
/// program that ended to another one, so the guard compares the name first.
const GUARD: &str = r#"
trap '' INT TERM HUP
pids=
while read -r pid; do pids="$pids $pid"; done
for pid in $pids; do
  case "$(ps -o command= -p "$pid")" in */lobster\ *) kill -9 "$pid" ;; esac
done
rm -rf "$1"
"#;

pub struct Dir {
    path: PathBuf,
    guard: Child,
}

impl Dir {
    /// Makes the directory, and removes an older one with this name first. Only this user can
    /// open it.
    pub fn new(path: PathBuf) -> Self {
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        // With its own process group, Ctrl-C in a terminal does not end it together with the test.
        let guard = Command::new("/bin/sh")
            .args(["-c", GUARD, "guard"])
            .arg(&path)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .current_dir(env::temp_dir())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .unwrap();
        Self { path, guard }
    }

    /// The program ends with the test.
    #[allow(dead_code, reason = "only some tests start programs")]
    pub fn guard(&self, program: &Child) {
        writeln!(self.guard.stdin.as_ref().unwrap(), "{}", program.id()).unwrap();
    }
}

impl Deref for Dir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.path
    }
}

impl AsRef<Path> for Dir {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        drop(self.guard.stdin.take());
        let _ = self.guard.wait();
    }
}
