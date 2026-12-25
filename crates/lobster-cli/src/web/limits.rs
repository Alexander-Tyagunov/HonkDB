//! The limits that the system sets for a process that reads or writes a file.

use std::io;

use lobster_import::{Error, Result};

use super::files::{MOST_EXPORT, Work};

/// The seconds of a processor. The web server has its own clock too.
const CPU_TIME: u64 = 60;
/// At [`CPU_TIME`], the system sends `SIGXCPU`, which tells the web server the reason of the end. When
/// both limits are the same, Linux sends `SIGKILL`, which has many reasons.
const CPU_REST: u64 = 2;
/// The memory that a file process can take.
pub const MEMORY: u64 = 4 << 30;

/// Sets the limits. The system stops this process at these limits.
///
/// With an error, the process must not touch the file.
#[cfg(unix)]
pub fn limit(work: Work) -> Result<()> {
    limit_with(work, &rustix::process::setrlimit)
}

/// What sets one limit. A test can give one that fails or does nothing.
#[cfg(unix)]
pub type Set<'s> =
    &'s dyn Fn(rustix::process::Resource, rustix::process::Rlimit) -> rustix::io::Result<()>;

#[cfg(unix)]
pub fn limit_with(work: Work, set: Set<'_>) -> Result<()> {
    use rustix::process::{Resource, Rlimit, getrlimit};

    // It starts no process, whatever is in the file. This stops only copies of this process: it can
    // still become another program, which keeps these limits.
    let mut limits = vec![(Resource::Core, 0), (Resource::Cpu, CPU_TIME), (Resource::Nproc, 0)];
    limits.push(match work {
        Work::Read => (Resource::Fsize, 0),
        Work::Write => (Resource::Fsize, MOST_EXPORT),
    });
    limits.push((Resource::As, used_addresses(set)? + MEMORY));
    for (resource, most) in limits {
        let rest = if matches!(resource, Resource::Cpu) { CPU_REST } else { 0 };
        let now = getrlimit(resource).maximum;
        let [current, maximum] =
            [most, most + rest].map(|most| Some(now.map_or(most, |now| now.min(most))));
        set(resource, Rlimit { current, maximum }).map_err(io::Error::from)?;
    }
    // A system can accept a limit and not follow it. This asks for addresses, and uses no memory.
    let too_much = usize::try_from(MEMORY + (1 << 30)).unwrap_or(usize::MAX);
    let mut memory = Vec::<u8>::new();
    if std::hint::black_box(&mut memory).try_reserve_exact(too_much).is_ok() {
        return Err(Error::Content("the system does not follow the limit for the memory".into()));
    }
    Ok(())
}

/// The addresses that this process has already, rounded up to 1 MiB. macOS maps hundreds of GiB into
/// each process, and it refuses a limit below them. So the smallest limit that it takes is the size.
#[cfg(target_vendor = "apple")]
fn used_addresses(set: Set<'_>) -> Result<u64> {
    use rustix::process::{Resource, Rlimit, getrlimit};

    let maximum = getrlimit(Resource::As).maximum;
    let try_limit = |most: u64| set(Resource::As, Rlimit { current: Some(most), maximum }).is_ok();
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
fn used_addresses(_: Set<'_>) -> Result<u64> {
    Ok(0)
}

#[cfg(not(unix))]
pub fn limit(_: Work) -> Result<()> {
    Err(Error::Content("this works only on macOS and Linux".into()))
}
