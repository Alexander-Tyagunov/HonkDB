//! `honk web-view`: one command that opens a database in the web app, for a person at this computer.
//!
//! The database server and the web app run in this one process. Thus the system frees the database when
//! the process ends, also after a crash. The server listens only on a socket in a private folder. The
//! account and its token are in this folder too, so the tokens and the accounts of the database do not
//! work here, and their files stay as they are.
//!
//! With `ssh://HOST`, only the web app runs here, see [`there`]. Else a start page signs the person in,
//! and each database has its own process, see [`many`].

mod access;
mod many;
pub mod saved;
mod there;

use std::io::{self, BufReader, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
#[cfg(unix)]
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::sync_channel;
use std::thread;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use honk_core::Database;
use honk_views::files::private;
use serde_json::json;
use tokio::sync::oneshot;
use zeroize::Zeroizing;

use crate::folder::Folder;
use crate::key::KeyArgs;
use crate::remote::address::is_remote;
use crate::remote::client;
use crate::remote::reach::Unknown;
use crate::remote::{Place, RemoteArgs};
use crate::ring::file::Entry;
use crate::target::save_here;
use crate::token::{hex, random};
use crate::users::{self, Grant, Knowledge, Rights, Role};
use crate::values::Form;
use crate::web::Led;
use crate::web::accounts::{self, Accounts};
use crate::web::databases::MOST;
use crate::web::home::link::Roles;
use crate::web::home::message::{Found, FoundRole};
use crate::web::identity::Server;
use crate::{log, serve, web};

/// The name of the account. The history shows it.
const NAME: &str = "web-view";
const DAYS: u16 = 365;
/// The most messages that wait for the start page.
const MOST_WAITING: usize = 256;
pub const START_PAGE: &str = "open.html";

#[derive(clap::Args)]
pub struct Args {
    /// The file, or <ssh://HOST> for a server on another computer. With more than one, each database has
    /// its own page, and the pages list all of them. Without one, the start page has your saved connections, and
    /// you can add a new one there
    #[arg(value_name = "DB")]
    pub dbs: Vec<PathBuf>,
    /// For another program: open no browser, print one line of JSON, and stop when the standard input
    /// ends
    #[arg(long)]
    app: bool,
    /// `honk web-view` starts itself with this for each database. The standard input then
    /// has the messages of the start page
    #[arg(long, hide = true, requires = "app", value_parser = clap::value_parser!(u8).range(1..=MOST as i64))]
    among: Option<u8>,
    /// The start page gives the connection in the first line of the standard input
    #[arg(long, hide = true, requires = "among", conflicts_with = "dbs")]
    saved: bool,
    #[command(flatten)]
    remote: RemoteArgs,
}

impl Args {
    /// The other databases have their own process, which reads the key by itself.
    pub fn is_many(&self, key: &KeyArgs) -> bool {
        match self.dbs.as_slice() {
            [db] => self.has_start_page(db, key),
            _ => true,
        }
    }

    /// One file has a start page too, because only that page can change its users. So has a server from the key
    /// ring, whose password only that page asks for. The process of the file cannot read a password from the
    /// standard input.
    fn has_start_page(&self, db: &Path, key: &KeyArgs) -> bool {
        if self.among.is_some() {
            return false;
        }
        // The other way has the text of each error.
        if is_remote(db) {
            self.joined(db).is_ok_and(|at| at.is_some())
        } else {
            key.again().is_ok()
        }
    }

    /// The server and the user in the key ring, for an address that this computer joined.
    fn joined(&self, db: &Path) -> Result<Option<(Place, Entry)>> {
        // The options for a server can stand beside a file.
        let place = if is_remote(db) { self.remote.place(db)? } else { None };
        let Some(place) = place else { return Ok(None) };
        Ok(client::joined(&place)?.map(|entry| (place, entry)))
    }

    fn among(&self) -> u8 {
        self.among.unwrap_or(1)
    }

    /// The end of the standard input is the sign to stop. One of several databases reads messages there.
    fn is_for_program(&self) -> bool {
        self.app && self.among.is_none()
    }

    /// The connection to the start page, for one of several databases.
    fn led(
        &self,
        name: String,
        password: &Zeroizing<String>,
        roles: Option<Arc<dyn Roles>>,
    ) -> Option<Led> {
        self.among?;
        let (out, lines) = sync_channel::<String>(MOST_WAITING);
        thread::spawn(move || {
            for line in lines {
                let mut out = io::stdout().lock();
                if out.write_all(line.as_bytes()).and_then(|()| out.flush()).is_err() {
                    break;
                }
            }
        });
        let input = Box::new(BufReader::new(io::stdin()));
        Some(Led { name, password: password.clone(), input, out, roles })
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
        [db] if !args.has_start_page(db, key) => match args.remote.place(db) {
            Ok(Some(place)) => there::serve_remote(args, place, &mut is_told),
            Ok(None) => serve_both(args, db, open, &mut is_told),
            Err(error) => Err(error),
        },
        [] if args.saved => saved::serve(args, &mut is_told),
        [] => saved::run(args, &mut is_told),
        _ => many::run(args, key, &mut is_told),
    };
    match result {
        // The program waits for one line. After it, an error is only for the log.
        Err(error) if args.app && !is_told => {
            let unknown = error.downcast_ref::<Unknown>();
            tell(&json!({ "ok": false, "error": format!("{error:#}"), "unknown": unknown }))?;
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
    let roles: Arc<dyn Roles> = Arc::new(Owned(server.database()));
    let folder = Folder::of_command()?;
    let password = Zeroizing::new(hex(&random::<16>()?));
    let accounts = folder.join(NAME);
    // The accounts are always beside a database, so this file stands for one.
    private().create_new(true).open(&accounts)?;
    accounts::add(&accounts, NAME, "write", DAYS, &password)?;
    // The owner of the file has all rights, so the notes of agents are visible too.
    let all = Rights { grant: Grant::All(Role::Write), knowledge: Knowledge::Add };
    users::set_rights(&accounts, NAME, all)?;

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
    let result = runtime.block_on(async {
        if is_ready.await.is_err() {
            // The thread has the reason.
            return Ok(());
        }
        // Before the person or a program knows the address, so no early signal leaves the folder there.
        let (signal, hangup) = (serve::stop_signal(), hangup());
        let show = |address: String| {
            if args.among.is_some() {
                return show_parent(is_told, &address);
            }
            let start = start_page(&folder, &address, &password)?;
            show(args, is_told, &start, &address, &password)
        };
        let stop = async {
            tokio::select! {
                () = signal => {}
                () = hangup => {}
                () = input_end(), if args.is_for_program() => {}
                _ = is_gone => {}
            }
        };
        let (accounts, server) = (Accounts::of(&accounts), Server::socket(folder.to_path_buf())?);
        let led = args.led(NAME.into(), &password, Some(roles));
        web::run_here(accounts, server, led, args.among(), show, stop).await
    });
    runtime.shutdown_timeout(Duration::from_secs(1));
    // The web app is gone now, so nobody sends the server a new request.
    drop(end);
    let served = server.join().map_err(|_| anyhow!("the server stopped after a defect"))?;
    log::flush();
    // The end of the server is the reason for the end of the web app.
    served.and(result)
}

/// A file here. Who runs this command owns it.
struct Owned(Database);

impl Roles for Owned {
    fn find(&self) -> Result<Found> {
        let view = self.0.read()?;
        let catalog = view.catalog();
        let broken = catalog.broken_roles();
        let roles = catalog.roles.iter().map(|role| FoundRole {
            name: role.name.clone(),
            rule: role.rule.clone(),
            is_broken: broken.iter().any(|broken| broken.name == role.name),
        });
        let (memory, others): (Vec<_>, Vec<_>) =
            catalog.collections.iter().partition(|collection| collection.memory);
        Ok(Found {
            roles: roles.collect(),
            collections: others.iter().map(|collection| collection.name.clone()).collect(),
            memory: memory.first().map(|collection| collection.name.clone()),
        })
    }

    fn add(&self, name: &str, rule: &str) -> Result<()> {
        // Without a role of this name, so nobody gets other rights by it.
        let change = json!({ "op": "set_role", "name": name, "rule": rule, "expected": null });
        let saved = save_here(&self.0, &json!({ "changes": [change] }), Form::EXACT)?;
        saved.map(drop).map_err(|refusal| refusal.error)
    }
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
    show_browser(start, address, password, 1)
}

/// Tells the process that started this one the address of the page. Only the start page signs people in.
fn show_parent(is_told: &mut bool, address: &str) -> Result<()> {
    *is_told = true;
    tell(&serde_json::json!({ "ok": true, "link": address }))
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
fn show_browser(start: &Path, address: &str, password: &str, databases: usize) -> Result<()> {
    let mut out = io::stdout().lock();
    match databases {
        0 => write!(out, "The start page opens in your browser.")?,
        1 => write!(out, "The database opens in your browser.")?,
        _ => write!(out, "The start page of your {databases} databases opens in your browser.")?,
    }
    writeln!(out, " If it does not, open this file there:\n  {}", start.display())?;
    if !cfg!(target_os = "macos") {
        // Some systems let the browser read only a part of the disk.
        writeln!(out, "Or sign in at {address} with the name {NAME} and the password {password}")?;
    }
    writeln!(out, "Stop it with Ctrl-C.")?;
    open_browser(start.to_owned());
    Ok(())
}

/// Google Chrome comes first, because the app is tested there.
fn open_browser(page: PathBuf) {
    #[cfg(windows)]
    let open = move || {
        // The person sees where the page is.
        let _ = honk_views::explorer::open(&page);
    };
    #[cfg(not(windows))]
    let open = move || {
        let tries: &[&[&str]] = if cfg!(target_os = "macos") {
            &[&["/usr/bin/open", "-a", "Google Chrome"], &["/usr/bin/open"]]
        } else {
            &[&["xdg-open"]]
        };
        for command in tries {
            let mut open = Command::new(command[0]);
            open.args(&command[1..]).arg(&page);
            open.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            if open.status().is_ok_and(|status| status.success()) {
                return;
            }
        }
    };
    // A browser can take long, and it can run until its window closes.
    thread::spawn(open);
}

/// The window of the terminal closed.
#[cfg(windows)]
pub fn hangup() -> impl Future<Output = ()> {
    let close = tokio::signal::windows::ctrl_close();
    async {
        match close {
            Ok(mut close) => drop(close.recv().await),
            Err(_) => std::future::pending().await,
        }
    }
}

/// The window of the Terminal closed.
#[cfg(unix)]
pub fn hangup() -> impl Future<Output = ()> {
    use tokio::signal::unix::{SignalKind, signal};
    let hangup = signal(SignalKind::hangup());
    async {
        match hangup {
            Ok(mut hangup) => drop(hangup.recv().await),
            Err(_) => std::future::pending().await,
        }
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
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn only_this_user_can_read_the_password() {
        let folder = Folder::new(&std::env::temp_dir()).unwrap();
        let page = start_page(&folder, "http://a.localhost:1/", "secret").unwrap();
        #[cfg(unix)]
        {
            let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
            assert_eq!((mode(&folder), mode(&page)), (0o700, 0o600));
        }
        let text = fs::read_to_string(&page).unwrap();
        assert!(text.contains("replace(\"http://a.localhost:1/#web-view=secret\")"), "{text}");
        let path = folder.to_path_buf();
        drop(folder);
        assert!(!path.exists());
    }
}
