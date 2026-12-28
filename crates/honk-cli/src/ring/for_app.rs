//! `honk app-ring`: opens the key ring for the desktop app.
//!
//! The app has no code for the key ring. It starts this program one time and talks to it only through the
//! standard input and output. Both send lines of JSON. The answers have `"bytes":0`, as the frames of
//! [`crate::remote::link`].
//!
//! 1. This program says its version.
//! 2. `"list"` gives the databases of the key ring: the addresses and the names.
//! 3. `{"open":{"address":…,"port":…,"name":…,"password":…}}` gives the token of one database. Without the
//!    password, the answer is `{"locked":true}` until one was right. So the person types it one time.
//!
//! The password goes away at once. The key for the tokens goes away after [`IDLE`] without a request, and
//! with the app, also after `kill -9`. No answer has a key for signatures, so the app cannot change users.

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::AsFd;
use std::path::Path;
use std::process::ExitCode;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value as Json, json};
use zeroize::Zeroizing;

use super::file::{self, Opener, Ring};
use crate::remote::Place;
use crate::remote::address::Address;
use crate::remote::link::{is_pipe, line};
use crate::web::password;
use crate::web::secret::Password;

/// The same time as for a sign-in at the Web view.
const IDLE: Duration = Duration::from_secs(30 * 60);
/// The most bytes of a line: a password with an escape for each byte, and an address.
const MOST_LINE: usize = 16 << 10;

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Task {
    List,
    Open(Open),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Open {
    address: String,
    /// Only for `ssh://`.
    port: Option<u16>,
    name: String,
    password: Option<Password>,
}

pub fn run() -> Result<ExitCode> {
    if !is_pipe(io::stdin()) || !is_pipe(io::stdout()) {
        bail!("this command is only for the desktop app. Use honk login list");
    }
    let path = file::place()?;
    // Without a buffer, because one would keep the password and the tokens.
    let mut input = File::from(io::stdin().as_fd().try_clone_to_owned()?);
    let mut output = File::from(io::stdout().as_fd().try_clone_to_owned()?);
    let mut say = |mut answer: Json| -> Result<()> {
        answer["bytes"] = 0.into();
        let mut line = Zeroizing::new(Vec::with_capacity(MOST_LINE));
        serde_json::to_writer(&mut *line, &answer)?;
        line.push(b'\n');
        Ok(output.write_all(&line)?)
    };
    say(json!({ "version": env!("CARGO_PKG_VERSION") }))?;
    let (sender, tasks) = mpsc::channel();
    thread::spawn(move || {
        while let Ok(task) = read(&mut input) {
            if sender.send(task).is_err() {
                break;
            }
        }
        // The app is gone, or it sent something else.
    });
    let mut opener = None;
    loop {
        match tasks.recv_timeout(IDLE) {
            Ok(task) => {
                let answer = answer(&path, task, &mut opener);
                say(answer.unwrap_or_else(|error| json!({ "wrong": format!("{error:#}") })))?;
            }
            Err(RecvTimeoutError::Timeout) => opener = None,
            Err(RecvTimeoutError::Disconnected) => return Ok(ExitCode::SUCCESS),
        }
    }
}

fn read(input: &mut impl Read) -> Result<Task> {
    let line = line(input, MOST_LINE)?;
    // The error could have a part of the text.
    serde_json::from_slice(&line).ok().context("this is not a request")
}

fn answer(path: &Path, task: Task, opener: &mut Option<Opener>) -> Result<Json> {
    let ring = file::load(path)?;
    match task {
        Task::List => {
            Ok(json!({ "servers": ring.as_ref().map(list).transpose()?.unwrap_or_default() }))
        }
        Task::Open(open) => token(path, &ring.context("the key ring is gone")?, open, opener),
    }
}

/// An entry without a name did not finish to join.
fn list(ring: &Ring) -> Result<Vec<Json>> {
    let mut all = Vec::new();
    for of in ring.entries.iter().map(|entry| &entry.of) {
        let Some(name) = &of.name else { continue };
        let place = Place::from_id(&of.address)?;
        let port = matches!(place.address, Address::Ssh(_)).then_some(place.port);
        all.push(json!({ "address": place.address.to_string(), "port": port, "name": name }));
    }
    Ok(all)
}

fn token(path: &Path, ring: &Ring, open: Open, opener: &mut Option<Opener>) -> Result<Json> {
    let place = Place::of(Path::new(&open.address), open.port)?;
    let id = place.context("this is not the address of a server")?.id()?;
    let entry = ring.entries.iter().find(|entry| entry.of.is_of(&id, &open.name));
    let entry = entry.context(
        "the key ring does not have this user of this database any more. To join: honk login add",
    )?;
    if let Some(password) = open.password {
        ensure!(password.len() <= password::MOST, "the password of the key ring is wrong");
        *opener = Some(ring.open(path, &password, false)?);
    }
    // After `honk login password`, the old key opens nothing.
    opener.take_if(|opener| !ring.is_opened_by(opener));
    Ok(match opener {
        Some(opener) => json!({ "token": *entry.token(opener)? }),
        None => json!({ "locked": true }),
    })
}
