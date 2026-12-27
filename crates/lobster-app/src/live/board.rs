//! Where the live views of the open database are: in this program for a file, or at its server.

#[cfg(unix)]
use std::path::Path;
#[cfg(unix)]
use std::sync::Arc;

#[cfg(unix)]
use lobster_core::QueryOptions;
use lobster_views::{Act, Id, Listing, Preview};
#[cfg(unix)]
use lobster_views::{Maker, Options, Running, Shelf, Views, folder};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value as Json;

use crate::cloud::{Cloud, Lost};

/// A cheap copy of the same views for work on another thread.
#[derive(Clone)]
pub enum Board {
    /// This program makes the pages while it runs.
    #[cfg(unix)]
    File(Arc<Maker>),
    Cloud(Cloud),
}

impl Board {
    /// The views of a file, with their pages in a private folder beside it.
    #[cfg(unix)]
    pub fn of_file(db: &lobster_core::Database, path: &Path) -> Result<(Self, Running), String> {
        let start = || {
            let options = Options {
                memory: QueryOptions::default().max_memory,
                can_publish: Box::new(|_| Ok(true)),
                // The list has all of it.
                log: Box::new(|_| {}),
            };
            let shelf = Shelf::make(&folder(path))?;
            let maker = Arc::new(Maker::new(db.clone(), Views::of(path), shelf, options)?);
            let running = maker.start()?;
            anyhow::Ok((Self::File(maker), running))
        };
        start().map_err(|error| format!("The live views are off: {error:#}."))
    }

    pub fn list(&self) -> Result<Listing, String> {
        match self {
            #[cfg(unix)]
            Self::File(maker) => {
                let views = maker.list().map_err(|error| format!("{error:#}"))?;
                Ok(Listing { is_on: true, can_publish: true, views, ..Listing::default() })
            }
            Self::Cloud(cloud) => {
                let listing = cloud.views().map_err(|error| error.to_string())?;
                listing.ok_or_else(|| "The server gave no list that this app knows.".into())
            }
        }
    }

    pub fn preview(&self, act: Act) -> Result<Preview, String> {
        self.act(act).map_err(|lost| lost.text)
    }

    /// Publishes, stops or removes a view. It never sends the request again.
    pub fn change(&self, act: Act) -> Result<Id, Lost> {
        #[derive(Deserialize)]
        struct Done {
            id: Id,
        }
        self.act::<Done>(act).map(|done| done.id)
    }

    #[cfg_attr(
        not(unix),
        expect(clippy::needless_pass_by_value, reason = "only the views of a file keep it")
    )]
    fn act<T: DeserializeOwned>(&self, act: Act) -> Result<T, Lost> {
        let answer: Json = match self {
            #[cfg(unix)]
            Self::File(maker) => maker
                .act(act, None)
                .map_err(|error| Lost { text: format!("{error:#}"), is_unknown: false })?,
            Self::Cloud(cloud) => cloud.act(&act)?,
        };
        serde_json::from_value(answer).map_err(|_| Lost {
            text: "The server gave no answer that this app knows.".into(),
            is_unknown: true,
        })
    }
}
