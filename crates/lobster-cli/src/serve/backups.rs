//! The directory of `--backup-dir`, and who can read the copies in it.

use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Result, bail};

/// Where the server writes its backups.
pub struct Backups {
    dir: PathBuf,
    /// Another user takes the copies away, and reads them through the group of the directory.
    for_group: bool,
}

impl Backups {
    /// `for_group` needs a directory whose group goes to each new file, and that others cannot open.
    pub fn new(dir: PathBuf, for_group: bool) -> Result<Self> {
        let Ok(data) = fs::metadata(&dir) else { bail!("{} is not a directory", dir.display()) };
        if !data.is_dir() {
            bail!("{} is not a directory", dir.display());
        }
        #[cfg(unix)]
        if for_group
            && std::os::unix::fs::PermissionsExt::mode(&data.permissions()) & 0o2007 != 0o2000
        {
            bail!(
                "--backup-group-read needs a directory that others cannot open and that gives its \
                 group to new files: chmod 2770 {}",
                dir.display()
            );
        }
        Ok(Self { dir, for_group })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Runs on a complete copy before it gets its name.
    pub fn finish(&self, copy: &Path) -> io::Result<()> {
        #[cfg(unix)]
        if self.for_group {
            use rustix::fs::{Mode, OFlags};
            // The other user can write in the directory too, so a link there must not lead to another file.
            let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
            let file = rustix::fs::open(copy, flags, Mode::empty())?;
            rustix::fs::fchmod(&file, Mode::from_raw_mode(0o640))?;
        }
        #[cfg(not(unix))]
        let _ = copy;
        Ok(())
    }

    /// Keeps the time of a backup for the next start, when another user takes the copies away. Without
    /// it, the metric has no time until the next backup, and an alarm can stay quiet.
    pub fn remember(&self, db: &str) {
        if self.for_group {
            let file = self.dir.join(note(db));
            // A new file has the time of now, and is never one that a link names. The backup is good
            // without it.
            let _ = fs::remove_file(&file);
            let _ = OpenOptions::new().write(true).create_new(true).open(file);
        }
    }

    /// The time of the newest backup of the database with this name.
    pub fn newest(&self, db: &str) -> Option<SystemTime> {
        let start = format!("{db}-");
        let files = fs::read_dir(&self.dir).ok()?.filter_map(Result::ok);
        let ours = files.filter(|file| {
            let name = file.file_name();
            let name = name.to_string_lossy();
            // A backup that is not complete has another end.
            name.starts_with(&start) && name.ends_with(".lobster")
                || self.for_group && name == note(db)
        });
        ours.filter_map(|file| file.metadata().ok()?.modified().ok()).max()
    }
}

fn note(db: &str) -> String {
    format!("{db}.last-backup")
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::*;
    use crate::test_dir::TestDir;

    #[test]
    fn only_the_group_of_a_closed_directory_reads_a_copy() {
        let dir = TestDir::new("backup-group");
        let set = |mode| fs::set_permissions(&*dir, fs::Permissions::from_mode(mode)).unwrap();
        for wrong in [0o770, 0o2771, 0o2774, 0o2777] {
            set(wrong);
            assert!(Backups::new(dir.to_path_buf(), true).is_err(), "{wrong:o}");
            assert!(Backups::new(dir.to_path_buf(), false).is_ok());
        }
        set(0o2770);
        let backups = Backups::new(dir.to_path_buf(), true).unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let [copy, other, link] = ["copy", "other", "link"].map(|name| dir.join(name));
        for file in [&copy, &other] {
            fs::write(file, "").unwrap();
            fs::set_permissions(file, fs::Permissions::from_mode(0o600)).unwrap();
        }
        backups.finish(&copy).unwrap();
        assert_eq!(mode(&copy), 0o640);
        symlink(&other, &link).unwrap();
        assert!(backups.finish(&link).is_err());
        assert_eq!(mode(&other), 0o600);

        // The other user took the copy away, and the time is still known. A link does not lead away.
        assert!(backups.newest("main").is_none());
        fs::write(&other, "text").unwrap();
        symlink(&other, dir.join("main.last-backup")).unwrap();
        backups.remember("main");
        assert_eq!(fs::read(&other).unwrap(), b"text");
        assert!(backups.newest("main").is_some() && backups.newest("shop").is_none());
    }
}
