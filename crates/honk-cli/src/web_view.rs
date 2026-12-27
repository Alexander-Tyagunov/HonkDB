//! `honk web-view`: one command that opens a database in the web app, for a person at this computer.
//!
//! The database server and the web app run in this one process. Thus the system frees the database when
//! the process ends, also after a crash. The server listens only on a socket in a private folder. The
//! account and its token are in this folder too, so the tokens and the accounts of the database do not
//! work here, and their files stay as they are.
//!
//! With `ssh://HOST`, only the web app runs here, see [`serve_remote`]. With several databases, each one has
//! its own process, see [`many`].

mod many;

use std::io::{self, BufRead, BufReader, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use honk_core::Database;
use honk_views::files::private;
use tokio::sync::oneshot;
use zeroize::Zeroizing;

use crate::folder::Folder;
use crate::key::KeyArgs;
use crate::remote::client::{Access, Client};
use crate::remote::{Place, RemoteArgs};
use crate::token::{hex, random};
use crate::web::accounts::{self, Accounts};
use crate::web::databases::{Databases, MOST, MOST_LINE};
use crate::web::identity::Server;
use crate::{log, serve, web};

/// The name of the account. The history shows it.
const NAME: &str = "web-view";
const DAYS: u16 = 365;
pub const START_PAGE: &str = "open.html";

#[derive(clap::Args)]
pub struct Args {
    /// The file, or <ssh://HOST> for a server on another computer. With more than one, each database has
    /// its own page, and the pages list all of them
    #[arg(required = true, value_name = "DB")]
    pub dbs: Vec<PathBuf>,
    /// For another program: open no browser, print one line of JSON, and stop when the standard input
    /// ends
    #[arg(long)]
    app: bool,
    /// `honk web-view` starts itself with this for each of several databases. The standard input then
    /// has the list for the pages
    #[arg(long, hide = true, requires = "app", value_parser = clap::value_parser!(u8).range(2..=MOST as i64))]
    among: Option<u8>,
    #[command(flatten)]
    remote: RemoteArgs,
}

impl Args {
    /// The other databases have their own process, which reads the key by itself.
    pub fn is_many(&self) -> bool {
        self.dbs.len() > 1
    }

    fn among(&self) -> u8 {
        self.among.unwrap_or(1)
    }
}

/// `open` gets the path of the database and the bytes for the page cache.
pub fn run(
    args: &Args,
    key: &KeyArgs,
    open: impl FnOnce(&Path, usize) -> Result<Database>,
) -> Result<ExitCode> {
    if args.app && io::stdout().is_terminal() {
        bail!("--app is for another program, and its output has a password. Leave it out");
    }
    let mut is_told = false;
    let result = match args.dbs.as_slice() {
        [db] => match args.remote.place(db) {
            Ok(Some(place)) => serve_remote(args, place, &mut is_told),
            Ok(None) => serve_both(args, db, open, &mut is_told),
            Err(error) => Err(error),
        },
        _ => many::run(args, key, &mut is_told),
    };
    match result {
        // The program waits for one line. After it, an error is only for the log.
        Err(error) if args.app && !is_told => {
            tell(&serde_json::json!({ "ok": false, "error": format!("{error:#}") }))?;
            Ok(ExitCode::FAILURE)
        }
        result => result.map(|()| ExitCode::SUCCESS),
    }
}

fn serve_both(
    args: &Args,
    db: &Path,
    open: impl FnOnce(&Path, usize) -> Result<Database>,
    is_told: &mut bool,
) -> Result<()> {
    web::refuse_root()?;
    let server = serve::Private::open(db, args.among(), open)?;
    let folder = Folder::new(&std::env::temp_dir())?;
    let password = Zeroizing::new(hex(&random::<16>()?));
    let accounts = folder.join(NAME);
    // The accounts are always beside a database, so this file stands for one.
    private().create_new(true).open(&accounts)?;
    accounts::add(&accounts, NAME, "write", DAYS, &password)?;

    let (ready, is_ready) = oneshot::channel();
    let (end, is_end) = oneshot::channel::<()>();
    let (gone, is_gone) = oneshot::channel::<()>();
    let (dir, tokens) = (folder.to_path_buf(), accounts.clone());
    let server = thread::spawn(move || {
        let result = server.run(&dir, &tokens, ready, async { drop(is_end.await) });
        drop(gone);
        result
    });
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .max_blocking_threads(web::BLOCKING_THREADS)
        .build()?;
    let databases = Arc::<Databases>::default();
    let result = runtime.block_on(async {
        if is_ready.await.is_err() {
            // The thread has the reason.
            return Ok(());
        }
        let show = |address: String| {
            let start = start_page(&folder, &address, &password)?;
            show(args, is_told, &start, &address, &password)
        };
        let stop = async {
            tokio::select! {
                () = serve::stop_signal() => {}
                () = hangup() => {}
                () = other_program(args, &databases), if args.app => {}
                _ = is_gone => {}
            }
        };
        let (accounts, server) = (Accounts::of(&accounts), Server::socket(folder.to_path_buf())?);
        web::run_here(accounts, server, Arc::clone(&databases), args.among(), show, stop).await
    });
    runtime.shutdown_timeout(Duration::from_secs(1));
    // The web app is gone now, so nobody sends the server a new request.
    drop(end);
    let served = server.join().map_err(|_| anyhow!("the server stopped after a defect"))?;
    log::flush();
    // The end of the server is the reason for the end of the web app.
    served.and(result)
}

/// The web app here, for a database server on another computer. A token of that server would work also
/// after this program, so it is only in the memory, and no form of it is in the folder. The password on
/// the start page opens nothing after the end of this process.
fn serve_remote(args: &Args, place: Place, is_told: &mut bool) -> Result<()> {
    web::refuse_root()?;
    place.needs_ssh()?;
    if args.app && args.among.is_none() && place.token_file.is_none() {
        bail!("--app with ssh:// needs --token-file, because it asks nothing");
    }
    let mut client = Client::new(Access::open(place)?)?;
    client.check_role("A browser")?;
    let host = client.address().name();
    let Access { tunnel, server, token, .. } = client.into_access();
    let mut tunnel = tunnel.context("there is no connection of ssh")?;
    let password = Zeroizing::new(hex(&random::<16>()?));
    let accounts = Accounts::held(NAME, &token, &password)?;
    drop(token);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .max_blocking_threads(web::BLOCKING_THREADS)
        .build()?;
    let folder = tunnel.folder.to_path_buf();
    let mut is_lost = false;
    let databases = Arc::<Databases>::default();
    let result = runtime.block_on(async {
        let show = |address: String| {
            let start = start_page(&folder, &address, &password)?;
            if !args.app {
                writeln!(io::stdout(), "Connected to {host}.")?;
            }
            show(args, is_told, &start, &address, &password)
        };
        let stop = async {
            tokio::select! {
                () = serve::stop_signal() => {}
                () = hangup() => {}
                () = other_program(args, &databases), if args.app => {}
                () = tunnel.end() => is_lost = true,
            }
        };
        web::run_here(accounts, server, Arc::clone(&databases), args.among(), show, stop).await
    });
    runtime.shutdown_timeout(Duration::from_secs(1));
    log::flush();
    // A person starts it again. Nothing connects by itself, and no change goes out a second time.
    if is_lost { Err(tunnel.lost()) } else { result }
}

/// Tells the program or the person that a browser can open the app.
fn show(
    args: &Args,
    is_told: &mut bool,
    start: &Path,
    address: &str,
    password: &str,
) -> Result<()> {
    if args.app {
        *is_told = true;
        return tell(&serde_json::json!({
            "ok": true, "start": start, "link": address, "name": NAME, "password": password,
        }));
    }
    show_browser(start, address, password)
}

fn tell(line: &serde_json::Value) -> Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{line}")?;
    Ok(out.flush()?)
}

/// Writes the page that leads to the app. An address with a password must not be an argument of a
/// program, because each user of the computer can see these.
fn start_page(folder: &Path, address: &str, password: &str) -> Result<PathBuf> {
    let path = folder.join(START_PAGE);
    let link = Zeroizing::new(format!("{address}#web-view={password}"));
    let page = Zeroizing::new(format!(
        "<!doctype html>\n<meta charset=\"utf-8\">\n<title>HonkDB</title>\n\
         <meta name=\"referrer\" content=\"no-referrer\">\n\
         <script>location.replace(\"{0}\")</script>\n\
         <p><a href=\"{0}\">Open the database</a></p>\n",
        *link
    ));
    private().create_new(true).open(&path)?.write_all(page.as_bytes())?;
    Ok(path)
}

/// Tells the person about the start page, and opens it.
fn show_browser(start: &Path, address: &str, password: &str) -> Result<()> {
    let mut out = io::stdout().lock();
    writeln!(
        out,
        "The database opens in your browser. If it does not, open this file there:\n  {}",
        start.display()
    )?;
    if !cfg!(target_os = "macos") {
        // Some systems let the browser read only a part of the disk.
        writeln!(out, "Or sign in at {address} with the name {NAME} and the password {password}")?;
    }
    writeln!(out, "Stop it with Ctrl-C.")?;
    open_browser(vec![start.to_owned()]);
    Ok(())
}

/// Google Chrome comes first, because the app is tested there.
fn open_browser(pages: Vec<PathBuf>) {
    let open = |page: &Path| {
        let tries: &[&[&str]] = if cfg!(target_os = "macos") {
            &[&["/usr/bin/open", "-a", "Google Chrome"], &["/usr/bin/open"]]
        } else {
            &[&["xdg-open"]]
        };
        for command in tries {
            let mut open = Command::new(command[0]);
            open.args(&command[1..]).arg(page);
            open.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            if open.status().is_ok_and(|status| status.success()) {
                return;
            }
        }
    };
    // A browser can take long, and it can run until its window closes. Then the next page waits for it, so
    // each page has its own thread.
    for page in pages {
        thread::spawn(move || open(&page));
    }
}

/// The window of the Terminal closed.
pub async fn hangup() {
    use tokio::signal::unix::{SignalKind, signal};
    match signal(SignalKind::hangup()) {
        Ok(mut hangup) => drop(hangup.recv().await),
        Err(_) => std::future::pending().await,
    }
}

/// Ends when the other program is gone. For one of several databases, that program also sends the list.
async fn other_program(args: &Args, databases: &Arc<Databases>) {
    if args.among.is_none() {
        return input_end().await;
    }
    let (ended, is_ended) = oneshot::channel::<()>();
    let databases = Arc::clone(databases);
    thread::spawn(move || {
        if let Err(error) = read_lists(BufReader::new(io::stdin()), &databases) {
            log::error(&format!("the list of the databases is not correct: {error:#}"));
        }
        drop(ended);
    });
    let _ = is_ended.await;
}

/// Reads one list from each line. After a line that is not correct, nobody can trust the next ones.
fn read_lists(mut input: impl BufRead, databases: &Databases) -> Result<()> {
    loop {
        let mut line = Vec::new();
        input.by_ref().take(MOST_LINE as u64 + 1).read_until(b'\n', &mut line)?;
        if line.is_empty() {
            return Ok(());
        }
        databases.set(&line)?;
    }
}

/// The other program closed its end of the pipe, or it is gone.
pub async fn input_end() {
    let (ended, is_ended) = oneshot::channel::<()>();
    thread::spawn(move || {
        let _ = io::copy(&mut io::stdin().lock(), &mut io::sink());
        drop(ended);
    });
    let _ = is_ended.await;
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn only_this_user_can_read_the_password() {
        let folder = Folder::new(&std::env::temp_dir()).unwrap();
        let page = start_page(&folder, "http://a.localhost:1/", "secret").unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&folder), mode(&page)), (0o700, 0o600));
        let text = fs::read_to_string(&page).unwrap();
        assert!(text.contains("replace(\"http://a.localhost:1/#web-view=secret\")"), "{text}");
        let path = folder.to_path_buf();
        drop(folder);
        assert!(!path.exists());
    }
}
