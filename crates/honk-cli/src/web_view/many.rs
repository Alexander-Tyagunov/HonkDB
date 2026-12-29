//! Several databases with one command. Each database has its own process with its own web app, so each page
//! has its own address and its own session, and a mistake in one process does not reach the data of another
//! one. This does not protect against a program that runs in such a process: all have the same user.
//!
//! This process opens no database. It starts the others one after the other, has the start page with the one
//! sign-in, see [`crate::web::home`], and ends all of them. The standard input and output of each one are pipes
//! from here. The system closes them when this process is gone, also after a crash, and then the other process
//! stops too.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Error, Result, anyhow, bail};
use honk_connections::steps::Step;
use honk_connections::{Known, List, Origin, Place as Saved};
use serde::Deserialize;
use serde_json::{Value as Json, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use zeroize::Zeroizing;

use super::{Args, NAME, hangup, input_end, show_browser, start_page, tell};
use crate::folder::Folder;
use crate::key::KeyArgs;
use crate::remote::address::{Address, is_remote};
use crate::remote::client;
use crate::remote::saved::find;
use crate::remote::{PORT, Place};
use crate::ring::file::{self, Entry};
use crate::serve::stop_signal;
use crate::token::{hex, random};
use crate::web::databases::{self, MOST, MOST_LINE, Shown};
use crate::web::home::message::{self, Down, MOST_UP, Up};
use crate::web::home::ring::Joined;
use crate::web::home::{Home, Side, Way};
use crate::web::identity::{Server, pinned};
use crate::web::{self, StartPage};
#[cfg(windows)]
use crate::{
    console,
    remote::{options::Route, pipe, tunnel::Questions},
};
use crate::{log, term};

/// A server finishes its requests for up to 10 seconds, and then it closes its file.
const STOP_TIME: Duration = Duration::from_secs(15);
/// A process whose output closed has this time to end by itself.
const LAST_TIME: Duration = Duration::from_secs(2);
const NOT_JOINED: &str = "this command opens files, ssh://HOST, and each server that this computer joined \
                          with honk login add";

/// What a process tells when a browser can open its page.
#[derive(Deserialize)]
struct Told {
    link: String,
    /// The folder with the socket of `ssh`, for a server on another computer.
    folder: Option<PathBuf>,
    /// The SHA-256 of the certificate of a server.
    known: Option<String>,
}

/// What a process says on its way.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum News {
    /// The token of the user that the server added.
    Token(String),
    Done(Step),
}

/// The process of one database.
pub(super) struct Started {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    pub address: String,
    folder: Option<PathBuf>,
    pub known: Option<String>,
}

/// Why a process has no page.
#[derive(Debug)]
pub(super) struct Refusal {
    pub text: String,
    /// What only the person can decide, see [`crate::remote::reach::Unknown`].
    pub unknown: Option<Json>,
}

pub fn run(args: &Args, key: &KeyArgs, is_told: &mut bool) -> Result<()> {
    web::refuse_root()?;
    if args.among.is_some() {
        bail!("--among takes one database");
    }
    if args.dbs.len() > MOST {
        bail!("one command opens at most {MOST} databases");
    }
    let names = names(&args.dbs)?;
    let joined = args.dbs.iter().map(|db| args.joined(db)).collect::<Result<Vec<_>>>()?;
    let remotes = args.dbs.iter().filter(|db| is_remote(db)).count();
    let mut has_unknown = false;
    for (db, _) in
        args.dbs.iter().zip(&joined).filter(|(db, joined)| is_remote(db) && joined.is_none())
    {
        // Nothing starts then, not even the files before this one.
        if !matches!(Address::read(db)?, Some((Address::Ssh(_) | Address::Saved(_), _))) {
            bail!(NOT_JOINED);
        }
        has_unknown = true;
    }
    let (key, remote) = (key.again()?, args.remote.again());
    // A token is for one server, and its user and certificate too.
    if !remote.is_empty() && remotes != 1 {
        bail!(
            "--token-file, --login, --server-cert and --server-port need exactly one server here"
        );
    }
    if args.app && has_unknown && !args.remote.has_token() {
        bail!("--app with ssh:// needs --token-file, because it asks nothing");
    }
    if !key.is_empty() && remotes == args.dbs.len() {
        bail!("--key-file and --password-file are for a file on this computer");
    }
    let start = |db: &Path| -> Result<Command> {
        let mut command = Command::new(std::env::current_exe()?);
        command.args(["web-view", "--app", "--among", &args.dbs.len().to_string()]);
        if is_remote(db) {
            command.args(&remote)
        } else {
            command.args(&key)
        };
        command.arg("--").arg(db);
        Ok(command)
    };
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async {
        // Ctrl-Z would stop this process and not the one that asks for a token, and the shell would come
        // back with a terminal that does not show typed text.
        #[cfg(unix)]
        let _pause = {
            use tokio::signal::unix::{SignalKind, signal};
            let pause = SignalKind::from_raw(rustix::process::Signal::TSTP.as_raw());
            let asks = remotes > 0 && !args.remote.has_token();
            asks.then(|| signal(pause)).transpose()?
        };
        let mut all = Vec::new();
        for (db, name) in args.dbs.iter().zip(&names) {
            // One after the other: each can ask in the terminal, and none gets a pipe of another one.
            match begin(start(db)?).await {
                Ok(started) => all.push(started),
                Err(error) => {
                    end(all).await;
                    if names.len() == 1 {
                        return Err(error);
                    }
                    return Err(error.context(format!("{name} did not start, so all stopped")));
                }
            }
        }
        serve(args, all, joined, &names, is_told).await
    })
}

/// Starts a process and waits until its page is there. There is no limit for the time, because `ssh` can
/// ask the person for something.
async fn begin(mut command: Command) -> Result<Started> {
    let mut child = start(&mut command)?;
    let input = child.stdin.take().context("no input")?;
    follow(child, input, |_| Ok(())).await?.map_err(|refusal| anyhow!(refusal.text))
}

pub(super) fn start(command: &mut Command) -> Result<Child> {
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    console::stay_quiet(command);
    command.spawn().context("cannot start this program again")
}

/// Waits until the page of a process is there. `news` gets what the process says before that.
pub(super) async fn follow(
    mut child: Child,
    input: ChildStdin,
    mut news: impl FnMut(News) -> Result<()>,
) -> Result<Result<Started, Refusal>> {
    let mut output = BufReader::new(child.stdout.take().context("no output")?);
    let mut answer = loop {
        // It can have a token. One that grows leaves copies.
        let mut line = Zeroizing::new(Vec::with_capacity(MOST_LINE));
        (&mut output).take(MOST_LINE as u64).read_until(b'\n', &mut line).await?;
        if line.is_empty() {
            bail!("the process ended");
        }
        if let Ok(new) = serde_json::from_slice(&line) {
            news(new)?;
            continue;
        }
        break serde_json::from_slice::<Json>(&line)
            .map_err(|_| anyhow!("the process gave no answer"))?;
    };
    if let Some(error) = answer["error"].as_str() {
        // It ends by itself, and first removes its folder.
        let _ = tokio::time::timeout(STOP_TIME, child.wait()).await;
        let text = error.to_owned();
        let unknown = Some(answer["unknown"].take()).filter(|unknown| !unknown.is_null());
        return Ok(Err(Refusal { text, unknown }));
    }
    let Told { link, folder, known } =
        serde_json::from_value(answer).map_err(|_| anyhow!("the process gave no answer"))?;
    if !databases::is_address(&link) {
        bail!("the process gave no address");
    }
    Ok(Ok(Started { child, input, output, address: link, folder, known }))
}

/// Where a database of the command is.
fn origin(db: &Path) -> Origin {
    match Address::read(db) {
        Ok(Some((Address::Ssh(host), _))) => {
            let host = host.to_string();
            let place = Saved { host, port: PORT, cert: None, login: None, net: None };
            Origin::of(&Known::Cloud(place))
        }
        Ok(Some((Address::Saved(name), _))) => {
            // It opened a moment ago, so the list has it.
            find(&List::of_user(), &name).map_or(Origin::Cloud, |known| Origin::of(&known))
        }
        _ => Origin::Local,
    }
}

/// Has the start page until a signal or the end of the last database.
async fn serve(
    args: &Args,
    all: Vec<Started>,
    joined: Vec<Option<(Place, Entry)>>,
    names: &[String],
    is_told: &mut bool,
) -> Result<()> {
    let mut shown = Vec::new();
    let origins: Vec<_> = args.dbs.iter().map(|db| origin(db)).collect();
    let ways = all.iter().zip(&args.dbs).zip(joined);
    let ways = ways.map(|((started, db), joined)| way(started, db, joined));
    let ways = match ways.collect::<Result<Vec<_>>>() {
        Ok(ways) => ways,
        Err(error) => {
            end(all).await;
            return Err(error);
        }
    };
    for (((started, name), way), origin) in all.iter().zip(names).zip(ways).zip(origins) {
        let (name, address) = (name.clone(), Some(started.address.clone()));
        shown.push((Shown { name, origin, address }, way));
    }
    // Before the folder is there and the person knows the address.
    let (signal, hangup) = (stop_signal(), hangup());
    let password = Zeroizing::new(hex(&random::<16>()?));
    let opened = StartPage::open(NAME, &password, shown);
    let opened = opened.and_then(|opened| Ok((opened, Folder::of_command()?)));
    let ((page, sides), folder) = match opened {
        Ok(opened) => opened,
        Err(error) => {
            end(all).await;
            return Err(error);
        }
    };
    let (home, address) = (Arc::clone(&page.home), page.address.clone());
    let (ending, _) = watch::channel(false);
    let mut running = JoinSet::new();
    for (here, (started, side)) in all.into_iter().zip(sides).enumerate() {
        running.spawn(watch_one(here, started, side, Arc::clone(&home), ending.subscribe()));
    }
    let mut show = || -> Result<()> {
        let start = start_page(&folder, &address, &password)?;
        if !args.app {
            return show_browser(&start, &address, &password, names.len());
        }
        *is_told = true;
        tell(&json!({
            "ok": true, "start": start, "link": address, "name": NAME, "password": *password, "databases": names,
        }))
    };
    let result = match show() {
        Err(error) => Err(error),
        Ok(()) => {
            let stop = async {
                tokio::select! {
                    // Ctrl-C in a terminal goes to all processes, and then their end is no news.
                    biased;
                    () = signal => None,
                    () = hangup => None,
                    () = input_end(), if args.app => None,
                    error = all_gone(&mut running, names) => Some(error),
                }
            };
            let mut stopped = None;
            let served = page.serve(async { stopped = stop.await }).await;
            served.and(stopped.map_or(Ok(()), Err))
        }
    };
    ending.send_replace(true);
    while running.join_next().await.is_some() {}
    result
}

/// How the start page changes the users of a database. For a server from the key ring, it makes its own
/// connections, so the process of the database never sees a new token or a signature.
pub(super) fn way(started: &Started, db: &Path, joined: Option<(Place, Entry)>) -> Result<Way> {
    let Some((place, entry)) = joined else {
        return Ok(if is_remote(db) { Way::Token } else { Way::File(db.to_owned()) });
    };
    let certificate = client::certificate_of(&entry, &place)?;
    let server = match &place.address {
        // The process of the database has the pipes of its connections, so this one makes its own.
        #[cfg(windows)]
        Address::Ssh(host) => {
            started.folder.as_ref().context("there is no connection of ssh")?;
            let asks = pipe::can_ask(Questions::Terminal, console::has_terminal());
            let to = Route::new(host.clone(), place.port);
            let connector = certificate.map(pinned).transpose()?;
            Server::piped(pipe::Way::open(pipe::find_ssh()?, to, connector, asks)?)
        }
        #[cfg(unix)]
        Address::Ssh(_) => {
            let folder = started.folder.clone().context("there is no connection of ssh")?;
            Server::tunnel(folder, certificate.map(pinned).transpose()?)
        }
        Address::Socket(folder) => Server::socket(folder.clone())?,
        Address::Here(here) => Server::here(here.port, certificate)?,
        Address::Saved(_) => bail!("a saved connection is not in the key ring"),
    };
    Ok(Way::Joined(Arc::new(Joined::new(file::place()?, entry.of, server))))
}

/// Tells the person about each database that stops, and ends after the last one.
async fn all_gone(running: &mut JoinSet<usize>, names: &[String]) -> Error {
    while let Some(gone) = running.join_next().await {
        let Ok(gone) = gone else { return anyhow!("a task stopped after a defect") };
        eprintln!("{} stopped", term::one_line(&names[gone]));
    }
    anyhow!("all databases stopped")
}

/// Has the process of one database until its end.
pub(super) async fn watch_one(
    here: usize,
    started: Started,
    side: Side,
    home: Arc<Home>,
    mut ends: watch::Receiver<bool>,
) -> usize {
    let Started { mut child, input, output, .. } = started;
    let Side { messages, kill } = side;
    // It is an own task, because a process that hangs does not read, and must not stop the others.
    let writer = tokio::spawn(send(input, messages));
    let must_stop = async {
        tokio::select! {
            () = kill.notified() => {}
            is_wrong = hear(here, output, &home) => if !is_wrong {
                // It can end by itself now, and has a short time for this.
                tokio::time::sleep(LAST_TIME).await;
            }
        }
    };
    let is_ending = tokio::select! {
        _ = child.wait() => false,
        () = must_stop => {
            let _ = child.kill().await;
            false
        }
        () = async { drop(ends.wait_for(|ends| *ends).await) } => true,
    };
    // This closes the input of the process, which is its sign to stop.
    writer.abort();
    let _ = writer.await;
    if is_ending {
        stop(&mut child).await;
    }
    home.gone(here);
    here
}

/// Reads what a database says until its end, or until a line that is not correct. Then it returns true.
async fn hear(here: usize, mut output: BufReader<ChildStdout>, home: &Arc<Home>) -> bool {
    loop {
        let mut line = Vec::new();
        let read = (&mut output).take(MOST_UP as u64 + 1).read_until(b'\n', &mut line).await;
        if read.is_err() || line.is_empty() {
            return false;
        }
        match Up::read(&line) {
            Ok(message) => home.hear(here, message),
            Err(error) => {
                log::error(&format!("the process of a database said something wrong: {error:#}"));
                return true;
            }
        }
    }
}

/// Sends each message. When the process is gone, nobody needs it.
async fn send(mut input: ChildStdin, mut messages: mpsc::Receiver<Down>) {
    while let Some(message) = messages.recv().await {
        let Ok(line) = message::line(&message) else { break };
        if input.write_all(line.as_bytes()).await.is_err() {
            break;
        }
    }
    // Only the end of the task closes the input.
    std::future::pending::<()>().await;
}

async fn end(all: Vec<Started>) {
    let mut stops = JoinSet::new();
    for Started { mut child, input, output, .. } in all {
        drop(input);
        stops.spawn(async move {
            stop(&mut child).await;
            drop(output);
        });
    }
    while stops.join_next().await.is_some() {}
}

/// Waits for a process whose input is closed, and kills it when it does not end.
async fn stop(child: &mut Child) {
    if tokio::time::timeout(STOP_TIME, child.wait()).await.is_err() {
        let _ = child.kill().await;
    }
}

/// The name for the page: the file without its ending, or the host. Two databases with one name get their
/// complete text.
fn names(dbs: &[PathBuf]) -> Result<Vec<String>> {
    if (1..dbs.len()).any(|i| dbs[..i].contains(&dbs[i])) {
        bail!("a database is there two times");
    }
    let mut short = Vec::new();
    for db in dbs {
        short.push(match Address::read(db)? {
            Some((Address::Ssh(host), _)) => host.name,
            Some((address, _)) => address.name(),
            None => db.file_stem().unwrap_or(db.as_os_str()).to_string_lossy().into_owned(),
        });
    }
    let is_double = |name: &String| short.iter().filter(|other| *other == name).count() > 1;
    let full = |db: &PathBuf| db.display().to_string();
    let all = short.iter().zip(dbs);
    Ok(all
        .map(|(name, db)| databases::name(&if is_double(name) { full(db) } else { name.clone() }))
        .collect())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    #[test]
    fn each_database_has_its_own_name() {
        let names = |dbs: &[&str]| names(&dbs.iter().map(PathBuf::from).collect::<Vec<_>>());
        assert_eq!(names(&["a/shop.honk", "ssh://me@lab:22"]).unwrap(), ["shop", "lab"]);
        assert_eq!(
            names(&["a/shop.honk", "b/shop.honk", "x\u{202e}y.honk"]).unwrap(),
            ["a/shop.honk", "b/shop.honk", "x\u{fffd}y"]
        );
        assert!(names(&["shop.honk", "shop.honk"]).is_err());
        assert_eq!(
            names(&["unix:run", "https://localhost:7600"]).unwrap(),
            ["run", "127.0.0.1:7600"]
        );
        assert!(names(&["shop.honk", "ssh://me:secret@lab"]).is_err());
    }
}
