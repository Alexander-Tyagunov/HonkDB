//! The limits that the system sets for a process that reads or writes a file.

#[cfg(unix)]
use rustix::process::{Resource, Rlimit};

use super::files::Work;

/// The seconds of a processor. The web server has its own clock too.
#[cfg(unix)]
const CPU_TIME: u64 = 60;
/// At [`CPU_TIME`], the system sends `SIGXCPU`, which tells the web server the reason of the end. When
/// both limits are the same, Linux sends `SIGKILL`, which has many reasons.
#[cfg(unix)]
const CPU_REST: u64 = 2;
/// The memory that a file process can take.
pub const MEMORY: u64 = 4 << 30;

/// Why a file process ends before it reads the first byte. The file is not the reason.
///
/// The process ends with the number as its code. The web server has the text for its log, so no text of
/// the process comes into the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Stop {
    Root = 70,
    Rights,
    UnknownRights,
    Refused,
    Different,
    Ignored,
}

impl Stop {
    pub const ALL: [Self; 6] = [
        Self::Root,
        Self::Rights,
        Self::UnknownRights,
        Self::Refused,
        Self::Different,
        Self::Ignored,
    ];

    pub fn code(self) -> u8 {
        self as u8
    }

    /// The reason of a process that ended with this code.
    pub fn of(code: Option<i32>) -> Option<Self> {
        Self::ALL.into_iter().find(|stop| code == Some(stop.code().into()))
    }

    pub fn reason(self) -> &'static str {
        match self {
            Self::Root => "its user is root",
            Self::Rights => "it has a capability of Linux",
            Self::UnknownRights => "the system does not tell its rights",
            Self::Refused => "the system refuses one of its limits",
            Self::Different => "the system changed one of its limits",
            Self::Ignored => "the system does not follow the limit for the memory",
        }
    }
}

/// Sets the limits. The system stops this process at these limits.
///
/// With an error, the process must not touch the file.
#[cfg(unix)]
pub fn limit(work: Work) -> Result<(), Stop> {
    use rustix::process::{getrlimit, setrlimit};

    limit_with(work, &System { set: &setrlimit, get: &getrlimit })
}

/// What sets and reads one limit. A test can give one that fails or does nothing.
#[cfg(unix)]
pub struct System<'s> {
    pub set: &'s dyn Fn(Resource, Rlimit) -> rustix::io::Result<()>,
    pub get: &'s dyn Fn(Resource) -> Rlimit,
}

#[cfg(unix)]
pub fn limit_with(work: Work, system: &System<'_>) -> Result<(), Stop> {
    // It starts no process, whatever is in the file. This stops only copies of this process: it can
    // still become another program, which keeps these limits.
    let mut limits = vec![(Resource::Core, 0), (Resource::Cpu, CPU_TIME), (Resource::Nproc, 0)];
    limits.push(match work {
        Work::Read => (Resource::Fsize, 0),
        Work::Write => (Resource::Fsize, super::files::MOST_EXPORT),
    });
    limits.push((Resource::As, used_addresses(system)? + MEMORY));
    for (resource, most) in limits {
        let rest = if matches!(resource, Resource::Cpu) { CPU_REST } else { 0 };
        let now = (system.get)(resource).maximum;
        let [current, maximum] =
            [most, most + rest].map(|most| Some(now.map_or(most, |now| now.min(most))));
        let limit = Rlimit { current, maximum };
        (system.set)(resource, limit).map_err(|_| Stop::Refused)?;
        // A system can round a limit or keep the old one, and report no error.
        if (system.get)(resource) != limit {
            return Err(Stop::Different);
        }
    }
    check_memory()
}

/// A system can accept a limit and not follow it. This asks for addresses, and uses no memory.
fn check_memory() -> Result<(), Stop> {
    let too_much = usize::try_from(MEMORY + (1 << 30)).unwrap_or(usize::MAX);
    let mut memory = Vec::<u8>::new();
    if std::hint::black_box(&mut memory).try_reserve_exact(too_much).is_ok() {
        return Err(Stop::Ignored);
    }
    Ok(())
}

/// The addresses that this process has already, rounded up to 1 MiB. macOS maps hundreds of GiB into
/// each process, and it refuses a limit below them. So the smallest limit that it takes is the size.
#[cfg(target_vendor = "apple")]
fn used_addresses(system: &System<'_>) -> Result<u64, Stop> {
    let maximum = (system.get)(Resource::As).maximum;
    let try_limit =
        |most: u64| (system.set)(Resource::As, Rlimit { current: Some(most), maximum }).is_ok();
    let (mut low, mut high) = (0, maximum.unwrap_or(1 << 44).min(1 << 44));
    if !try_limit(high) {
        return Err(Stop::Refused);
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
fn used_addresses(_: &System<'_>) -> Result<u64, Stop> {
    Ok(0)
}

/// The memory of this program. Only [`limit`] sets a limit, so all other commands have none.
///
/// Windows has limits for a process too, but only with `unsafe`. This one counts each byte that the
/// program takes and gives back. `limit` runs before a second thread starts. With one thread, the
/// program never has more than the limit: each request takes its bytes from the rest first, and a
/// request that is larger than the rest fails.
#[cfg(windows)]
#[global_allocator]
static ALLOCATOR: cap::Cap<std::alloc::System> = cap::Cap::new(std::alloc::System, usize::MAX);

/// Sets the limit for the memory. The web server ends the process after its time, and the process
/// checks the size of its own file.
///
/// With an error, the process must not touch the file.
#[cfg(windows)]
pub fn limit(_: Work) -> Result<(), Stop> {
    let most = usize::try_from(MEMORY).map_err(|_| Stop::Refused)?;
    ALLOCATOR.set_limit(most).map_err(|()| Stop::Refused)?;
    if ALLOCATOR.limit() != most {
        return Err(Stop::Different);
    }
    check_memory()
}
