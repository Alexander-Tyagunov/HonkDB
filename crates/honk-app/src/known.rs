//! The list of the databases that the app knows, so that it can show them again after its next start.
//!
//! The file has only their places. A password, a token or the path of a file with one is never in it. The names and
//! colors that the person gives are in another file, see [`crate::label`].

use std::collections::HashMap;
use std::fs::{self, OpenOptions, TryLockError};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant};

use eframe::egui::ThemePreference;
use serde::{Deserialize, Serialize};

use crate::cloud::Place;
use crate::connect::{is_address, is_proxy};
use crate::label::Labels;

const MOST_BYTES: u64 = 1 << 20;
const THEMES: [(&str, ThemePreference); 3] = [
    ("system", ThemePreference::System),
    ("light", ThemePreference::Light),
    ("dark", ThemePreference::Dark),
];
pub const MOST: usize = 500;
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
        self.key() == other.key()
    }

    /// Two places of one database have the same key, and no others have it.
    pub fn key(&self) -> Key {
        match self {
            Self::File(path) => Key::File(real(path)),
            Self::Cloud(place) => {
                let (ssh, _, to) = place.way();
                let (ssh, login) = (ssh.map(str::to_owned), place.login.clone());
                Key::Cloud { ssh, to: to.to_owned(), port: place.port, login }
            }
        }
    }

    pub fn is_possible(&self) -> bool {
        match self {
            Self::File(path) => path.is_absolute(),
            Self::Cloud(place) => {
                let (ssh, key, to) = place.way();
                let is_proof = |text: &str| {
                    text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
                };
                (place.is_here() || is_address(to))
                    && ssh.is_none_or(is_address)
                    && key.is_none_or(Path::is_absolute)
                    && place.proof().is_none_or(is_proof)
                    && place.proxy().is_none_or(is_proxy)
                    && place.port > 0
            }
        }
    }

    /// What version 0.4.0 can read, when it can know this database.
    fn old(&self) -> Option<Self> {
        match self {
            Self::File(_) => Some(self.clone()),
            Self::Cloud(place) => place.old().map(Self::Cloud),
        }
    }

    fn is_new(&self) -> bool {
        matches!(self, Self::Cloud(place) if place.net.is_some())
    }

    /// In the form of version 0.4.0 when there is one. It is the same database.
    pub fn plain(&self) -> Self {
        self.old().unwrap_or_else(|| self.clone())
    }
}

/// What tells databases apart.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Key {
    File(PathBuf),
    Cloud {
        ssh: Option<String>,
        /// The computer of the server, as the one of `ssh` sees it.
        to: String,
        port: u16,
        login: Option<String>,
    },
}

/// The path without links. A file that is not there keeps its path.
fn real(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_owned())
}

/// The folder of this person for the files of the app.
pub fn folder() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).map(PathBuf::from).filter(|path| path.is_absolute());
    let folder = if cfg!(target_os = "macos") {
        var("HOME").map(|home| home.join("Library/Application Support"))
    } else if cfg!(windows) {
        var("APPDATA")
    } else {
        var("XDG_CONFIG_HOME").or_else(|| Some(var("HOME")?.join(".config")))
    };
    folder.map(|folder| folder.join("HonkDB"))
}

/// The file with the list. Without a path, the app keeps no list.
///
/// Version 0.4.0 refuses a list with a field that it does not know. So what it cannot know is in a second file,
/// `connections.json`: a connection without `ssh` or with a key file, and the certificate that a server had. A
/// connection that 0.4.0 can open is in both files, and it counts only while it is in the first one, because 0.4.0
/// removes it only there.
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
        Self(folder().map(|folder| folder.join("databases.json")))
    }

    #[cfg(test)]
    pub fn at(path: PathBuf) -> Self {
        Self(Some(path))
    }

    pub fn read(&self) -> Result<Vec<Known>, String> {
        let Some(path) = &self.0 else { return Ok(Vec::new()) };
        let read = |path: &Path| {
            read(path).map(|content| content.databases).map_err(|error| {
                format!(
                    "The app cannot read its list of databases: {error}. The databases are not \
                     damaged. Delete {} to start a new list.",
                    path.display()
                )
            })
        };
        let mut all = read(path)?;
        let mut more: HashMap<Key, Known> =
            read(&more_of(path))?.into_iter().map(|one| (one.key(), one)).collect();
        for one in &mut all {
            if let Some(more) = more.remove(&one.key()) {
                *one = more;
            }
        }
        let mut more: Vec<_> = more.into_values().filter(|one| one.old().is_none()).collect();
        more.sort_by_key(|one| match one {
            Known::Cloud(place) => place.shown(),
            Known::File(_) => String::new(),
        });
        all.append(&mut more);
        Ok(all)
    }

    /// The names and colors of the databases.
    pub fn labels(&self) -> Labels {
        Labels(self.0.as_ref().map(|path| path.with_file_name("labels.json")))
    }

    /// The theme that the person selected. Without a choice, it is the one of the system.
    pub fn theme(&self) -> ThemePreference {
        let mut name = String::new();
        let read = |path: &Path| fs::File::open(path)?.take(16).read_to_string(&mut name);
        // Nothing depends on this file, so a damaged one is the same as no choice.
        let _ = self.theme_file().as_deref().map(read);
        let theme = THEMES.iter().find(|(one, _)| *one == name.trim());
        theme.map_or(ThemePreference::System, |(_, theme)| *theme)
    }

    pub fn save_theme(&self, theme: ThemePreference) -> Result<(), String> {
        let Some(path) = self.theme_file() else { return Ok(()) };
        let name = THEMES.iter().find(|(_, one)| *one == theme).map_or("system", |(name, _)| name);
        lock(&path)
            .and_then(|_lock| write(&path, name.as_bytes()))
            .map_err(|error| format!("The app cannot save the theme: {error}."))
    }

    fn theme_file(&self) -> Option<PathBuf> {
        Some(self.0.as_ref()?.with_file_name("theme.txt"))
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
        let save = |path: &Path, databases| {
            serde_json::to_vec_pretty(&Content { databases })
                .map_err(|error| error.to_string())
                .and_then(|text| write(path, &text))
                .map_err(|error| format!("The app cannot save its list of databases: {error}."))
        };
        let more: Vec<_> = databases.iter().filter(|one| one.is_new()).cloned().collect();
        let more_path = more_of(path);
        if !more.is_empty() || more_path.exists() {
            save(&more_path, more)?;
        }
        save(path, databases.iter().filter_map(Known::old).collect())
    }
}

fn more_of(path: &Path) -> PathBuf {
    path.with_file_name("connections.json")
}

fn read(path: &Path) -> Result<Content, String> {
    let Some(text) = read_text(path)? else { return Ok(Content::default()) };
    let content: Content = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    if content.databases.len() > MOST || !content.databases.iter().all(Known::is_possible) {
        return Err("it has a place that is not possible".into());
    }
    Ok(content)
}

/// The text of a file of the app. `None` when there is no file.
pub fn read_text(path: &Path) -> Result<Option<String>, String> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    let mut text = String::new();
    file.take(MOST_BYTES + 1).read_to_string(&mut text).map_err(|error| error.to_string())?;
    if text.len() as u64 > MOST_BYTES {
        return Err("it is too large".into());
    }
    Ok(Some(text))
}

/// Only one program at a time has this lock. The system gives it back also after a crash.
pub fn lock(path: &Path) -> Result<fs::File, String> {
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

/// Writes a new file and puts it in the place of the old one, so that no half file is left.
pub fn write(path: &Path, text: &[u8]) -> Result<(), String> {
    // The next read would refuse it.
    if text.len() as u64 > MOST_BYTES {
        return Err("it is too large".into());
    }
    let part = path.with_extension("part");
    let save = || {
        let mut file = private().write(true).create(true).truncate(true).open(&part)?;
        file.write_all(text)?;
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
    fn a_damaged_theme_is_the_one_of_the_system() {
        let dir = TestDir::new("app-known-theme");
        let list = List::at(dir.join("app/databases.json"));
        assert_eq!(list.theme(), ThemePreference::System);
        for (name, theme) in THEMES {
            list.save_theme(theme).unwrap();
            assert_eq!(list.theme(), theme, "{name}");
        }
        for bad in [&b"dark dark dark dark"[..], b"blue", b"\xff\xfe", b""] {
            fs::write(dir.join("app/theme.txt"), bad).unwrap();
            assert_eq!(list.theme(), ThemePreference::System, "{bad:?}");
        }
        assert!(list.read().unwrap().is_empty());
    }

    #[test]
    fn changes_at_the_same_time_are_all_in_the_list() {
        let dir = TestDir::new("app-known-many");
        let path = dir.join("app/databases.json");
        let file = |thread: usize, i: usize| Known::File(dir.join(format!("{thread}-{i}")));
        std::thread::scope(|scope| {
            for thread in 0..4 {
                let (list, file) = (List::at(path.clone()), &file);
                scope.spawn(move || {
                    // The lock has no queue. With a slow disk, the others can take it for all of LOCK_TIME, and
                    // then the change is refused. A refused change did nothing, so it can start again.
                    let end = Instant::now() + Duration::from_secs(60);
                    let until_done = |change: &dyn Fn() -> Result<(), String>| {
                        while let Err(error) = change() {
                            let is_busy = error.contains(&TryLockError::WouldBlock.to_string());
                            assert!(is_busy && Instant::now() < end, "{error}");
                        }
                    };
                    for i in 0..20 {
                        until_done(&|| list.add(&file(thread, i)));
                        if i % 2 == 1 {
                            until_done(&|| list.remove(&file(thread, i)));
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
