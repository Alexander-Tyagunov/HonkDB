//! One database of the window: where it is, and what the window has of it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use honk_connections::Origin;

use crate::cited::with_codes;
use crate::data::Database;
use crate::known::Known;
use crate::label::Label;
use crate::start::Start;
use crate::tree::{self, Listed, Tree};
use crate::web_view::WebView;
use crate::workspace::Workspace;

/// One database of the person.
pub struct Entry {
    /// The app counts up and gives each number one time. So a click or a result never goes to another database, also
    /// when the places in the list change.
    pub key: u64,
    pub known: Known,
    pub label: Label,
    pub screen: Screen,
    pub is_expanded: bool,
}

pub enum Screen {
    Closed,
    /// It opens, asks for a password or a token, or says why it did not open.
    Opening(Box<Start>),
    Open(Box<Workspace>),
    /// The Web view has the database.
    WebView(Box<WebView>),
}

impl Entry {
    /// The complete path or address.
    pub fn place(&self) -> String {
        let place = match &self.known {
            Known::File(path) => path.display().to_string(),
            Known::Cloud(place) => place.shown(),
        };
        with_codes(&place).unwrap_or(place)
    }

    fn listed(&self, is_shown: bool) -> Listed {
        let mut snapshot = None;
        let state = match &self.screen {
            Screen::Closed => tree::State::Closed,
            Screen::Opening(_) => tree::State::Opening,
            Screen::Open(workspace) => {
                if self.is_expanded && !is_shown {
                    snapshot = workspace.snapshot();
                }
                tree::State::Open
            }
            Screen::WebView(_) => tree::State::WebView,
        };
        Listed {
            key: self.key,
            name: self.name(false),
            label: self.label.clone(),
            place: self.place(),
            origin: Origin::of(&self.known),
            is_cloud: matches!(self.known, Known::Cloud(_)),
            can_edit: matches!(&self.known, Known::Cloud(place) if place.login.is_none()),
            state,
            is_expanded: self.is_expanded,
            snapshot,
        }
    }

    /// The name that the person gave, or else the one of the file or the server. When another database has the same
    /// name, the place is with it.
    fn name(&self, with_folder: bool) -> String {
        match (self.label.name.as_str(), with_folder) {
            ("", _) => self.own_name(with_folder),
            (name, false) => name.to_owned(),
            (name, true) => format!("{name}, {}", self.place()),
        }
    }

    /// The name of the file or the server, with its folder or its user when another one has the same name.
    fn own_name(&self, with_folder: bool) -> String {
        let name = match &self.known {
            // Two people of the key ring can use one server.
            Known::Cloud(place) if with_folder && place.login.is_some() => place.shown(),
            Known::Cloud(place) => place.computer().to_owned(),
            Known::File(path) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let name = name.strip_suffix(".honk").unwrap_or(&name);
                match path.parent().and_then(Path::file_name).filter(|_| with_folder) {
                    Some(folder) => format!("{}/{name}", folder.to_string_lossy()),
                    None => name.to_owned(),
                }
            }
        };
        with_codes(&name).unwrap_or(name)
    }
}

/// The list for the left side of the window. A database that the window does not show also gives its collections.
pub fn tree(databases: &[Entry], shown: Option<usize>) -> Tree {
    let listed = |(at, entry): (usize, &Entry)| entry.listed(shown == Some(at));
    let mut all: Vec<Listed> = databases.iter().enumerate().map(listed).collect();
    let mut names: HashMap<&str, usize> = HashMap::new();
    for one in &all {
        *names.entry(&one.name).or_default() += 1;
    }
    let is_double: Vec<bool> = all.iter().map(|one| names[one.name.as_str()] > 1).collect();
    for ((one, entry), is_double) in all.iter_mut().zip(databases).zip(is_double) {
        if is_double {
            one.name = entry.name(true);
        }
    }
    Tree { all, shown }
}

pub fn known(db: &Database, path: &Path) -> Known {
    match db {
        Database::File(_) => Known::File(absolute(path)),
        Database::Cloud(cloud) => Known::Cloud(cloud.place().clone()),
    }
}

/// The path from the root, because the next start of the app can be in another folder.
pub fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_owned())
}
