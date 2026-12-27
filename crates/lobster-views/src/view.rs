//! What an owner publishes, and what a program tells about it.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, ensure};
use lobster_core::{Date, is_invisible};
use lobster_plot::{GroupNames, LinkNames, Plot, Source};
use serde::{Deserialize, Serialize};

use crate::{Id, Settings, website};

/// The choices for the time between two readings of the data, in minutes, with their texts.
pub const EVERY: [(u32, &str); 7] = [
    (1, "Every minute"),
    (5, "Every 5 minutes"),
    (15, "Every 15 minutes"),
    (60, "Every hour"),
    (360, "Every 6 hours"),
    (1_440, "Every day"),
    (10_080, "Every week"),
];
/// The most views of one database.
pub const MAX_VIEWS: usize = 50;
/// An app offers this number of days first.
pub const RECOMMENDED_DAYS: u16 = 365;

/// With a shorter time, two readings can tell what one new record added.
const LONG_MINUTES: u32 = 60;
const MOST_TITLE: usize = 120;
/// All names and formulas that an owner confirmed.
const MOST_CONFIRMED: usize = 64 << 10;

/// The settings of a view.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    /// The title that readers see.
    pub title: String,
    /// The collection of the records.
    pub collection: String,
    /// The chart.
    pub plot: Settings,
    /// The one website that can show the page inside of its own. Without it, no website can.
    pub website: Option<String>,
    /// One of the times in [`EVERY`].
    pub refresh_minutes: u32,
    /// The page has the digits of the chart, and not only two of each number.
    pub is_exact: bool,
    /// The number of days until the view ends, or `None` for no end.
    pub days: Option<u16>,
}

impl Draft {
    /// Checks the form, and gives the website its one form. The schema of the database checks the names
    /// of the fields later.
    pub fn check(mut self) -> Result<Self> {
        self.title = self.title.trim().to_owned();
        ensure!(
            (1..=MOST_TITLE).contains(&self.title.chars().count()),
            "a title has 1 to {MOST_TITLE} characters"
        );
        ensure!(!self.title.chars().any(is_hidden), "the title has a hidden character");
        self.refresh()?;
        ensure!(self.days != Some(0), "a live view is there for at least one day");
        self.website = self.website.map(|own| website::origin(own.trim())).transpose()?;
        self.plot()?;
        Ok(self)
    }

    /// The text for the time between two readings.
    pub(crate) fn refresh(&self) -> Result<&'static str> {
        let own = EVERY.iter().find(|(minutes, _)| *minutes == self.refresh_minutes);
        own.map(|(_, text)| *text).context("this is not one of the times between two readings")
    }

    /// The chart. Its numbers are always for groups of records.
    pub(crate) fn plot(&self) -> Result<Plot> {
        let plot = self.plot.clone().plot(Source::Collection(self.collection.clone()));
        let plot = plot.context("the settings of the chart are not complete")?;
        if let Some(error) = plot.public_error() {
            anyhow::bail!(error);
        }
        Ok(plot)
    }

    /// What the owner must know before the page has all digits, or `None`.
    pub fn warning(&self) -> Option<&'static str> {
        (self.is_exact && self.refresh_minutes < LONG_MINUTES).then_some(
            "The numbers are public, and readers can see what each new record added. Who compares \
             two pages learns the value of one record.",
        )
    }
}

/// What the owner saw in a preview and permits. A page has no other name and no other formula.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Confirmed {
    /// The names of groups.
    pub groups: GroupNames,
    /// The fields that name linked records.
    pub links: LinkNames,
    /// The computed fields of the chart, with their formulas.
    pub formulas: BTreeMap<String, String>,
}

impl Confirmed {
    pub(crate) fn check_size(&self) -> Result<()> {
        let size = serde_json::to_vec(self)?.len();
        ensure!(size <= MOST_CONFIRMED, "the names of the groups are too long for a live view");
        Ok(())
    }
}

/// The numbers that readers would see now, for the owner.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Preview {
    /// It goes back unchanged with a [`Publish`].
    pub confirmed: Confirmed,
    /// The names of groups that go out. Each other name goes into Other, or is not on the page.
    pub names: Vec<String>,
    /// The columns of the numbers.
    pub columns: Vec<String>,
    /// The first rows as texts.
    pub rows: Vec<Vec<String>>,
    /// The number of all rows.
    pub count: usize,
    /// How the numbers are rounded.
    pub rounding: String,
    /// The owner must agree to this text by itself, see [`Publish::is_public`].
    pub warning: Option<String>,
}

/// The owner publishes a view, or changes one.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Publish {
    /// The view that gets these settings. Its address stays the same.
    pub id: Option<Id>,
    /// The settings of the preview.
    pub draft: Draft,
    /// From the preview.
    pub confirmed: Confirmed,
    /// The owner agreed to [`Draft::warning`].
    #[serde(default)]
    pub is_public: bool,
}

/// What a person does with the views.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "act", rename_all = "snake_case")]
pub enum Act {
    /// Reads the numbers that would go out.
    Preview {
        /// The settings.
        draft: Draft,
    },
    /// Publishes a view, or changes one.
    Publish(Publish),
    /// Takes the page away and keeps the settings.
    Stop {
        /// The name of the view.
        id: Id,
    },
    /// Takes the page away and forgets the view.
    Remove {
        /// The name of the view.
        id: Id,
    },
}

/// A published view.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct View {
    /// The name in the address of the page.
    pub id: Id,
    /// The settings.
    pub draft: Draft,
    /// What can be on the page.
    pub confirmed: Confirmed,
    /// The last day in UTC, as days after 1970-01-01.
    pub last_day: Option<i32>,
    /// The name of the token that published it, or `None` for the owner at the computer.
    pub by: Option<String>,
    /// Why the view is stopped.
    pub stopped: Option<String>,
}

impl View {
    pub(crate) fn is_over(&self) -> bool {
        self.last_day.is_some_and(|day| day < Date::today().days())
    }
}

/// What a view does now.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Readers see numbers.
    Shown,
    /// The first numbers are on their way.
    Waiting,
    /// Readers see nothing, because the numbers cannot be read.
    Failed,
    /// Somebody stopped it.
    Stopped,
    /// Its last day is over.
    Over,
}

/// A view in the list of the owner.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Listed {
    /// The name in the address of the page.
    pub id: Id,
    /// The settings.
    pub draft: Draft,
    /// The last day, for example `2027-03-31`.
    pub last_day: Option<String>,
    /// Who published it.
    pub by: Option<String>,
    /// What it does now.
    pub state: State,
    /// The time of the numbers on the page, as a timestamp.
    pub made: Option<String>,
    /// Why there are no new numbers.
    pub message: Option<String>,
    /// The number of groups that the owner did not see yet. Their names are not on the page.
    pub new_names: usize,
}

/// The live views of a server, and what the person who asks can do with them.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Listing {
    /// The server makes the pages of live views.
    pub is_on: bool,
    /// The person can publish and stop them.
    pub can_publish: bool,
    /// The address where readers find them, when the server knows it.
    pub address: Option<String>,
    /// The command that shows them at this address, when nothing else on this computer does.
    pub command: Option<String>,
    /// All views.
    pub views: Vec<Listed>,
}

/// Control characters and all that a person cannot see, which can show a text in another way.
pub fn is_hidden(c: char) -> bool {
    c.is_control() || is_invisible(c)
}

pub(crate) fn keys(names: &[Vec<(&str, &str)>; 2]) -> GroupNames {
    let keys = |names: &Vec<(&str, &str)>| -> BTreeSet<String> {
        names.iter().map(|(key, _)| (*key).to_owned()).collect()
    };
    names.each_ref().map(keys)
}
