//! The commands of the owner. Only they can publish, change or stop a frame.

use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail, ensure};
use lobster_core::Date;
use lobster_plot::REFRESH;
use zeroize::Zeroizing;

use super::definition::{Access, Definition, Folder, Id};
use super::drawn::{Finished, Wanted};
use super::kept::Kept;
use super::prepared::{Prepared, Shows};
use super::reader::{Reader, Rights, Told};
use super::results::is_shorter;
use super::store::token_text;
use super::trouble::Trouble;
use crate::term::{line, one_line};
use crate::web::builds::{Builds, Reading};
use crate::web::identity::Server;
use crate::web::memory::Memory;
use crate::web::plot_data::Viewer;
use crate::web::plot_form::Of;
use crate::web::secret::ServerToken;

/// Asks the owner, and returns the line that the owner typed.
pub type Ask<'a> = &'a mut dyn FnMut(&str) -> Result<String>;

/// Where the numbers of a frame come from.
#[derive(clap::Args, Default)]
pub struct Origin {
    /// The directory with the socket of `lobster serve`, from its option --socket
    #[arg(long)]
    pub socket: Option<PathBuf>,
    /// A private file with the token for this frame. The token never stands in the command
    #[arg(long)]
    pub token_file: Option<PathBuf>,
}

/// Reads one line from a real terminal. Another program can thus not confirm by accident.
pub fn ask_terminal(text: &str) -> Result<String> {
    ensure!(io::stdin().is_terminal(), "this command asks questions, so it needs a terminal");
    write!(crate::term::out(), "{text}: ")?;
    io::stdout().flush()?;
    let mut answer = String::new();
    ensure!(io::stdin().read_line(&mut answer)? > 0, "stopped, nothing changed");
    Ok(answer.trim().to_owned())
}

pub fn publish(
    folder: &Folder,
    name: &str,
    downloads: Option<&Path>,
    from: Origin,
    ask: Ask<'_>,
) -> Result<Id> {
    let prepared = find(name, downloads)?;
    let (new, token) = look(prepared, from, ask)?;
    confirm("Publish this frame?", ask)?;
    let (id, key) = folder.add(new, &token)?;
    line(format_args!("published frame {id}"))?;
    say_key(&key)?;
    line(format_args!("docs/frames.md shows what the server of the website must do"))?;
    Ok(id)
}

pub fn change(
    folder: &Folder,
    id: &str,
    name: &str,
    downloads: Option<&Path>,
    from: Origin,
    ask: Ask<'_>,
) -> Result<()> {
    let id = read_id(id)?;
    let old = folder.find(&id)?.with_context(|| format!("there is no frame {id}"))?;
    let prepared = find(name, downloads)?;
    let from = Origin {
        socket: from.socket.or(Some(old.socket)),
        token_file: from.token_file.or_else(|| Some(folder.token_path(&id))),
    };
    let (new, token) = look(prepared, from, ask)?;
    line(format_args!("all open pages of the frame end, and each reader needs a new pass"))?;
    confirm("Change this frame?", ask)?;
    folder.change(&id, new, &token)?;
    line(format_args!("changed frame {id}. Its key stays the same"))?;
    Ok(())
}

pub fn list(folder: &Folder) -> Result<()> {
    let ids = folder.all()?;
    if ids.is_empty() {
        line(format_args!("there are no frames"))?;
    }
    for id in ids {
        match folder.find(&id) {
            Ok(Some(frame)) => {
                let end = day(frame.last_day);
                let ended = if frame.is_live() { "" } else { ", ended" };
                line(format_args!("{id}  {end}{ended}  {}  {}", frame.website, frame.title))?;
            }
            Ok(None) => {}
            Err(error) => line(format_args!("{id}  shows nothing: {error:#}"))?,
        }
    }
    Ok(())
}

/// Shows the numbers of a frame, or says why there are none.
pub fn test(folder: &Folder, id: &str) -> Result<()> {
    for text in tested(folder, id)? {
        line(format_args!("{text}"))?;
    }
    Ok(())
}

/// Reads the numbers in the same way and with the same checks as the program for frames. It changes
/// nothing, and it gives lines that cannot control a terminal.
pub fn tested(folder: &Folder, id: &str) -> Result<Vec<String>> {
    let id = read_id(id)?;
    let frame = folder.find(&id)?.with_context(|| format!("there is no frame {id}"))?;
    ensure!(frame.is_live(), "the last day of the frame was {}", day(frame.last_day));
    let token = folder.token(&id)?;
    let own = Rights { database_role: frame.database_role.clone(), last_day: frame.last_day };
    let wanted = Wanted {
        title: &frame.title,
        shows: &frame.shows,
        kept: Some(&frame.kept),
        is_rounded: frame.is_rounded,
        viewer: Viewer::Others,
    };
    let (told, finished, kept) = read(Server::socket(frame.socket.clone())?, token, &wanted)?;
    ensure!(told.rights == own, "the role or the last day of the token changed");
    // As in the program, the owner can change or stop the frame while the query runs.
    ensure!(folder.live(&id)?.as_ref() == Some(&frame), "the frame changed during this test");
    Ok(numbers(&finished, &kept))
}

pub fn stop(folder: &Folder, id: &str) -> Result<()> {
    let id = read_id(id)?;
    folder.stop(&id)?;
    line(format_args!("stopped frame {id}. Open pages clear themselves within a minute"))?;
    line(format_args!(
        "its token still works at the database server. Remove it: lobster token remove DB NAME"
    ))?;
    Ok(())
}

pub fn replace_key(folder: &Folder, id: &str, ask: Ask<'_>) -> Result<()> {
    let id = read_id(id)?;
    ensure!(folder.find(&id)?.is_some(), "there is no frame {id}");
    line(format_args!("the old key and all passes that nobody used end now"))?;
    let answer = ask("Also end all open pages? Type yes or no")?;
    let ends_sessions = match answer.as_str() {
        "yes" => true,
        "no" => false,
        _ => bail!("the answer is not yes or no. Nothing changed"),
    };
    say_key(&folder.replace_key(&id, ends_sessions)?)
}

fn read_id(id: &str) -> Result<Id> {
    Id::read(id).context("this is not the name of a frame. lobster frames list shows them")
}

/// Shows only where the key is, because a terminal keeps what it showed.
fn say_key(path: &Path) -> Result<()> {
    line(format_args!("the new key is in {}", path.display()))?;
    line(format_args!("move it to the server of the website, and never into a page or a script"))?;
    Ok(())
}

pub fn find(name: &str, downloads: Option<&Path>) -> Result<Prepared> {
    let (path, prepared) = Prepared::find(name, downloads)?;
    line(format_args!("file: {}", path.display()))?;
    Ok(prepared)
}

pub fn day(days: i32) -> String {
    Date::from_days(days.into()).map(|day| day.to_string()).unwrap_or_default()
}

/// Asks the database server and shows the owner all that other people will see.
fn look(prepared: Prepared, from: Origin, ask: Ask<'_>) -> Result<(Definition, Zeroizing<String>)> {
    let mut path = |own: Option<PathBuf>, text: &str| match own {
        Some(path) => Ok(path),
        None => ask(text).map(PathBuf::from),
    };
    let socket = path(from.socket, "The directory with the socket of lobster serve")?;
    let token_file = path(from.token_file, "The private file with the token for this frame")?;
    let socket = std::path::absolute(socket)?;
    let text = token_text(&token_file)?;
    let token = ServerToken::new(text.clone()).context("the file has no token")?;
    let Prepared { title, shows, website, refresh_minutes, is_rounded } = &prepared;
    let (is_rounded, viewer) = (*is_rounded, Viewer::Others);
    let wanted = Wanted { title, shows, kept: None, is_rounded, viewer };
    let (told, finished, kept) = read(Server::socket(socket.clone())?, token, &wanted)?;
    let Told { rights, is_filtered, .. } = told;
    ensure!(rights.last_day >= Date::today().days(), "the token ended");

    line(format_args!("title: {title}"))?;
    match shows {
        Shows::Plot { of: Of::Collection(name), .. } => line(format_args!("collection: {name}"))?,
        Shows::Plot { of: Of::Query(query), .. } => line(format_args!("query: {query}"))?,
        Shows::Records { collection, .. } => {
            line(format_args!("single records of the collection: {collection}"))?;
        }
    }
    for text in numbers(&finished, &kept) {
        line(format_args!("{text}"))?;
    }
    line(format_args!("role of the token: {}", rights.database_role))?;
    line(format_args!("website: {website}"))?;
    let refresh = REFRESH.iter().find(|(minutes, _)| minutes == refresh_minutes);
    line(format_args!("new numbers: {}", refresh.map_or("", |(_, text)| *text)))?;
    if is_shorter(*refresh_minutes, is_filtered) {
        line(format_args!(
            "the role reads only some of the records, so there are new numbers after one hour at most"
        ))?;
    }
    let numbers = if is_rounded { "two digits" } else { "the digits that the chart shows" };
    line(format_args!("numbers: {numbers}"))?;
    line(format_args!("last day: {} (UTC)", day(rights.last_day)))?;
    line(format_args!("everybody with a pass from this website can see and copy these numbers"))?;
    if let Some(warning) = shows.warning()? {
        line(format_args!("warning: {warning}"))?;
    }
    line(format_args!(
        "warning: who compares two readings of the data can see what a new record added"
    ))?;
    let Rights { database_role, last_day } = rights;
    let access = Access { socket, database_role, last_day };
    Ok((Definition::new(prepared, kept, access), text))
}

/// The fields, the formulas and the first rows, one line for each.
pub fn numbers(finished: &Finished, kept: &Kept) -> Vec<String> {
    let (rows, count) = finished.sample();
    let mut lines = vec![format!("fields: {}", finished.fields().join(", "))];
    let formulas = kept.formulas.iter();
    lines.extend(formulas.map(|(name, text)| format!("computed field: {name} = {text}")));
    lines.push(format!("the first {} of {count} rows:", rows.len()));
    lines.extend(rows.iter().map(|row| format!("  {row}")));
    lines.iter().map(|text| one_line(text)).collect()
}

fn confirm(question: &str, ask: Ask<'_>) -> Result<()> {
    let answer = ask(&format!("{question} Type yes"))?;
    ensure!(answer == "yes", "stopped, nothing changed");
    Ok(())
}

/// Reads the numbers one time, for a command of the owner.
pub fn read(
    server: Server,
    token: ServerToken,
    wanted: &Wanted<'_>,
) -> Result<(Told, Finished, Kept)> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let reading = Reading::new(&Arc::new(Builds::new()), &Arc::new(Memory::new(super::MEMORY)));
    let reader = Reader::new(server, token, reading, Box::new(|| true), Arc::default());
    let work = async {
        let told = reader.rights().await?;
        let (finished, kept, _) = Finished::read(&reader, &told, wanted).await?;
        // The owner learns here that the answers would be too large, and not from an empty frame.
        finished.store()?;
        Ok((told, finished, kept))
    };
    runtime.block_on(work).map_err(|trouble| match trouble {
        Trouble::Refused(error) => error,
        Trouble::Later(error) => {
            error.context("the database server gave no numbers now. Try again")
        }
    })
}
