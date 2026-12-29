//! The start of `honk`, the program beside this app.

use std::path::Path;
use std::process::Command;

/// `DETACHED_PROCESS`: Windows opens no window for it, and it knows that nobody can answer a question.
#[cfg(windows)]
const NO_TERMINAL: u32 = 0x0000_0008;

/// `path` is a full path. The app starts Google's program in the same way.
pub fn honk(path: &Path) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut command = Command::new(path);
        command.creation_flags(NO_TERMINAL);
        command
    }
    #[cfg(not(windows))]
    Command::new(path)
}
