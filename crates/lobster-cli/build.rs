//! Gives the commit of the source to `lobster --version` and to `/v1/info`.
//!
//! A build without git, or outside a checkout, works too. The commit is then `unknown`, unless the
//! variable `LOBSTER_COMMIT` gives one.

use std::env;
use std::path::Path;
use std::process::Command;

/// What goes into the program. A change here starts this script again.
const SOURCES: [&str; 7] = [
    "Cargo.toml",
    "Cargo.lock",
    "crates/lobster-store",
    "crates/lobster-core",
    "crates/lobster-import",
    "crates/lobster-plot",
    "crates/lobster-cli",
];

fn main() {
    println!("cargo::rerun-if-env-changed=LOBSTER_COMMIT");
    let given = env::var("LOBSTER_COMMIT").ok().filter(|commit| is_commit(commit));
    let commit = given.or_else(from_git).unwrap_or_else(|| "unknown".to_owned());
    println!("cargo::rustc-env=LOBSTER_SOURCE_COMMIT={commit}");
    println!("cargo::rustc-env=LOBSTER_VERSION={} ({commit})", env!("CARGO_PKG_VERSION"));
}

/// Git has ids of two lengths, for SHA-1 and SHA-256.
fn is_commit(text: &str) -> bool {
    [40, 64].contains(&text.len()) && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The commit of this checkout, with a remark when a file is different from it.
fn from_git() -> Option<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2)?;
    for source in SOURCES {
        println!("cargo::rerun-if-changed={}", root.join(source).display());
    }
    // A copy of the source inside another repository must not get the commit of that one.
    git(root, &["ls-files", "--error-unmatch", "crates/lobster-cli/build.rs"])?;
    // The second file changes with each commit.
    for name in ["HEAD", "logs/HEAD"] {
        let path = root.join(git(root, &["rev-parse", "--git-path", name])?);
        if path.exists() {
            println!("cargo::rerun-if-changed={}", path.display());
        }
    }
    let commit = git(root, &["rev-parse", "HEAD"]).filter(|commit| is_commit(commit))?;
    let mut args = vec!["status", "--porcelain", "--"];
    args.extend(SOURCES);
    let is_changed = git(root, &args).is_none_or(|changes| !changes.is_empty());
    Some(if is_changed { format!("{commit}, changed") } else { commit })
}

/// A build only reads the repository, so it takes no lock that another command of git needs.
fn git(root: &Path, args: &[&str]) -> Option<String> {
    let mut command = Command::new("git");
    let output = command.arg("--no-optional-locks").arg("-C").arg(root).args(args).output().ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    output.status.success().then(|| text.trim().to_owned())
}
