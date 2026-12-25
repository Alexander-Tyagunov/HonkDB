//! The prepared file of an app. It comes from a folder for downloads, so it is not trusted: this
//! module checks its form, and the schema of the database checks each name in it.

use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail, ensure};
use lobster_plot::cloud::{Layout, ring_axes};
use lobster_plot::settings::{LAYOUTS, find};
use lobster_plot::{FRAME_OF_POINTS, Kind, PREPARED_FORMAT, Plot, REFRESH};
use serde::{Deserialize, Serialize};

use super::website;
use crate::names;
use crate::term::is_hidden;
use crate::web::accounts::open_usual;
use crate::web::plot_form::{Of, Settings};

const MOST_BYTES: u64 = 64 << 10;
const MOST_NAME: usize = 64;
const MOST_TITLE: usize = 120;

/// What a frame shows.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Shows {
    Plot {
        of: Of,
        plot: Settings,
        has_blocks: bool,
    },
    /// The 3D view of single records.
    Records {
        collection: String,
        axes: [String; 3],
        color: Option<String>,
        layout: String,
    },
}

impl Shows {
    /// The settings of a plot, or `None` for the 3D view of single records.
    pub fn plot(&self) -> Result<Option<Plot>> {
        let Self::Plot { of, plot, has_blocks } = self else { return Ok(None) };
        let plot = plot.clone().plot(of.clone().into());
        let plot = plot.map_err(|_| anyhow!("the settings of the plot are not complete"))?;
        ensure!(!has_blocks || plot.kind == Kind::Heatmap, "only a heatmap can have blocks");
        Ok(Some(plot))
    }

    /// Says that readers see single records, or gives `None` for groups of them.
    pub fn warning(&self) -> Result<Option<&'static str>> {
        Ok(self.plot()?.map_or(Some(FRAME_OF_POINTS), |plot| plot.frame_warning()))
    }
}

/// The layout of the 3D view with this name.
pub fn layout(name: &str) -> Result<Layout> {
    find(&LAYOUTS, name).context("the 3D view has an unknown layout")
}

/// What a person selected in an app, after the check of its form.
#[derive(Clone, Debug, PartialEq)]
pub struct Prepared {
    pub title: String,
    pub shows: Shows,
    pub website: String,
    pub refresh_minutes: u32,
    pub is_rounded: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileText {
    format: u32,
    title: String,
    website: String,
    refresh_minutes: u32,
    is_rounded: bool,
    shows: Shows,
}

impl Prepared {
    /// Finds the file with this name here or in the folder for downloads, and reads it.
    pub fn find(name: &str, downloads: Option<&Path>) -> Result<(PathBuf, Self)> {
        // The name is a part of a path.
        let is_plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
        ensure!(
            (1..=MOST_NAME).contains(&name.len()) && name.bytes().all(is_plain),
            "the name of a prepared file has only a-z, 0-9 and hyphens, without .json"
        );
        let file = format!("{name}.json");
        for place in [Some(Path::new(".")), downloads].into_iter().flatten() {
            let path = place.join(&file);
            let Some(opened) = open_usual(&path)? else { continue };
            let mut text = Vec::new();
            opened.take(MOST_BYTES + 1).read_to_end(&mut text)?;
            ensure!(text.len() as u64 <= MOST_BYTES, "{} is too large", path.display());
            let prepared = Self::read(&text);
            let prepared = prepared.with_context(|| format!("cannot use {}", path.display()))?;
            return Ok((path, prepared));
        }
        bail!("there is no file {file} here or in the folder for downloads")
    }

    pub fn read(text: &[u8]) -> Result<Self> {
        names::check(text)?;
        let FileText { format, title, website, refresh_minutes, is_rounded, shows } =
            serde_json::from_slice(text)?;
        ensure!(format == PREPARED_FORMAT, "it comes from another version of the app");
        ensure!(
            !title.trim().is_empty() && title.chars().count() <= MOST_TITLE,
            "a title has 1 to {MOST_TITLE} characters"
        );
        ensure!(!title.chars().any(is_hidden), "the title '{title}' has a hidden character");
        ensure!(
            REFRESH.iter().any(|(minutes, _)| *minutes == refresh_minutes),
            "{refresh_minutes} minutes is not one of the times between two readings"
        );
        let prepared =
            Self { title, shows, website: website::origin(&website)?, refresh_minutes, is_rounded };
        prepared.shows.plot()?;
        if let Shows::Records { layout: name, .. } = &prepared.shows {
            layout(name)?;
            ensure!(!is_rounded, "the 3D view of single records cannot have rounded numbers");
        }
        Ok(prepared)
    }
}

/// Checks that the layout has the axes it needs. A ring needs a date and a number.
pub fn check_axes(layout: Layout, axes: &[lobster_plot::cloud::Axis; 3]) -> Result<()> {
    ensure!(
        layout != Layout::Ring || ring_axes(axes).is_some(),
        "the ring of a year needs a date and a number"
    );
    Ok(())
}
