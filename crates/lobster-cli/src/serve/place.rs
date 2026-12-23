//! What the computer or the container gives: memory, and the kind and the free space of the disk.

use std::path::Path;

use anyhow::Result;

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
