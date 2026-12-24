//! The limits that the system sets for a process that reads or writes a file.

use std::io;

use lobster_import::{Error, Result};

use super::files::{MOST_EXPORT, Work};

/// The seconds of a processor. The web server has its own clock too.
const CPU_TIME: u64 = 60;
/// The memory that a file process can take.
pub const MEMORY: u64 = 4 << 30;

/// Sets the limits. The system stops this process at these limits.
#[cfg(unix)]
pub fn limit(work: Work) -> Result<()> {
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};

    let mut limits = vec![(Resource::Core, 0), (Resource::Cpu, CPU_TIME)];
    match work {
        // It writes no file and starts no process, whatever is in the uploaded file.
        Work::Read => limits.extend([(Resource::Fsize, 0), (Resource::Nproc, 0)]),
        Work::Write => limits.push((Resource::Fsize, MOST_EXPORT)),
    }
    limits.push((Resource::As, used_addresses()? + MEMORY));
    for (resource, most) in limits {
        let most = Some(getrlimit(resource).maximum.map_or(most, |now| now.min(most)));
        setrlimit(resource, Rlimit { current: most, maximum: most }).map_err(io::Error::from)?;
    }
    Ok(())
}

/// The addresses that this process has already, rounded up to 1 MiB. macOS maps hundreds of GiB into
/// each process, and it refuses a limit below them. So the smallest limit that it takes is the size.
#[cfg(target_vendor = "apple")]
fn used_addresses() -> Result<u64> {
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};

    let maximum = getrlimit(Resource::As).maximum;
    let try_limit =
        |most: u64| setrlimit(Resource::As, Rlimit { current: Some(most), maximum }).is_ok();
    let (mut low, mut high) = (0, maximum.unwrap_or(1 << 44).min(1 << 44));
    if !try_limit(high) {
        return Err(Error::Content("the system refuses a limit for the memory".into()));
    }
    while high - low > 1 << 20 {
        let middle = low + (high - low) / 2;
        if try_limit(middle) {
            high = middle;
        } else {
            low = middle;
        }
    }
    Ok(high)
}

/// Linux counts only what the process uses, which is small at the start.
#[cfg(all(unix, not(target_vendor = "apple")))]
fn used_addresses() -> Result<u64> {
    Ok(0)
}

#[cfg(not(unix))]
pub fn limit(_: Work) -> Result<()> {
    Err(Error::Content("this works only on macOS and Linux".into()))
}
