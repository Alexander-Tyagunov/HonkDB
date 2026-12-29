//! The tunnel of Google Cloud to a computer without a public address, the Identity-Aware Proxy.
//!
//! Google's program `gcloud` carries the bytes for `ssh`, and has the account of the person. The app finds the program
//! and writes its command, so that nobody needs a terminal or a settings file. See
//! <https://cloud.google.com/iap/docs/using-tcp-forwarding>.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const INSTALL: &str = "https://cloud.google.com/sdk/docs/install";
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
        let program = find().ok_or_else(|| {
            format!(
                "This connection needs Google's program gcloud, and it is not on this computer. Install it from \
                 {INSTALL} and try again."
            )
        })?;
        self.command_of(&program)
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

/// A window has a shorter `PATH` than a terminal, so the usual places come after it.
fn find() -> Option<PathBuf> {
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
        for wrong in ["", "a b", "a;b", "$(x)", "a\nb", "a%h"] {
            assert!(!Google { project: wrong.into(), ..google.clone() }.is_possible(), "{wrong}");
            assert!(!Google { zone: wrong.into(), ..google.clone() }.is_possible(), "{wrong}");
        }
    }
}
