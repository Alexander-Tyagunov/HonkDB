//! What the computer or the container gives: memory, and the kind and the free space of the disk.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::Result;
use lobster_core::{Database, Error, StoreError};

const DEFAULT_MEMORY: u64 = 1 << 30;

/// The memory that the server can use: the limit of the container or service, or 1 GiB. It is at
/// most 70% of the computer, because the system and other programs need the rest.
pub fn memory() -> u64 {
    let read = |path: &Path| std::fs::read_to_string(path).ok();
    let number = |path: &Path| read(path)?.trim().parse::<u64>().ok();
    let mut limits = Vec::new();
    // A group and each of its parents can have a limit. In a container, the path is often "/".
    let groups = read(Path::new("/proc/self/cgroup")).unwrap_or_default();
    if let Some(group) = groups.lines().find_map(|line| line.strip_prefix("0::/")) {
        let root = Path::new("/sys/fs/cgroup");
        let group = root.join(group);
        let parents = group.ancestors().take_while(|path| path.starts_with(root));
        limits.extend(parents.filter_map(|path| number(&path.join("memory.max"))));
    }
    // The first version of the groups. Without a limit, it has a number near 2^63.
    limits.extend(number(Path::new("/sys/fs/cgroup/memory/memory.limit_in_bytes")));
    let limit = limits.into_iter().min().filter(|bytes| *bytes < 1 << 50);
    let computer = read(Path::new("/proc/meminfo")).and_then(|text| {
        let kib = text.strip_prefix("MemTotal:")?.split_whitespace().next()?;
        Some(kib.parse::<u64>().ok()? * 1024)
    });
    let most = computer.map_or(u64::MAX, |bytes| bytes / 10 * 7);
    limit.unwrap_or(DEFAULT_MEMORY).min(most).max(256 << 20)
}

/// Below this number of free bytes, a server accepts only changes that remove data. Those need new
/// pages too, so a disk that is completely full would stop them.
const RESERVE: u64 = 128 << 20;

/// Returns `true` when a commit failed and nobody knows what is on the disk. Such a write can be
/// there after a new start. It waits for the current commit.
pub fn is_unknown(db: &Database) -> bool {
    matches!(db.write(), Err(Error::Store(StoreError::CommitUnknown)))
}

/// Returns the text for a client when the disk had no place for its changes. After a write, ask
/// [`is_unknown`] first: the disk can also be full at the end of a commit.
pub fn full_disk(error: &Error) -> Option<&'static str> {
    match error {
        Error::Store(StoreError::Io(error))
            if matches!(error.kind(), ErrorKind::StorageFull | ErrorKind::QuotaExceeded) =>
        {
            Some("the disk is full, so nothing was saved. Send fewer changes in one request")
        }
        _ => None,
    }
}

/// The disk of the database.
#[derive(Clone)]
pub struct Disk {
    path: PathBuf,
    pub reserve: u64,
}

impl Disk {
    pub fn new(path: PathBuf) -> Self {
        // A small disk keeps 5% free.
        let reserve = size(&path).map_or(RESERVE, |bytes| RESERVE.min(bytes / 20));
        Self { path, reserve }
    }

    /// Returns the reason why there is no place for `new` bytes.
    pub fn refusal(&self, db: &Database, new: usize) -> Option<&'static str> {
        let free = free_space(&self.path)?;
        let needed = self.reserve.saturating_add(new as u64);
        // The size of the database is only known between two commits, so do not wait for it when
        // the disk has room.
        let is_full = free < needed && free.saturating_add(db.usage().free_bytes) < needed;
        is_full.then_some("the disk is almost full, so the database only accepts deletes")
    }
}

/// The bytes that this user can still write to the disk of `path`.
#[cfg(unix)]
pub fn free_space(path: &Path) -> Option<u64> {
    let disk = rustix::fs::statvfs(path).ok()?;
    disk.f_bavail.checked_mul(disk.f_frsize)
}

#[cfg(unix)]
fn size(path: &Path) -> Option<u64> {
    let disk = rustix::fs::statvfs(path).ok()?;
    disk.f_blocks.checked_mul(disk.f_frsize)
}

#[cfg(not(unix))]
pub fn free_space(_: &Path) -> Option<u64> {
    None
}

#[cfg(not(unix))]
fn size(_: &Path) -> Option<u64> {
    None
}

/// Names the file system when it is a network disk or goes through another program.
#[cfg(target_os = "linux")]
pub fn network_disk(path: &Path) -> Result<Option<&'static str>> {
    // The numbers are in linux/magic.h, and in the sources of SMB, CephFS, virtiofs and Lustre.
    let kind = rustix::fs::statfs(path)?.f_type as u32;
    Ok(match kind {
        0x6969 => Some("NFS"),
        0x517B | 0xFF53_4D42 | 0xFE53_4D42 => Some("SMB"),
        0x6573_5546 => Some("FUSE"),
        0x6A65_6A63 => Some("virtiofs"),
        0x0102_1997 => Some("9P"),
        0x00C3_6400 => Some("Ceph"),
        0x5346_414F | 0x6B41_4653 => Some("AFS"),
        0x0BD0_0BD0 => Some("Lustre"),
        0x7461_636F => Some("OCFS2"),
        _ => None,
    })
}

#[cfg(not(target_os = "linux"))]
#[allow(clippy::unnecessary_wraps, reason = "it can fail on Linux")]
pub fn network_disk(_: &Path) -> Result<Option<&'static str>> {
    Ok(None)
}
