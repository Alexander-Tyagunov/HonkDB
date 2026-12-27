//! Several databases with one command. Each database has its own process with its own web app, so each page
//! has its own address and its own session, and a mistake in one process does not reach the data of another
//! one. This does not protect against a program that runs in such a process: all have the same user.
//!
//! This process opens no database. It starts the others one after the other, tells them the list, and ends
//! all of them. The standard input of each one is a pipe from here. The system closes it when this process
//! is gone, also after a crash, and then the other process stops too.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;
use serde_json::{Value as Json, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::watch;
use tokio::task::JoinSet;

use super::{Args, NAME, hangup, input_end, open_browser, tell};
use crate::key::KeyArgs;
use crate::remote::host::{Host, is_remote};
use crate::serve::stop_signal;
use crate::term;
use crate::web;
use crate::web::databases::{self, List, MOST, MOST_LINE, Shown};

/// A server finishes its requests for up to 10 seconds, and then it closes its file.
const STOP_TIME: Duration = Duration::from_secs(15);

/// What a process tells when a browser can open its page, or why it cannot.
#[derive(Deserialize)]
struct Told {
    start: PathBuf,
    link: String,
    password: String,
}

/// The process of one database.
struct Started {
    child: Child,
    input: ChildStdin,
    /// The process has it until its end, although nobody reads it any more.
    output: BufReader<ChildStdout>,
    told: Told,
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
    let remotes = args.dbs.iter().filter(|db| is_remote(db)).count();
    let (key, remote) = (key.again()?, args.remote.again());
    // A token is for one server, and its certificate too.
    if !remote.is_empty() && remotes != 1 {
        bail!("--token-file, --server-cert and --server-port need exactly one ssh://HOST here");
    }
    if args.app && remotes > 0 && !args.remote.has_token() {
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
        let mut all = Vec::new();
        for (db, name) in args.dbs.iter().zip(&names) {
            // One after the other: each can ask in the terminal, and none gets a pipe of another one.
            match begin(start(db)?).await {
                Ok(started) => all.push(started),
                Err(error) => {
                    end(all).await;
                    return Err(error.context(format!("{name} did not start, so all stopped")));
                }
            }
        }
        serve(args, all, &names, is_told).await
    })
}

/// Starts a process and waits until its page is there. There is no limit for the time, because `ssh` can
/// ask the person for something.
async fn begin(mut command: Command) -> Result<Started> {
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).kill_on_drop(true);
    let mut child = command.spawn().context("cannot start this program again")?;
    let input = child.stdin.take().context("no input")?;
    let mut output = BufReader::new(child.stdout.take().context("no output")?);
    let mut line = Vec::new();
    (&mut output).take(MOST_LINE as u64).read_until(b'\n', &mut line).await?;
    if line.is_empty() {
        bail!("the process ended");
    }
    let answer: Json =
        serde_json::from_slice(&line).map_err(|_| anyhow!("the process gave no answer"))?;
    if let Some(error) = answer["error"].as_str() {
        // It ends by itself, and first removes its folder.
        let _ = tokio::time::timeout(STOP_TIME, child.wait()).await;
        bail!("{error}");
    }
    let told: Told =
        serde_json::from_value(answer).map_err(|_| anyhow!("the process gave no answer"))?;
    if !databases::is_address(&told.link) {
        bail!("the process gave no address");
    }
    Ok(Started { child, input, output, told })
}

/// Tells each process the list, also when one of them ends, until a signal or the end of the last one.
async fn serve(args: &Args, all: Vec<Started>, names: &[String], is_told: &mut bool) -> Result<()> {
    let mut shown: Vec<_> = all
        .iter()
        .zip(names)
        .map(|(started, name)| Shown {
            name: name.clone(),
            address: Some(started.told.link.clone()),
        })
        .collect();
    let (list, _) = watch::channel(shown.clone());
    let (ending, _) = watch::channel(false);
    let mut running = JoinSet::new();
    let mut told = Vec::new();
    for (here, started) in all.into_iter().enumerate() {
        let Started { child, input, output, told: page } = started;
        told.push(page);
        // It is an own task, because a process that hangs does not read, and must not stop the others.
        let mut lists = list.subscribe();
        lists.mark_changed();
        let writer = tokio::spawn(send(input, here, lists));
        let mut ends = ending.subscribe();
        running.spawn(async move {
            let _output = output;
            let mut child = child;
            let is_gone = tokio::select! {
                _ = child.wait() => true,
                _ = ends.wait_for(|ends| *ends) => false,
            };
            // This closes the input of the process, which is its sign to stop.
            writer.abort();
            let _ = writer.await;
            if !is_gone {
                stop(&mut child).await;
            }
            here
        });
    }
    let is_shown = if args.app {
        *is_told = true;
        tell(&json!({ "ok": true, "account": NAME, "databases": pages(names, &told) }))
    } else {
        show(names, &told)
    };
    drop(told);
    let stop = async {
        tokio::select! {
            () = stop_signal() => {}
            () = hangup() => {}
            () = input_end(), if args.app => {}
        }
    };
    tokio::pin!(stop);
    let result = loop {
        if is_shown.is_err() {
            break is_shown;
        }
        tokio::select! {
            // Ctrl-C in a terminal goes to all processes, and then their end is no news.
            biased;
            () = &mut stop => break Ok(()),
            Some(gone) = running.join_next() => {
                let Ok(gone) = gone else { break Err(anyhow!("a task stopped after a defect")) };
                shown[gone].address = None;
                eprintln!("{} stopped", term::one_line(&names[gone]));
                if running.is_empty() {
                    break Err(anyhow!("all databases stopped"));
                }
                list.send_replace(shown.clone());
            }
        }
    };
    ending.send_replace(true);
    while running.join_next().await.is_some() {}
    result
}

/// Sends each new list. When the process is gone, nobody needs it.
async fn send(mut input: ChildStdin, here: usize, mut lists: watch::Receiver<Vec<Shown>>) {
    while lists.changed().await.is_ok() {
        let line = List::line(here, &lists.borrow_and_update());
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
        let host = Host::read(db)?.map(|host| host.name);
        let file = || db.file_stem().unwrap_or(db.as_os_str()).to_string_lossy().into_owned();
        short.push(host.unwrap_or_else(file));
    }
    let is_double = |name: &String| short.iter().filter(|other| *other == name).count() > 1;
    let full = |db: &PathBuf| db.display().to_string();
    let all = short.iter().zip(dbs);
    Ok(all
        .map(|(name, db)| databases::name(&if is_double(name) { full(db) } else { name.clone() }))
        .collect())
}

fn pages(names: &[String], all: &[Told]) -> Vec<Json> {
    let page = |(name, told): (&String, &Told)| {
        let Told { start, link, password } = told;
        json!({ "name": name, "start": start, "link": link, "password": password })
    };
    names.iter().zip(all).map(page).collect()
}

/// Opens each page, which signs the person in there.
fn show(names: &[String], all: &[Told]) -> Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "The databases open in your browser. If one does not, open its file there:")?;
    for (name, Told { start, link, password }) in names.iter().zip(all) {
        writeln!(out, "  {}: {}", term::one_line(name), start.display())?;
        if !cfg!(target_os = "macos") {
            writeln!(
                out,
                "    or sign in at {link} with the name {NAME} and the password {password}"
            )?;
        }
    }
    writeln!(out, "Stop all of them with Ctrl-C.")?;
    open_browser(all.iter().map(|told| told.start.clone()).collect());
    Ok(())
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
        assert!(names(&["shop.honk", "ssh://me:secret@lab"]).is_err());
    }
}
