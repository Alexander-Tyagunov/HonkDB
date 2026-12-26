//! The file with which an app prepares a live frame.
//!
//! The file publishes nothing. A person gives it to `lobster frames publish`, which checks each
//! value of it, shows what other people will see, and asks. It has no token and no key.

use crate::cloud::{Axis, Layout};
use crate::settings::{BUCKETS, LAYOUTS, ORDERS, kind_name, measure_name, name_of};
use crate::solid::json;
use crate::{Plot, Source};

/// The number of this form of the file.
pub const PREPARED_FORMAT: u32 = 1;
/// The choices for the time between two readings of the data, in minutes, with their texts.
pub const REFRESH: [(u32, &str); 5] = [
    (15, "Every 15 minutes"),
    (60, "Every hour"),
    (360, "Every 6 hours"),
    (1_440, "Every day"),
    (10_080, "Every week"),
];

/// What a frame shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Framed {
    /// A plot.
    Plot {
        /// Its settings.
        plot: Plot,
        /// Shows a heatmap as blocks in 3D.
        has_blocks: bool,
    },
    /// The 3D view of single records.
    Records {
        /// The name of the collection.
        collection: String,
        /// The three axes. The layout says which of them the view shows.
        axes: [Axis; 3],
        /// The field of the colors.
        color: Option<String>,
        /// How the records stand.
        layout: Layout,
    },
}

/// A frame that a person wants to publish.
#[derive(Clone, Debug)]
pub struct Prepared {
    /// The title above the picture.
    pub title: String,
    /// What it shows.
    pub shows: Framed,
    /// The address of the one website that can show it, as the person wrote it.
    pub website: String,
    /// The time between two readings of the data.
    pub refresh_minutes: u32,
    /// Shows only two digits of each number.
    pub is_rounded: bool,
}

impl Prepared {
    /// The text of the file.
    pub fn json(&self) -> String {
        format!(
            "{{\"format\":{PREPARED_FORMAT},\"title\":{},\"website\":{},\"refresh_minutes\":{},\
             \"is_rounded\":{},\"shows\":{}}}\n",
            json(&self.title),
            json(self.website.trim()),
            self.refresh_minutes,
            self.is_rounded,
            self.shows.json()
        )
    }
}

impl Framed {
    fn json(&self) -> String {
        match self {
            Self::Plot { plot, has_blocks } => {
                let (kind, name) = match &plot.source {
                    Source::Collection(name) => ("collection", name),
                    Source::Query(text) => ("query", text),
                };
                format!(
                    "{{\"kind\":\"plot\",\"of\":{{\"{kind}\":{}}},\"plot\":{},\"has_blocks\":{has_blocks}}}",
                    json(name),
                    settings(plot)
                )
            }
            Self::Records { collection, axes, color, layout } => format!(
                "{{\"kind\":\"records\",\"collection\":{},\"axes\":[{}],\"color\":{},\"layout\":\"{}\"}}",
                json(collection),
                axes.each_ref().map(|axis| json(&axis.path)).join(","),
                or_null(color.as_deref()),
                name_of(&LAYOUTS, layout)
            ),
        }
    }
}

fn settings(plot: &Plot) -> String {
    let (kind, y) = kind_name(&plot.kind);
    format!(
        "{{\"kind\":\"{kind}\",\"x\":{},\"y\":{},\"bucket\":{},\"split\":{},\"measure\":\"{}\",\
         \"field\":{},\"order\":\"{}\",\"limit\":{}}}",
        or_null(plot.x.as_deref()),
        or_null(y),
        or_null(plot.bucket.map(|bucket| name_of(&BUCKETS, &bucket))),
        or_null(plot.split.as_deref()),
        measure_name(&plot.measure),
        or_null(plot.measure.field()),
        name_of(&ORDERS, &plot.order),
        plot.limit.map_or_else(|| "null".to_owned(), |limit| limit.to_string())
    )
}

fn or_null(text: Option<&str>) -> String {
    text.map_or_else(|| "null".to_owned(), json)
}

/// The name of a prepared file without its end. `stamp` is a number that no other file has, such as
/// the time. The name has nothing from the database, because it is a part of a command.
pub fn prepared_name(stamp: u64) -> String {
    format!("lobster-frame-{stamp}")
}

/// The command that publishes a prepared file.
pub fn publish_command(name: &str) -> String {
    format!("lobster frames publish {name}")
}
