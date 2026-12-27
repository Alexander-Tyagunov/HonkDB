//! The charts of an owner: private files in one folder, and never in the database.
//!
//! `ID.chart` has the definition, and `ID.token` the token for the database server. The writer reads
//! the definition again before it writes a page, so a removed chart gets no new one.

use std::collections::BTreeSet;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use lobster_core::{Date, sync_parent};
use lobster_plot::GroupNames;
use lobster_views::files::lock;
use serde::{Deserialize, Serialize};

use crate::frames::kept::Kept;
use crate::frames::prepared::Shows;
use crate::frames::reader::Rights;
use crate::frames::store::{Id, Store, read_own, remove_if_there, token_text, write_new};
use crate::token::replace_with;
use crate::web::identity::Server;
use crate::web::secret::ServerToken;

const FORMAT: u32 = 1;
const MOST_CHARTS: usize = 100;

const CHART: &str = "chart";
const TOKEN: &str = "token";

/// Where `lobster serve` is.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Address {
    /// The folder with its socket, on the same computer.
    Socket(PathBuf),
    /// Another computer. No other certificate gets the token.
    Server { address: SocketAddr, certificate: PathBuf },
}

impl Address {
    pub fn server(&self) -> Result<Server> {
        match self {
            Self::Socket(folder) => Server::socket(folder.clone()),
            Self::Server { address, certificate } => Server::pinned(*address, certificate),
        }
    }
}

/// What the owner confirmed.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Chart {
    format: u32,
    pub title: String,
    pub shows: Shows,
    /// From the schema at the time of the command.
    pub kept: Kept,
    /// The groups that can have their names on the page.
    pub names: GroupNames,
    pub refresh_minutes: u32,
    pub is_rounded: bool,
    pub from: Address,
    /// The role of the token.
    pub database_role: String,
    /// The last day of the token, in UTC and as days after 1970-01-01.
    pub last_day: i32,
}

/// The parts of a new chart that come from the database server and from the options.
pub struct Read {
    pub kept: Kept,
    pub names: GroupNames,
    pub from: Address,
    pub rights: Rights,
}

impl Chart {
    pub fn new(
        (title, shows): (String, Shows),
        (refresh_minutes, is_rounded): (u32, bool),
        Read { kept, names, from, rights }: Read,
    ) -> Self {
        let Rights { database_role, last_day } = rights;
        Self {
            format: FORMAT,
            title,
            shows,
            kept,
            names,
            refresh_minutes,
            is_rounded,
            from,
            database_role,
            last_day,
        }
    }

    /// The last day is a part of the time of a chart, in UTC.
    pub fn is_live(&self) -> bool {
        Date::today().days() <= self.last_day
    }

    /// The token must still be the one that the owner used.
    pub fn check(&self, rights: &Rights) -> Result<()> {
        ensure!(
            rights.database_role == self.database_role && rights.last_day == self.last_day,
            "the role or the last day of the token changed"
        );
        Ok(())
    }
}

/// The folder with all charts.
#[derive(Clone)]
pub struct Charts(Store);

impl Charts {
    /// Makes the folder when it is not there.
    pub fn open(path: &Path) -> Result<Self> {
        Ok(Self(Store::open(path)?))
    }

    pub fn path(&self) -> &Path {
        self.0.path()
    }

    /// One command at a time.
    fn lock(&self) -> Result<fs::File> {
        lock(&self.path().join("charts"))
    }

    pub fn all(&self) -> Result<Vec<Id>> {
        self.0.all(CHART)
    }

    /// Reads a definition, or returns `None` when there is no such chart. An error means that nobody
    /// knows what the owner wants, so the page must be empty.
    pub fn find(&self, id: &Id) -> Result<Option<Chart>> {
        self.0.check()?;
        let path = self.0.file(id, CHART);
        let Some(text) = read_own(&path)? else { return Ok(None) };
        let chart: Chart = serde_json::from_str(&text)
            .with_context(|| format!("{} has a wrong content", path.display()))?;
        ensure!(chart.format == FORMAT, "{} needs another version of lobster", path.display());
        Ok(Some(chart))
    }

    pub fn token(&self, id: &Id) -> Result<ServerToken> {
        self.0.check()?;
        ServerToken::new(token_text(&self.0.file(id, TOKEN))?).context("the file has no token")
    }

    pub fn add(&self, chart: Chart, token: &str) -> Result<Id> {
        self.0.check()?;
        let _lock = self.lock()?;
        ensure!(
            self.all()?.len() < MOST_CHARTS,
            "there are {MOST_CHARTS} charts. Remove one first"
        );
        let id = Id::new()?;
        let write = || {
            write_new(&self.0.file(&id, TOKEN), token)?;
            // The writer sees the chart from this moment, so its definition is the last file.
            replace_with(&self.0.file(&id, CHART), |_| Ok(chart), |_| Ok(()))
        };
        if let Err(error) = write() {
            self.delete(&id)?;
            return Err(error);
        }
        Ok(id)
    }

    /// Lets more groups have their names on the page.
    pub fn add_names(&self, id: &Id, new: [Vec<String>; 2]) -> Result<()> {
        self.0.check()?;
        let _lock = self.lock()?;
        let read = |_: &Path| self.find(id)?.with_context(|| format!("there is no chart {id}"));
        replace_with(&self.0.file(id, CHART), read, |chart| {
            for (names, new) in chart.names.iter_mut().zip(new) {
                names.extend(new);
            }
            Ok(())
        })
    }

    pub fn remove(&self, id: &Id) -> Result<()> {
        let _lock = self.lock()?;
        ensure!(self.delete(id)?, "there is no chart {id}");
        Ok(())
    }

    /// Deletes all files of a chart, and tells if there was one.
    fn delete(&self, id: &Id) -> Result<bool> {
        let definition = self.0.file(id, CHART);
        // Without its definition, the chart is gone, also when a later step fails.
        let mut was_there = remove_if_there(&definition)?;
        sync_parent(&definition)?;
        for end in [TOKEN, "chart.new", "chart.lock"] {
            was_there |= remove_if_there(&self.0.file(id, end))?;
        }
        sync_parent(&definition)?;
        Ok(was_there)
    }
}

/// The names that are not confirmed, each with its label.
pub fn new_names(all: [Vec<(&str, &str)>; 2], known: &GroupNames) -> [Vec<(String, String)>; 2] {
    let is_new = |known: &BTreeSet<String>, all: Vec<(&str, &str)>| {
        let new = all.into_iter().filter(|(key, _)| !known.contains(*key));
        new.map(|(key, label)| (key.to_owned(), label.to_owned())).collect()
    };
    let [x, split] = all;
    [is_new(&known[0], x), is_new(&known[1], split)]
}
