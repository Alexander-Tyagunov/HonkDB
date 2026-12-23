//! What the computer or the container gives: memory, and the kind and the free space of the disk.

use std::path::Path;

use anyhow::Result;

const DEFAULT_MEMORY: u64 = 1 << 30;

/// The memory limit of the container, or 1 GiB. A computer without a limit runs other programs too.
pub fn memory() -> u64 {
    let files = ["/sys/fs/cgroup/memory.max", "/sys/fs/cgroup/memory/memory.limit_in_bytes"];
    let limit =
        files.iter().find_map(|file| std::fs::read_to_string(file).ok()?.trim().parse().ok());
    // Without a limit, the older file has a number near 2^63.
    limit.filter(|bytes| *bytes < 1 << 50).unwrap_or(DEFAULT_MEMORY).max(256 << 20)
}

/// The bytes that this user can still write to the disk of `path`.
#[cfg(unix)]
pub fn free_space(path: &Path) -> Option<u64> {
    let disk = rustix::fs::statvfs(path).ok()?;
    disk.f_bavail.checked_mul(disk.f_frsize)
}

#[cfg(not(unix))]
pub fn free_space(_: &Path) -> Option<u64> {
    None
}

/// Names the file system when it is a network disk or goes through another program.
#[cfg(target_os = "linux")]
pub fn network_disk(path: &Path) -> Result<Option<&'static str>> {
    // The numbers are in linux/magic.h, and in the sources of SMB, CephFS and virtiofs.
    let kind = rustix::fs::statfs(path)?.f_type as u32;
    Ok(match kind {
        0x6969 => Some("NFS"),
        0x517B | 0xFF53_4D42 | 0xFE53_4D42 => Some("SMB"),
        0x6573_5546 => Some("FUSE"),
        0x6A65_6A63 => Some("virtiofs"),
        0x0102_1997 => Some("9P"),
        0x00C3_6400 => Some("Ceph"),
        0x5346_414F | 0x6B41_4653 => Some("AFS"),
        _ => None,
    })
}

#[cfg(not(target_os = "linux"))]
#[allow(clippy::unnecessary_wraps, reason = "it can fail on Linux")]
pub fn network_disk(_: &Path) -> Result<Option<&'static str>> {
    Ok(None)
}
