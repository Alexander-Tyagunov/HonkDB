//! The start page with the connections that the person saved, and the process of one of them.
//!
//! The start page runs until the person stops it, also without a database. Each connection that the person opens there
//! gets a process of its own, as in [`super::many`]. The process gets the address and the secrets in the first line of
//! its standard input, because other people on this computer can see the arguments of a program.

use std::io::Read;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use honk_connections::errors::Errors;
use honk_connections::place::unhex;
use honk_connections::text::sentence;
use honk_connections::{Known, List, Place, Secrets, Vault, hex};
use serde::Deserialize;
use serde_json::json;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use zeroize::Zeroizing;

use super::many::{Started, follow, start, watch_one, way};
use super::{Args, NAME, access, hangup, input_end, show_browser, start_page, tell, there};
use crate::console;
use crate::folder::Folder;
use crate::remote::client;
use crate::remote::link::line;
use crate::remote::reach::reach;
use crate::remote::{self, RemoteArgs, saved};
use crate::ring::file::Entry;
use crate::serve::stop_signal;
use crate::token::{hex as hex_of, random};
use crate::web::databases::Shown;
use crate::web::home::saved::{Begun, Refusal, Saved, Wish};
use crate::web::home::{Home, Way};
use crate::web::secret::ServerToken;
use crate::web::{self, StartPage};

/// The most databases that wait for a start.
const MOST_WISHES: usize = 8;
/// The part of the memory for each database: the page does not know how many come.
const AMONG: &str = "2";
/// The most bytes of the line with the place and the secrets.
const MOST_FIRST_LINE: usize = 32 << 10;

/// Has the start page until a signal.
pub fn run(args: &Args, is_told: &mut bool) -> Result<()> {
    web::refuse_root()?;
    if !args.remote.again().is_empty() {
        bail!("--token-file, --login, --server-cert and --server-port need a server here");
    }
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async {
        // Before the folder is there and the person knows the address.
        let (signal, hangup) = (stop_signal(), hangup());
        let password = Zeroizing::new(hex_of(&random::<16>()?));
        let (wishes, mut wished) = mpsc::channel(MOST_WISHES);
        let saved = Saved { list: List::of_user(), vault: Vault::default(), wishes, made: Default::default() };
        let page = StartPage::saving(NAME, &password, saved)?;
        let folder = Folder::of_command()?;
        let (home, address) = (Arc::clone(&page.home), page.address.clone());
        let path = start_page(&folder, &address, &password)?;
        if args.app {
            *is_told = true;
            tell(&json!({
                "ok": true, "start": path, "link": address, "name": NAME, "password": *password, "databases": [],
            }))?;
        } else {
            show_browser(&path, &address, &password, 0)?;
        }
        let (ending, _) = watch::channel(false);
        let mut running = JoinSet::new();
        let stop = async {
            let work = async {
                loop {
                    tokio::select! {
                        Some(wish) = wished.recv() => {
                            running.spawn(open(Arc::clone(&home), wish, ending.subscribe()));
                        }
                        Some(_) = running.join_next() => {}
                    }
                }
            };
            tokio::select! {
                // Ctrl-C in a terminal goes to all processes, and then their end is no news.
                biased;
                () = signal => {}
                () = hangup => {}
                () = input_end(), if args.app => {}
                () = work => {}
            }
        };
        let served = page.serve(stop).await;
        ending.send_replace(true);
        while running.join_next().await.is_some() {}
        served
    })
}

/// Starts the process of a connection, and has it until its end.
async fn open(home: Arc<Home>, wish: Wish, mut ends: watch::Receiver<bool>) {
    let Wish { id, name, known, mut secrets, trust, makes, mut answer } = wish;
    let begun = tokio::select! {
        biased;
        // The person selected Cancel, or closed the page. The end of the process ends `ssh`.
        () = answer.closed() => return,
        () = async { drop(ends.wait_for(|ends| *ends).await) } => return,
        begun = async {
            if let (Some(user), Known::Cloud(place), Some(secrets)) = (makes, &known, &mut secrets) {
                match access::make(place, &secrets.ssh, trust.as_deref(), &user).await? {
                    Ok(token) => secrets.token = token,
                    Err(refusal) => return Ok(Err(refusal)),
                }
                // A later error must not lose it: the server has the user now.
                home.keep_token(&id, &secrets.token);
            }
            begin_known(&known, secrets, trust).await
        } => begun,
    };
    let (started, way) = match begun.unwrap_or_else(|error| Err(error.into())) {
        Ok(begun) => begun,
        Err(refusal) => {
            let _ = answer.send(Err(refusal));
            return;
        }
    };
    let shown = Shown { name, address: Some(started.address.clone()) };
    let (at, side) = match home.put(shown, way, id).await {
        Ok(put) => put,
        Err(text) => {
            let _ = answer.send(Err(Refusal { text: text.to_owned(), unknown: None }));
            return;
        }
    };
    let _ = answer.send(Ok(Begun { at, proof: started.known.clone() }));
    watch_one(at, started, side, home, ends).await;
}

type Opened = (Started, Way);

/// Connects, and takes the key of a new computer when Google proves it.
async fn begin_known(
    known: &Known,
    secrets: Option<Secrets>,
    trust: Option<String>,
) -> Result<Result<Opened, Refusal>> {
    let begun = begin(known, secrets.clone(), trust).await?;
    match (known, begun) {
        (Known::Cloud(place), Err(refusal)) => match access::proved_key(place, &refusal) {
            Some(key) => begin(known, secrets, Some(key)).await,
            None => Ok(Err(refusal)),
        },
        (_, begun) => Ok(begun),
    }
}

/// The outer error is one of this program.
async fn begin(
    known: &Known,
    secrets: Option<Secrets>,
    trust: Option<String>,
) -> Result<Result<Opened, Refusal>> {
    let mut command = Command::new(std::env::current_exe()?);
    command.args(["web-view", "--app", "--among", AMONG]).stderr(Stdio::piped());
    let mut first = Zeroizing::new(Vec::new());
    let mut joined: Option<(remote::Place, Entry)> = None;
    let db = match known {
        Known::File(path) => {
            command.arg("--").arg(path);
            path.clone()
        }
        Known::Cloud(place) => {
            let db = PathBuf::from(place.address());
            if let Some(login) = &place.login {
                let port = (!place.is_here()).then_some(place.port);
                let options = RemoteArgs::of(Some(login.clone()), place.cert.clone(), port);
                command.args(options.again()).arg("--").arg(&db);
                let place = options.place(&db)?.context("this is not an address of a server")?;
                let entry = client::joined(&place)?;
                let entry = entry.context("this computer did not join that server any more")?;
                joined = Some((place, entry));
            } else {
                command.arg("--saved");
                first = first_line(place, secrets.as_ref(), trust.as_deref())?;
            }
            db
        }
    };
    let mut child = start(&mut command)?;
    let mut input = child.stdin.take().context("no input")?;
    let errors = child.stderr.take().context("no output for errors")?;
    #[cfg(unix)]
    let errors = std::fs::File::from(errors.into_owned_fd()?);
    #[cfg(windows)]
    let errors = std::fs::File::from(errors.into_owned_handle()?);
    let errors = Errors::read(errors);
    if !first.is_empty() {
        // When this fails, the answer of the process has the reason.
        let _ = input.write_all(&first).await;
        let _ = input.flush().await;
    }
    drop(first);
    let refusal = match follow(child, input).await? {
        Ok(started) => {
            let way = way(&started, &db, joined)?;
            return Ok(Ok((started, way)));
        }
        Err(refusal) => refusal,
    };
    if refusal.unknown.is_some() {
        // The question says it all.
        return Ok(Err(Refusal { text: refusal.text, unknown: refusal.unknown }));
    }
    let text = tokio::task::spawn_blocking(move || errors.add_to(sentence(&refusal.text))).await?;
    Ok(Err(Refusal { text, unknown: None }))
}

/// One line with all of a connection. It has its full size from the start, because one that grows leaves copies.
fn first_line(
    place: &Place,
    secrets: Option<&Secrets>,
    trust: Option<&str>,
) -> Result<Zeroizing<Vec<u8>>> {
    let secrets = secrets.context("there is no token")?;
    let is_plain = secrets.token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if secrets.token.is_empty() || !is_plain {
        bail!("this is not a token of honk serve");
    }
    let (place, trust) = (serde_json::to_string(place)?, json!(trust).to_string());
    let ssh = hex(secrets.ssh.as_bytes());
    let size = place.len() + trust.len() + secrets.token.len() + ssh.len() + 64;
    let mut line = Zeroizing::new(Vec::with_capacity(size));
    for part in [
        "{\"place\":",
        &place,
        ",\"trust\":",
        &trust,
        ",\"token\":\"",
        &secrets.token,
        "\",\"secret\":\"",
        &ssh,
        "\"}\n",
    ] {
        line.extend_from_slice(part.as_bytes());
    }
    Ok(line)
}

/// The process of one connection.
pub fn serve(args: &Args, is_told: &mut bool) -> Result<()> {
    web::refuse_root()?;
    // Not `io::stdin()` itself, because its buffer would keep the token, and could take the next messages.
    let First { place, trust, token, secret } = read(&mut console::input()?)?;
    let host = place.computer().to_owned();
    let reached = reach(&saved::to(place, trust)?, secret)?;
    there::serve_reached(args, reached, token, host, is_told)
}

struct First {
    place: Place,
    trust: Option<String>,
    token: ServerToken,
    secret: Zeroizing<String>,
}

/// No error has a part of the text.
fn read(input: &mut impl Read) -> Result<First> {
    /// The secrets point into the line, so no copy of them stays in the memory.
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Line<'l> {
        place: Place,
        trust: Option<String>,
        token: &'l str,
        secret: &'l str,
    }
    let line = line(input, MOST_FIRST_LINE)?;
    let line = serde_json::from_slice::<Line<'_>>(&line);
    let Line { place, trust, token, secret } =
        line.map_err(|_| anyhow!("the start page sent no connection"))?;
    let token = ServerToken::new(Zeroizing::new(token.to_owned()));
    let token = token.context("this is not a token of honk serve")?;
    let secret = unhex(secret).context("this is not a password")?;
    Ok(First { place, trust, token, secret })
}
