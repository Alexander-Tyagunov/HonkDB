//! The standard input and output without a buffer, and what is at their other ends.

use std::fs::File;
use std::io;
#[cfg(unix)]
use std::os::fd::AsFd;
#[cfg(windows)]
use std::os::windows::io::AsHandle;

/// `CREATE_NO_WINDOW`: the new program has a terminal that nobody sees.
#[cfg(windows)]
pub const NO_WINDOW: u32 = 0x0800_0000;
/// `DETACHED_PROCESS`: the new program has no terminal, and knows that.
#[cfg(windows)]
pub const NO_TERMINAL: u32 = 0x0000_0008;

/// A buffer would keep a secret, and could take bytes that belong to the next reader.
pub fn input() -> io::Result<File> {
    #[cfg(unix)]
    return Ok(io::stdin().as_fd().try_clone_to_owned()?.into());
    #[cfg(windows)]
    return Ok(io::stdin().as_handle().try_clone_to_owned()?.into());
}

pub fn output() -> io::Result<File> {
    #[cfg(unix)]
    return Ok(io::stdout().as_fd().try_clone_to_owned()?.into());
    #[cfg(windows)]
    return Ok(io::stdout().as_handle().try_clone_to_owned()?.into());
}

/// Whether another program has the other ends of the input and the output.
pub fn has_program() -> bool {
    is_pipe(input()) && is_pipe(output())
}

#[cfg(unix)]
fn is_pipe(file: io::Result<File>) -> bool {
    use rustix::fs::{FileType, fstat};
    let data = file.and_then(|file| Ok(fstat(file)?));
    data.is_ok_and(|data| FileType::from_raw_mode(data.st_mode) == FileType::Fifo)
}

/// Without `unsafe`, Windows does not say what a handle is, only that it is no terminal. `File::metadata` does
/// not help: Microsoft permits it only for files, and Windows can call a pipe a usual file, but Wine gives an
/// error. The harm of a mistake: an error that comes later, or a person who sends the input and the output to
/// files by hand gets the own secrets in a file.
#[cfg(windows)]
fn is_pipe(file: io::Result<File>) -> bool {
    use io::IsTerminal;
    file.is_ok_and(|file| !file.is_terminal())
}

/// Whether a person can answer a question, also when the input belongs to another program.
#[cfg(windows)]
pub fn has_terminal() -> bool {
    File::open("CONIN$").is_ok()
}

/// For a start of `honk` itself. Without this, Windows opens a window for it when we have no terminal.
#[cfg(windows)]
pub fn stay_quiet(command: &mut tokio::process::Command) {
    if !has_terminal() {
        command.creation_flags(NO_TERMINAL);
    }
}
