//! The user that runs the web app.

use anyhow::{Result, bail};

use super::limits::Stop;

/// The number of root on macOS and Linux.
const ROOT: u32 = 0;

/// Refuses root. `lobster web` and `lobster web-account` ask this before they open anything.
///
/// The files of an account belong to the user who makes them, and `lobster web` reads only its own.
pub fn check_start() -> Result<()> {
    check_users(users())
}

/// The real and the effective user. Each of them gives a process its rights.
pub fn check_users(users: [u32; 2]) -> Result<()> {
    if users.contains(&ROOT) {
        bail!("Don't run the web app as root. Start it as a normal user.");
    }
    Ok(())
}

/// Refuses a file process that the system does not hold to its limits.
pub fn check_process() -> Result<(), Stop> {
    check_process_of(users(), can_pass_limits())
}

/// `can_pass_limits` is `None` when the system does not tell the rights.
pub fn check_process_of(users: [u32; 2], can_pass_limits: Option<bool>) -> Result<(), Stop> {
    if users.contains(&ROOT) {
        return Err(Stop::Root);
    }
    match can_pass_limits {
        Some(false) => Ok(()),
        Some(true) => Err(Stop::Rights),
        None => Err(Stop::UnknownRights),
    }
}

#[cfg(unix)]
fn users() -> [u32; 2] {
    [rustix::process::getuid().as_raw(), rustix::process::geteuid().as_raw()]
}

/// The web app does not start on other systems, see [`super::check_listen`].
#[cfg(not(unix))]
fn users() -> [u32; 2] {
    [u32::MAX; 2]
}

/// Linux does not apply the limit for new processes to a process with one of these two rights. A right
/// that is only permitted counts too, because the process can turn it on.
#[cfg(target_os = "linux")]
fn can_pass_limits() -> Option<bool> {
    use rustix::thread::{CapabilitySet, capabilities};

    let rights = capabilities(None).ok()?;
    let strong = CapabilitySet::SYS_RESOURCE | CapabilitySet::SYS_ADMIN;
    Some((rights.effective | rights.permitted).intersects(strong))
}

/// Only root has such rights on macOS.
#[cfg(not(target_os = "linux"))]
fn can_pass_limits() -> Option<bool> {
    Some(false)
}
