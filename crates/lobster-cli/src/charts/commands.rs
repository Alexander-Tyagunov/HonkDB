//! The commands of the owner. Only they decide what goes out.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail, ensure};
use lobster_core::Date;
use lobster_plot::{GroupNames, REFRESH, Shape, live_embed_code, live_page};

use super::definition::{Address, Chart, Charts, Read, new_names};
use super::pages::file_name;
use super::writer;
use crate::frames::commands::{Ask, day, find, numbers, read};
use crate::frames::drawn::{Finished, Wanted};
use crate::frames::prepared::{Prepared, Shows};
use crate::frames::store::{Id, token_text};
use crate::term::line;
use crate::web::plot_data::Viewer;
use crate::web::secret::ServerToken;

/// Two readings within a short time can tell what one new record added.
const LEAST_MINUTES: u32 = 60;

/// Where the numbers of a chart come from.
#[derive(clap::Args, Default)]
pub struct Origin {
    /// The directory with the socket of `lobster serve`, when it runs on this computer
    #[arg(long, required_unless_present = "server", conflicts_with = "server")]
    pub socket: Option<PathBuf>,
    /// The address of `lobster serve` on another computer, for example 10.0.0.7:7600
    #[arg(long, requires = "server_cert")]
    pub server: Option<SocketAddr>,
    /// The certificate of `lobster serve` as a PEM file. No other server gets the token
    #[arg(long, requires = "server")]
    pub server_cert: Option<PathBuf>,
    /// A private file with the token for this chart. The token never stands in the command
    #[arg(long)]
    pub token_file: PathBuf,
}

impl Origin {
    fn address(self) -> Result<Address> {
        Ok(match (self.socket, self.server, self.server_cert) {
            (Some(folder), None, None) => Address::Socket(std::path::absolute(folder)?),
            (None, Some(address), Some(certificate)) => {
                Address::Server { address, certificate: std::path::absolute(certificate)? }
            }
            _ => bail!("use --socket, or --server together with --server-cert"),
        })
    }
}

pub fn add(
    charts: &Charts,
    name: &str,
    downloads: Option<&Path>,
    from: Origin,
    ask: Ask<'_>,
) -> Result<Id> {
    let Prepared { title, shows, refresh_minutes, is_rounded, .. } = find(name, downloads)?;
    ensure!(
        refresh_minutes >= LEAST_MINUTES,
        "a chart for a page has new numbers every hour or less often. Prepare it again"
    );
    check(&shows)?;
    let text = token_text(&from.token_file)?;
    let from = from.address()?;
    let token = ServerToken::new(text.clone()).context("the file has no token")?;
    let viewer = Viewer::Others;
    let wanted = Wanted { title: &title, shows: &shows, kept: None, is_rounded, viewer };
    let (told, finished, kept) = read(from.server()?, token, &wanted)?;
    let rights = told.rights;
    ensure!(rights.last_day >= Date::today().days(), "the token ended");
    let shape = shape(&finished)?;
    // The owner learns here that the page would be too large.
    live_page(shape, "", refresh_minutes)?;

    line(format_args!("title: {title}"))?;
    for text in numbers(&finished, &kept) {
        line(format_args!("{text}"))?;
    }
    let new = new_names(shape.names(), &GroupNames::default());
    say_names("names that go out", &new)?;
    line(format_args!("role of the token: {}", rights.database_role))?;
    let refresh = REFRESH.iter().find(|(minutes, _)| *minutes == refresh_minutes);
    line(format_args!("new numbers: {}", refresh.map_or("", |(_, text)| *text)))?;
    let digits = if is_rounded { "two digits" } else { "the digits that the chart shows" };
    line(format_args!("numbers: {digits}"))?;
    line(format_args!("last day: {} (UTC)", day(rights.last_day)))?;
    line(format_args!(
        "everybody who can open the page can read, copy and keep all this. Your network and your app \
         decide who that is, and LobsterDB does not check it"
    ))?;
    line(format_args!(
        "warning: who compares two readings of the data can see what a new record added"
    ))?;
    let answer = ask("Type the title of the chart to add it")?;
    ensure!(answer == title.trim(), "this is not the title. Nothing changed");

    let names = new.map(|new| new.into_iter().map(|(key, _)| key).collect());
    let read = Read { kept, names, from, rights };
    let embed = title.clone();
    let id = charts.add(Chart::new((title, shows), (refresh_minutes, is_rounded), read), &text)?;
    let file = file_name(&id);
    line(format_args!("added chart {id}. lobster charts write makes its page {file}"))?;
    line(format_args!("to show it in another page: {}", live_embed_code(&file, &embed)))?;
    Ok(id)
}

/// Refuses what cannot be on a page that everybody can open.
fn check(shows: &Shows) -> Result<()> {
    let plot = shows.plot()?;
    let plot = plot.context("a chart for a page cannot show values of single records")?;
    if let Some(error) = plot.public_error() {
        bail!(error);
    }
    Ok(())
}

pub(super) fn shape(finished: &Finished) -> Result<&Shape> {
    match finished {
        Finished::Plot { shape, .. } => Ok(shape),
        Finished::Records { .. } => {
            bail!("a chart for a page cannot show values of single records")
        }
    }
}

fn say_names(text: &str, names: &[Vec<(String, String)>; 2]) -> Result<()> {
    if names.iter().all(Vec::is_empty) {
        line(format_args!("{text}: none"))?;
        return Ok(());
    }
    line(format_args!("{text}:"))?;
    for (_, label) in names.iter().flatten() {
        line(format_args!("  {label}"))?;
    }
    Ok(())
}

pub fn list(charts: &Charts) -> Result<()> {
    let ids = charts.all()?;
    if ids.is_empty() {
        line(format_args!("there are no charts"))?;
    }
    for id in ids {
        match charts.find(&id) {
            Ok(Some(chart)) => {
                let ended = if chart.is_live() { "" } else { ", ended" };
                line(format_args!("{id}  {}{ended}  {}", day(chart.last_day), chart.title))?;
            }
            Ok(None) => {}
            Err(error) => line(format_args!("{id}  its page is empty: {error:#}"))?,
        }
    }
    Ok(())
}

/// Reads a chart in the same way as the writer, but with all names. So it also says why a page is
/// empty.
pub fn names(charts: &Charts, id: &str, ask: Ask<'_>) -> Result<()> {
    let id = read_id(id)?;
    let chart = charts.find(&id)?.with_context(|| format!("there is no chart {id}"))?;
    ensure!(chart.is_live(), "the last day of the chart was {}", day(chart.last_day));
    let wanted = writer::wanted(&chart, Viewer::Others);
    let (told, finished, _) = read(chart.from.server()?, charts.token(&id)?, &wanted)?;
    chart.check(&told.rights)?;
    let new = new_names(shape(&finished)?.names(), &chart.names);
    if new.iter().all(Vec::is_empty) {
        line(format_args!("the chart works, and the owner confirmed all its names"))?;
        return Ok(());
    }
    line(format_args!("title: {}", chart.title))?;
    say_names("new names, which are now in Other or not on the page", &new)?;
    let answer = ask("Let these names out? Type yes")?;
    ensure!(answer == "yes", "stopped, nothing changed");
    charts.add_names(&id, new.map(|new| new.into_iter().map(|(key, _)| key).collect()))?;
    line(format_args!("the page has the names after the next reading, in a minute"))?;
    Ok(())
}

pub fn remove(charts: &Charts, id: &str) -> Result<()> {
    let id = read_id(id)?;
    charts.remove(&id)?;
    let file = file_name(&id);
    line(format_args!("removed chart {id}. lobster charts write deletes {file} within a minute"))?;
    line(format_args!(
        "copies of the page in other places stay until you delete them there. Open its address to \
         make sure that it is gone"
    ))?;
    line(format_args!(
        "its token still works at the database server. Remove it: lobster token remove DB NAME"
    ))?;
    Ok(())
}

fn read_id(id: &str) -> Result<Id> {
    Id::read(id).context("this is not the name of a chart. lobster charts list shows them")
}

/// The names of all groups, for a reading of the writer.
pub(super) fn everybody(names: &GroupNames) -> Viewer {
    Viewer::Everybody(Arc::new(names.clone()))
}
