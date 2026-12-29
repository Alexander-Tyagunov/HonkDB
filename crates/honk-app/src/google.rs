//! The tunnel of Google Cloud to a computer without a public address, the Identity-Aware Proxy.
//!
//! Google's program `gcloud` carries the bytes for `ssh`, and has the account of the person. The app finds the program
//! and writes its command, so that nobody needs a terminal or a settings file. See
//! <https://cloud.google.com/iap/docs/using-tcp-forwarding>.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::cloud::shown;
use crate::program;

pub const INSTALL: &str = "https://cloud.google.com/sdk/docs/install";
const MOST_TEXT: u64 = 64 << 10;
const PROGRAM: &str = if cfg!(windows) { "gcloud.cmd" } else { "gcloud" };

/// Where a computer is in Google Cloud. Its name there is the host of `ssh`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Google {
    pub project: String,
    pub zone: String,
}

impl Google {
    /// Nothing in these names can begin another word of the command.
    pub fn is_possible(&self) -> bool {
        let is_plain = |c: char| c.is_ascii_alphanumeric() || "-.:".contains(c);
        [&self.project, &self.zone]
            .iter()
            .all(|name| !name.is_empty() && name.len() <= 100 && name.chars().all(is_plain))
    }

    /// The command for `ssh`, which puts the name and the port in the place of `%h` and `%p`.
    pub fn command(&self) -> Result<String, String> {
        self.command_of(&find()?)
    }

    fn command_of(&self, program: &Path) -> Result<String, String> {
        let sign = if cfg!(windows) { '"' } else { '\'' };
        let program = program.to_str().filter(|path| !path.contains([sign, '\n']));
        let program = program.ok_or("The path of gcloud has a character that ssh cannot use.")?;
        let Self { project, zone } = self;
        Ok(format!(
            "{sign}{}{sign} compute start-iap-tunnel %h %p --listen-on-stdin --quiet --project={project} \
             --zone={zone}",
            program.replace('%', "%%")
        ))
    }
}

/// What the person can do about an error of a connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Help {
    Install,
    SignIn,
}

impl Help {
    /// `gcloud` names the command for a sign-in when it has no account, or when the account needs a new sign-in.
    pub fn of(error: &str) -> Option<Self> {
        if error.contains(INSTALL) {
            return Some(Self::Install);
        }
        let texts = ["gcloud auth login", "Reauthentication", "active account"];
        texts.iter().any(|text| error.contains(text)).then_some(Self::SignIn)
    }
}

/// Starts the sign-in of Google in the browser, and waits for its end. The app sees no password and no key.
pub fn sign_in(signing: &Signing) -> Result<(), String> {
    let mut command = program::honk(&find()?);
    command.args(["auth", "login", "--brief"]);
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|error| format!("Cannot start Google's program gcloud: {error}."))?;
    let errors = child.stderr.take();
    *signing.lock() = Some(child);
    let mut text = String::new();
    if let Some(errors) = errors {
        let _ = errors.take(MOST_TEXT).read_to_string(&mut text);
    }
    let child = signing.lock().take();
    let end = child.ok_or("You stopped the sign-in.")?.wait();
    if end.is_ok_and(|end| end.success()) {
        return Ok(());
    }
    // The last line has the reason. The ones before it have the long address of the page.
    let reason = text.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or_default();
    Err(format!("The sign-in to Google did not work. {}", shown(reason.trim())))
}

/// A sign-in on its way. It ends with the window that wants it, because `gcloud` would wait for ever.
#[derive(Clone, Default)]
pub struct Signing(Arc<Mutex<Option<Child>>>);

impl Signing {
    fn lock(&self) -> MutexGuard<'_, Option<Child>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn stop(&self) {
        if let Some(mut child) = self.lock().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn find() -> Result<PathBuf, String> {
    look().ok_or_else(|| {
        format!(
            "This connection needs Google's program gcloud, and it is not on this computer. Install it from {INSTALL} \
             and try again."
        )
    })
}

/// A window has a shorter `PATH` than a terminal, so the usual places come after it.
fn look() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).map(PathBuf::from);
    let mut all: Vec<PathBuf> =
        std::env::var_os("PATH").iter().flat_map(std::env::split_paths).collect();
    if cfg!(windows) {
        for name in ["LOCALAPPDATA", "ProgramFiles(x86)", "ProgramFiles"] {
            all.extend(var(name).map(|dir| dir.join(r"Google\Cloud SDK\google-cloud-sdk\bin")));
        }
    } else {
        if let Some(home) = var("HOME") {
            for dir in ["google-cloud-sdk/bin", "Downloads/google-cloud-sdk/bin"] {
                all.push(home.join(dir));
            }
        }
        for dir in [
            "/opt/homebrew/bin",
            "/opt/homebrew/share/google-cloud-sdk/bin",
            "/usr/local/bin",
            "/usr/local/share/google-cloud-sdk/bin",
            "/usr/bin",
            "/usr/lib/google-cloud-sdk/bin",
            "/snap/bin",
        ] {
            all.push(dir.into());
        }
    }
    all.into_iter().map(|dir| dir.join(PROGRAM)).find(|path| path.is_absolute() && path.is_file())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    #[test]
    fn the_command_has_only_plain_words() {
        let google = Google { project: "my-shop-1".into(), zone: "us-central1-a".into() };
        assert!(google.is_possible());
        let command = google.command_of(Path::new("/a b/100%/gcloud")).unwrap();
        let sign = if cfg!(windows) { '"' } else { '\'' };
        assert_eq!(
            command,
            format!(
                "{sign}/a b/100%%/gcloud{sign} compute start-iap-tunnel %h %p --listen-on-stdin --quiet \
                 --project=my-shop-1 --zone=us-central1-a"
            )
        );
        assert!(google.command_of(Path::new("/a'b\"/gcloud")).is_err());
        assert_eq!(Help::of("Please run:\n\n  $ gcloud auth login\n"), Some(Help::SignIn));
        assert_eq!(Help::of(&format!("Install it from {INSTALL}")), Some(Help::Install));
        assert_eq!(Help::of("Connection refused"), None);
        for wrong in ["", "a b", "a;b", "$(x)", "a\nb", "a%h"] {
            assert!(!Google { project: wrong.into(), ..google.clone() }.is_possible(), "{wrong}");
            assert!(!Google { zone: wrong.into(), ..google.clone() }.is_possible(), "{wrong}");
        }
    }
}
