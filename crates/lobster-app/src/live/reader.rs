//! The port for the live views of a file on this computer: `lobster views serve`.
//!
//! It runs only while the person wants it. Only programs of this computer reach it, and it ends when
//! its input closes, so also after a crash of this app.

use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};

use serde_json::Value as Json;

/// The answer is one short line. More comes from another program.
const LONGEST_ANSWER: u64 = 64 * 1024;

pub struct Reader {
    child: Child,
    /// The start of all links.
    pub address: String,
}

impl Reader {
    /// Starts the program for the pages in `folder`. Not for the thread of the window.
    pub fn start(lobster: &Path, folder: &Path) -> Result<Self, String> {
        let mut child = Command::new(lobster)
            .args(["views", "serve", "--app", "--from"])
            // A relative path can start with a hyphen.
            .arg(std::path::absolute(folder).map_err(|error| error.to_string())?)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // Only the log goes there.
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| {
                format!("Cannot start {}: {error}. Install LobsterDB again.", lobster.display())
            })?;
        let output = child.stdout.take();
        // From here on, the program ends together with this value.
        let mut reader = Self { child, address: String::new() };
        let mut line = String::new();
        if let Some(output) = output {
            let _ = BufReader::new(output.take(LONGEST_ANSWER)).read_line(&mut line);
        }
        let answer: Json = serde_json::from_str(&line).unwrap_or_default();
        if let Some(address) = answer["address"].as_str() {
            reader.address = format!("http://{address}");
            return Ok(reader);
        }
        let error = answer["error"].as_str().unwrap_or("the program gave no answer");
        Err(format!("The live views cannot be shown: {error}."))
    }

    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        // It writes nothing, so it can end at any moment.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
