//! Who can read a private key on Windows. `ssh.exe` refuses a key when somebody else can.
//!
//! Google's program makes the folder `.ssh` with the right `OWNER RIGHTS` ([`OWNER`]) for its owner, and each file in it
//! gets the same right. `ssh.exe` does not know that this is the person, and refuses the key. So this gives the person
//! the same right under the own name, and removes the one for the owner.
//!
//! **What it guarantees.** Let `before` be all who can open the key at the start, and `after` the same at the end or
//! after an error in any step. Then `after` has nobody who is not in `before`, except the person who runs this. *Proof.*
//! The first step gives a right only to the person. The second one makes the rights of the folder the own ones of the
//! file, with no change of them. The third one removes the entry of the owner, who had everything through it, so the owner
//! does not get more. A key without the entry stays as it is, and also a key whose owner has less, see [`gives_owner_all`].

use std::ffi::OsString;
use std::path::Path;

/// The number of `OWNER RIGHTS`, which is the same on each computer.
const OWNER: &str = "*S-1-3-4";

/// Starts a program of the system, and gives its output when it ended well.
type Run<'r> = &'r dyn Fn(&str, &[OsString]) -> Option<String>;

/// `saved` is a new file in a private folder.
fn repair(key: &Path, saved: &Path, run: Run<'_>) -> Option<()> {
    let icacls = |words: &[&str]| {
        let words = words.iter().map(Into::into);
        run("icacls.exe", &std::iter::once(key.into()).chain(words).collect::<Vec<_>>())
    };
    // The names in the usual list have the language of the system. This file has the same signs on each one, in UTF-16.
    icacls(&["/save", saved.to_str()?])?;
    let rights: Vec<_> = std::fs::read(saved).ok()?.into_iter().filter(|byte| *byte != 0).collect();
    let rights = String::from_utf8_lossy(&rights);
    if !gives_owner_all(&rights) {
        return None;
    }
    let name = run("whoami.exe", &["/user", "/fo", "csv", "/nh"].map(Into::into))?;
    let person = person(&name)?;
    icacls(&["/grant", &format!("*{person}:F")])?;
    icacls(&["/inheritance:d"])?;
    icacls(&["/remove", OWNER])?;
    Some(())
}

/// Whether the owner has everything by an entry of its own, as in `(A;ID;FA;;;OW)`, and no entry says less. The owner of a
/// file can always change its rights when no entry is for the owner. So the removal of a smaller right would give more.
fn gives_owner_all(rights: &str) -> bool {
    let entries = rights.split(['(', ')']).map(|entry| entry.split(';').collect::<Vec<_>>());
    let mut own = entries.filter(|parts| matches!(parts.get(5), Some(&("OW" | "S-1-3-4"))));
    let is_all = |parts: Vec<&str>| parts.len() == 6 && parts[0] == "A" && parts[2] == "FA";
    own.next().is_some_and(is_all) && own.all(is_all)
}

/// The number of the person. The name comes before it.
fn person(text: &str) -> Option<&str> {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || c == '-';
    text.split(|c| !is_plain(c)).rfind(|word| word.starts_with("S-1-") && word.len() > 6)
}

/// After an error, `ssh` says what is wrong with the key.
#[cfg(windows)]
pub fn keep_private(key: &Path) {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::sync::{Mutex, PoisonError};

    /// Two connections start at the same time, and the steps of one must not come between the ones of the other.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(system) = std::env::var_os("SystemRoot").map(std::path::PathBuf::from) else { return };
    let folder = system.join("System32");
    if !key.is_absolute() || !key.is_file() || !folder.is_absolute() {
        return;
    }
    let Ok(private) = crate::folder::Folder::of_command() else { return };
    let _ = repair(key, &private.join("rights"), &|program, words| {
        let mut command = Command::new(folder.join(program));
        command.args(words).stdin(Stdio::null()).creation_flags(crate::console::NO_WINDOW);
        let output = command.output().ok()?;
        output.status.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    });
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "a failure must stop the test")]
mod tests {
    use std::cell::RefCell;

    use super::*;

    const KEY: &str = "/home/anna/.ssh/google_compute_engine";

    /// Runs the repair with a false system. The step `fails` has an error.
    fn steps(rights: &str, fails: usize) -> (Option<()>, Vec<String>) {
        let folder = crate::folder::Folder::of_command().unwrap();
        let saved = folder.join("rights");
        let all = RefCell::new(Vec::new());
        let result = repair(Path::new(KEY), &saved, &|program, words| {
            let words: Vec<_> = words.iter().map(|word| word.to_str().unwrap()).collect();
            let words = words.join(" ").replace(saved.to_str().unwrap(), "FILE");
            if words.contains("/save") {
                let text = format!("google_compute_engine\r\n{rights}\r\n");
                let text: Vec<_> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
                std::fs::write(&saved, text).unwrap();
            }
            all.borrow_mut().push(format!("{program} {words}"));
            let answer = "\"shop\\S-1-5-anna\",\"S-1-5-21-1-2-3-1001\"\r\n";
            (all.borrow().len() != fails).then(|| answer.to_owned())
        });
        (result, all.into_inner())
    }

    #[test]
    fn only_the_right_of_the_owner_gets_the_name_of_the_person() {
        let google = "D:AI(A;ID;FA;;;SY)(A;ID;FA;;;BA)(A;ID;FA;;;OW)";
        let (result, all) = steps(google, 0);
        assert_eq!(result, Some(()));
        assert_eq!(
            all,
            [
                format!("icacls.exe {KEY} /save FILE"),
                "whoami.exe /user /fo csv /nh".into(),
                format!("icacls.exe {KEY} /grant *S-1-5-21-1-2-3-1001:F"),
                format!("icacls.exe {KEY} /inheritance:d"),
                format!("icacls.exe {KEY} /remove *S-1-3-4"),
            ]
        );
        // Nothing is removed before the person has the own right.
        for fails in 1..=4 {
            assert_eq!(steps(google, fails).1.len(), fails);
        }
        // A smaller right of the owner stays, because without it the owner has more.
        for less in ["(A;;FR;;;OW)", "(D;;FA;;;OW)", "(A;;FA;;;OW)(D;;WD;;;OW)"] {
            assert_eq!(steps(&format!("D:AI(A;ID;FA;;;SY){less}"), 0).1.len(), 1, "{less}");
        }
        // Another key stays as it is.
        let usual = "D:AI(A;ID;FA;;;SY)(A;ID;FA;;;BA)(A;ID;FA;;;S-1-5-21-1-2-3-1001)";
        assert_eq!(steps(usual, 0).1.len(), 1);
    }
}
