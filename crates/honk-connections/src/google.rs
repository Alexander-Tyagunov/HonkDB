//! The tunnel of Google Cloud to a computer without a public address, the Identity-Aware Proxy.
//!
//! Google's program `gcloud` carries the bytes for `ssh`, and has the account of the person. The app finds the program
//! and writes its command, so that nobody needs a terminal or a settings file. See
//! <https://cloud.google.com/iap/docs/using-tcp-forwarding>.

mod machines;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use serde::{Deserialize, Serialize};

use crate::program;
use crate::text::shown;
pub use machines::{Machine, accept_key, account, servers};

/// The page with Google's installers.
pub const INSTALL: &str = "https://cloud.google.com/sdk/docs/install";
/// `gcloud` then sends no report about its use, and does not look for a newer version of itself.
pub(crate) const QUICK: [(&str, &str); 2] = [
    ("CLOUDSDK_CORE_DISABLE_USAGE_REPORTING", "true"),
    ("CLOUDSDK_COMPONENT_MANAGER_DISABLE_UPDATE_CHECK", "true"),
];
const MOST_TEXT: u64 = 4 << 20;
const PROGRAM: &str = if cfg!(windows) { "gcloud.cmd" } else { "gcloud" };

/// Where a computer is in Google Cloud. Its name there is the host of `ssh`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Google {
    /// The ID of the project.
    pub project: String,
    /// The zone of the computer.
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
    /// `gcloud` is not on this computer.
    Install,
    /// `gcloud` has no account that works.
    SignIn,
}

impl Help {
    /// `gcloud` names the command for a sign-in when it has no account, or when the account needs a new sign-in.
    pub fn of(error: &str) -> Option<Self> {
        if error.contains(MISSING) {
            return Some(Self::Install);
        }
        let texts = [SIGNED_OUT, "gcloud auth login", "Reauthentication", "active account"];
        texts.iter().any(|text| error.contains(text)).then_some(Self::SignIn)
    }
}

/// A program that does not start names the page of the installers too, so only these words count.
const MISSING: &str = "Google's program gcloud, and it is not on this computer.";
const SIGNED_OUT: &str = "You are not signed in to Google, or the sign-in ended.";

/// An error for a person who has no terminal. `gcloud` names a command where a button is better.
pub fn plain(error: String) -> String {
    if Help::of(&error) == Some(Help::SignIn) { SIGNED_OUT.into() } else { error }
}

/// What a person can do about an error of `gcloud`.
pub fn advice(text: &str) -> Option<&'static str> {
    let has = |parts: &[&str]| parts.iter().any(|part| text.contains(part));
    if has(&["failed to load", "Python"]) {
        return Some(
            "Google's program gcloud is on this computer, but it does not start. The details say why. Often a newer Python \
             helps, or a new installation of gcloud.",
        );
    }
    if has(&[
        "not enabled",
        "has not been used in project",
        "SERVICE_DISABLED",
        "accessNotConfigured",
    ]) {
        return Some(
            "A service of Google that this connection needs is off in the project. In the Google Cloud console, turn on the \
             Compute Engine API and the Cloud Identity-Aware Proxy API. Then try again.",
        );
    }
    if has(&["PERMISSION_DENIED", "Required '", "not authorized", "does not have permission"]) {
        return Some(
            "Your Google account may not use this server. Use another account, or ask the person who manages the project \
             for access.",
        );
    }
    has(&["was not found", "NOT_FOUND"]).then_some(
        "Google does not find this server in the project and the zone. Select the server again.",
    )
}

/// Starts the sign-in of Google in the browser, and waits for its end. The app sees no password and no key.
pub fn sign_in(signing: &Signing) -> Result<(), String> {
    let mut command = program::hidden(&find()?);
    command.args(["auth", "login", "--brief"]);
    let (is_good, _, text) = signing.run(command)?;
    if is_good {
        return Ok(());
    }
    // The last line has the reason. The ones before it have the long address of the page.
    let reason = text.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or_default();
    Err(format!("The sign-in to Google did not work. {}", shown(reason.trim())))
}

/// A program of Google on its way. It ends with the window that wants it, because a sign-in would wait for ever.
#[derive(Clone, Default)]
pub struct Signing(Arc<Mutex<Option<Child>>>);

impl Signing {
    fn lock(&self) -> MutexGuard<'_, Option<Child>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs the program to its end. Returns whether it was good, its output and its errors.
    fn run(&self, mut command: Command) -> Result<(bool, String, String), String> {
        command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|error| format!("Cannot start Google's program gcloud: {error}."))?;
        let (output, errors) = (child.stdout.take(), child.stderr.take());
        *self.lock() = Some(child);
        // A program that fills one of the two waits until somebody reads it.
        let errors = thread::spawn(move || text_of(errors));
        let output = text_of(output);
        let errors = errors.join().unwrap_or_default();
        let child = self.lock().take();
        let end = child.ok_or("You stopped it.")?.wait();
        Ok((end.is_ok_and(|end| end.success()), output, errors))
    }

    /// Ends the program.
    pub fn stop(&self) {
        if let Some(mut child) = self.lock().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// The start of a long text. The rest goes away, so that the program can end.
fn text_of(source: Option<impl Read>) -> String {
    let Some(mut source) = source else { return String::new() };
    let mut bytes = Vec::new();
    let _ = source.by_ref().take(MOST_TEXT).read_to_end(&mut bytes);
    let _ = std::io::copy(&mut source, &mut std::io::sink());
    String::from_utf8_lossy(&bytes).into_owned()
}

fn find() -> Result<PathBuf, String> {
    look().ok_or_else(find_error)
}

fn find_error() -> String {
    format!("This connection needs {MISSING} Install it from {INSTALL} and try again.")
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
        assert_eq!(Help::of(&find_error()), Some(Help::Install));
        // The text of a program that is there, with a Python that is too old.
        let old = format!(
            "ERROR: gcloud failed to load. You are running gcloud with Python 3.9, which is no longer supported by \
             gcloud. Install a compatible version, or see {INSTALL}"
        );
        assert_eq!(Help::of(&old), None);
        assert!(advice(&old).is_some_and(|advice| advice.contains("does not start")));
        assert_eq!(Help::of("Connection refused"), None);
        for (text, part) in [
            ("ERROR: (gcloud) the API is not enabled", "turn on the Compute Engine API"),
            ("Required 'compute.instances.get' permission", "may not use this server"),
            ("The resource 'instances/x' was not found", "Select the server again"),
        ] {
            assert!(advice(text).is_some_and(|advice| advice.contains(part)), "{text}");
        }
        assert_eq!(advice("Connection refused"), None);
        for wrong in ["", "a b", "a;b", "$(x)", "a\nb", "a%h"] {
            assert!(!Google { project: wrong.into(), ..google.clone() }.is_possible(), "{wrong}");
            assert!(!Google { zone: wrong.into(), ..google.clone() }.is_possible(), "{wrong}");
        }
    }
}
