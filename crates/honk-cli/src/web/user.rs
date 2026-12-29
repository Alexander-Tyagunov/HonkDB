//! The user that runs the web app or the program for frames.

use anyhow::{Context, Result, bail};

use super::limits::Stop;

/// The number of root on macOS and Linux.
const ROOT: u32 = 0;

/// What the system tells about this process.
#[derive(Debug, PartialEq, Eq)]
pub struct Process {
    /// Each user that this process is, or can become without a password.
    pub users: Vec<u32>,
    /// It has at least one capability of Linux.
    pub has_rights: bool,
}

/// Refuses root. `honk web`, `honk web-account` and `honk frames` ask this before they open
/// anything.
///
/// The files of an account and of a frame belong to the user who makes them, and the programs read only
/// their own.
pub fn check_start() -> Result<()> {
    let process =
        this_process().context("The system does not tell which user runs this command.")?;
    check_users(&process.users)
}

/// Refuses a process that is root, or that can become root.
pub fn check_users(users: &[u32]) -> Result<()> {
    if users.contains(&ROOT) {
        bail!("Don't run this command as root. Start it as a normal user.");
    }
    Ok(())
}

/// Refuses a file process that the system does not hold to its limits.
pub fn check_process() -> Result<(), Stop> {
    check_process_of(this_process())
}

/// `process` is `None` when the system does not tell its users and rights.
///
/// Linux does not apply the limit for new processes to a process with one of two capabilities. A file
/// process needs none at all, so each one is a reason to stop.
pub fn check_process_of(process: Option<Process>) -> Result<(), Stop> {
    match process {
        None => Err(Stop::UnknownRights),
        Some(process) if process.users.contains(&ROOT) => Err(Stop::Root),
        Some(process) if process.has_rights => Err(Stop::Rights),
        Some(_) => Ok(()),
    }
}

#[cfg(target_os = "linux")]
fn this_process() -> Option<Process> {
    read_status(&std::fs::read_to_string("/proc/self/status").ok()?)
}

/// Reads the text of `/proc/self/status`. The users are the real, the effective and the saved one, and
/// the one for files. A right that is only permitted counts too, because the process can turn it on.
#[cfg(any(target_os = "linux", all(test, unix)))]
pub fn read_status(status: &str) -> Option<Process> {
    let line =
        |name: &str| status.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(':'));
    let users: Vec<u32> =
        line("Uid")?.split_whitespace().map(|user| user.parse().ok()).collect::<Option<_>>()?;
    if users.len() != 4 {
        return None;
    }
    let mut has_rights = false;
    for name in ["CapEff", "CapPrm", "CapAmb"] {
        has_rights |= u64::from_str_radix(line(name)?.trim(), 16).ok()? != 0;
    }
    Some(Process { users, has_rights })
}

/// macOS has no capabilities. The saved user needs no look of its own: the start of a program makes it
/// the same as the effective one, and this program never changes its user.
#[cfg(all(unix, not(target_os = "linux")))]
fn this_process() -> Option<Process> {
    let users = vec![rustix::process::getuid().as_raw(), rustix::process::geteuid().as_raw()];
    Some(Process { users, has_rights: false })
}

/// Windows has no such user. An administrator has the usual rights until the person agrees to more.
#[cfg(not(unix))]
fn this_process() -> Option<Process> {
    Some(Process { users: Vec::new(), has_rights: false })
}
