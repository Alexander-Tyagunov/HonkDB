//! The private keys for `ssh` on this computer, so that a person does not have to know where they are.

use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

/// Google's program makes this key, and uses it for each machine.
pub const GOOGLE: &str = "google_compute_engine";
/// The order of `ssh`, with the best one first.
const USUAL: [&str; 3] = ["id_ed25519", "id_ecdsa", "id_rsa"];
/// The most files that are read.
const MOST: usize = 200;

/// The folder `.ssh` of this person.
pub fn folder() -> Option<PathBuf> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
    Some(PathBuf::from(home).join(".ssh")).filter(|folder| folder.is_absolute())
}

/// The private keys of this person, the usual ones first.
pub fn all() -> Vec<PathBuf> {
    folder().map(|folder| all_in(&folder)).unwrap_or_default()
}

fn all_in(folder: &Path) -> Vec<PathBuf> {
    let Ok(files) = fs::read_dir(folder) else { return Vec::new() };
    let files = files.take(MOST).filter_map(|file| Some(file.ok()?.path()));
    let mut all: Vec<_> = files.filter(|path| is_key(path)).collect();
    let place = |path: &PathBuf| USUAL.iter().position(|name| path.ends_with(name));
    all.sort_by_key(|path| (place(path).unwrap_or(USUAL.len()), path.clone()));
    all
}

/// Reads only the first line, which says what the file is.
fn is_key(path: &Path) -> bool {
    let mut start = [0; 40];
    let is_file = path.is_file();
    let read = |start: &mut [u8]| File::open(path)?.read(start);
    let size = if is_file { read(&mut start).unwrap_or(0) } else { 0 };
    let start = String::from_utf8_lossy(&start[..size]);
    start.starts_with("-----BEGIN ") && start.contains("PRIVATE KEY-----")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;
    use crate::test_dir::TestDir;

    #[test]
    fn only_private_keys_are_found_and_the_usual_one_is_first() {
        let dir = TestDir::new("connections-keys");
        let write = |name: &str, text: &str| fs::write(dir.join(name), text).unwrap();
        assert!(all_in(&dir).is_empty());
        write("work", "-----BEGIN OPENSSH PRIVATE KEY-----\nx\n");
        write("work.pub", "ssh-ed25519 AAAA anna");
        write("config", "Host a\n");
        write("known_hosts", "a ssh-ed25519 AAAA");
        let work = dir.join("work");
        assert_eq!(all_in(&dir), std::slice::from_ref(&work));
        write("id_rsa", "-----BEGIN RSA PRIVATE KEY-----\nx\n");
        write("other", "-----BEGIN ENCRYPTED PRIVATE KEY-----\nx\n");
        fs::create_dir(dir.join("id_ecdsa")).unwrap();
        let all = all_in(&dir);
        assert_eq!(all, [dir.join("id_rsa"), dir.join("other"), work]);
        assert!(all_in(&dir.join("missing")).is_empty());
    }
}
