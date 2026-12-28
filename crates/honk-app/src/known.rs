//! The list of the databases that the app knows, so that it can show them again after its next start.
//!
//! The file has only their places. A password, a token or the path of a file with one is never in it.

use std::fs::{self, OpenOptions, TryLockError};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::cloud::Place;
use crate::connect::is_address;

const MOST_BYTES: u64 = 1 << 20;
const MOST: usize = 500;
const LOCK_TIME: Duration = Duration::from_secs(2);

/// Where a database is.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Known {
    File(PathBuf),
    Cloud(Place),
}

impl Known {
    /// A file under another path, for example through a link, is the same one.
    pub fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::File(a), Self::File(b)) => a == b || real(a) == real(b),
            (Self::Cloud(a), Self::Cloud(b)) => {
                a.host == b.host && a.port == b.port && a.login == b.login
            }
            _ => false,
        }
    }
}

/// The path without links. A file that is not there keeps its path.
fn real(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_owned())
}

/// The file with the list. Without a path, the app keeps no list.
#[derive(Default)]
pub struct List(Option<PathBuf>);

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Content {
    databases: Vec<Known>,
}

impl List {
    /// The list of this person.
    pub fn of_user() -> Self {
        let var =
            |name| std::env::var_os(name).map(PathBuf::from).filter(|path| path.is_absolute());
        let folder = if cfg!(target_os = "macos") {
            var("HOME").map(|home| home.join("Library/Application Support"))
        } else if cfg!(windows) {
            var("APPDATA")
        } else {
            var("XDG_CONFIG_HOME").or_else(|| Some(var("HOME")?.join(".config")))
        };
        Self(folder.map(|folder| folder.join("HonkDB").join("databases.json")))
    }

    #[cfg(test)]
    pub fn at(path: PathBuf) -> Self {
        Self(Some(path))
    }

    pub fn read(&self) -> Result<Vec<Known>, String> {
        let Some(path) = &self.0 else { return Ok(Vec::new()) };
        read(path).map(|content| content.databases).map_err(|error| {
            format!(
                "The app cannot read its list of databases: {error}. The databases are not \
                 damaged. Delete {} to start a new list.",
                path.display()
            )
        })
    }

    pub fn add(&self, known: &Known) -> Result<(), String> {
        self.change(|all| match all.iter_mut().find(|one| one.is_same(known)) {
            Some(one) => *one = known.clone(),
            None => all.push(known.clone()),
        })
    }

    pub fn remove(&self, known: &Known) -> Result<(), String> {
        self.change(|all| all.retain(|one| !one.is_same(known)))
    }

    /// Reads the file again first, because another window of the app can have changed it.
    fn change(&self, change: impl FnOnce(&mut Vec<Known>)) -> Result<(), String> {
        let Some(path) = &self.0 else { return Ok(()) };
        // From the read to the rename, no other window can change the list. So each change starts from the
        // result of the one before, and none gets lost.
        let _lock = lock(path)
            .map_err(|error| format!("The app cannot change its list of databases: {error}."))?;
        let mut databases = self.read()?;
        change(&mut databases);
        if databases.len() > MOST {
            return Err(format!("The list of databases is full: it has room for {MOST}."));
        }
        write(path, &Content { databases })
            .map_err(|error| format!("The app cannot save its list of databases: {error}."))
    }
}

fn read(path: &Path) -> Result<Content, String> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Content::default()),
        Err(error) => return Err(error.to_string()),
    };
    let mut text = String::new();
    file.take(MOST_BYTES + 1).read_to_string(&mut text).map_err(|error| error.to_string())?;
    if text.len() as u64 > MOST_BYTES {
        return Err("it is too large".into());
    }
    let content: Content = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let is_good = |known: &Known| match known {
        Known::File(path) => path.is_absolute(),
        Known::Cloud(place) => (place.is_here() || is_address(&place.host)) && place.port > 0,
    };
    if content.databases.len() > MOST || !content.databases.iter().all(is_good) {
        return Err("it has a place that is not possible".into());
    }
    Ok(content)
}

/// Only one program at a time has this lock. The system gives it back also after a crash.
fn lock(path: &Path) -> Result<fs::File, String> {
    let open = || {
        fs::create_dir_all(path.parent().unwrap_or(path))?;
        let mut options = private();
        options.write(true).create(true).truncate(false).open(path.with_extension("lock"))
    };
    let file = open().map_err(|error| error.to_string())?;
    let end = Instant::now() + LOCK_TIME;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            // Another change needs a few milliseconds. A program that stands still must not stop the window.
            Err(TryLockError::WouldBlock) if Instant::now() < end => {
                sleep(Duration::from_millis(2));
            }
            Err(error) => return Err(error.to_string()),
        }
    }
}

/// The names of the databases are not for other people on this computer.
fn private() -> OpenOptions {
    #[cfg_attr(not(unix), expect(unused_mut, reason = "only Unix has the rights"))]
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
}

/// Writes a new file and puts it in the place of the old one, so that no half list is left.
fn write(path: &Path, content: &Content) -> Result<(), String> {
    let text = serde_json::to_vec_pretty(content).map_err(|error| error.to_string())?;
    let part = path.with_extension("part");
    let save = || {
        let mut file = private().write(true).create(true).truncate(true).open(&part)?;
        file.write_all(&text)?;
        file.sync_all()?;
        fs::rename(&part, path)
    };
    save().map_err(|error| {
        let _ = fs::remove_file(&part);
        error.to_string()
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;
    use crate::test_dir::TestDir;

    #[test]
    fn changes_at_the_same_time_are_all_in_the_list() {
        let dir = TestDir::new("app-known-many");
        let path = dir.join("app/databases.json");
        let file = |thread: usize, i: usize| Known::File(dir.join(format!("{thread}-{i}")));
        std::thread::scope(|scope| {
            for thread in 0..4 {
                let (list, file) = (List::at(path.clone()), &file);
                scope.spawn(move || {
                    for i in 0..20 {
                        list.add(&file(thread, i)).unwrap();
                        if i % 2 == 1 {
                            list.remove(&file(thread, i)).unwrap();
                        }
                    }
                });
            }
        });
        let all = List::at(path.clone()).read().unwrap();
        assert_eq!(all.len(), 40);
        for (thread, i) in (0..4).flat_map(|thread| (0..20).map(move |i| (thread, i))) {
            let is_there = all.iter().any(|one| one.is_same(&file(thread, i)));
            assert_eq!(is_there, i % 2 == 0, "{thread}-{i}");
        }
        #[cfg(unix)]
        for name in ["databases.json", "databases.lock"] {
            use std::os::unix::fs::PermissionsExt;
            let rights = fs::metadata(dir.join("app").join(name)).unwrap().permissions();
            assert_eq!(rights.mode() & 0o777, 0o600, "{name}");
        }
    }

    #[test]
    fn a_list_with_an_impossible_place_is_an_error_and_stays() {
        let dir = TestDir::new("app-known");
        let path = dir.join("databases.json");
        let list = List::at(path.clone());
        let file = Known::File(dir.join("a.honk"));
        for bad in [
            r#"{"databases":[{"cloud":{"host":"-oProxyCommand=x","port":7600,"cert":null}}]}"#,
            r#"{"databases":[{"cloud":{"host":"a.example","port":7600,"cert":null,"token":"t"}}]}"#,
            r#"{"databases":[{"file":"shop.honk"}]}"#,
            "{",
        ] {
            fs::write(&path, bad).unwrap();
            assert!(list.read().is_err_and(|error| error.contains("Delete")), "{bad}");
            // A person can still repair it.
            assert!(list.add(&file).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), bad);
        }
    }
}
