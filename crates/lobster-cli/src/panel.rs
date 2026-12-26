//! `lobster panel`: one command that opens a database in the web app, for a person at this computer.
//!
//! The database server and the web app run in this one process. Thus the system frees the database when
//! the process ends, also after a crash. The server listens only on a socket in a private folder. The
//! account and its token are in this folder too, so the tokens and the accounts of the database do not
//! work here, and their files stay as they are.

use std::fs::{self, DirBuilder};
use std::io::{self, IsTerminal, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use lobster_core::Database;
use tokio::sync::oneshot;
use zeroize::Zeroizing;

use crate::token::{hex, private, random};
use crate::web::accounts;
use crate::{log, serve, web};

/// The name of the account. The history shows it.
const NAME: &str = "panel";
const DAYS: u16 = 365;

#[derive(clap::Args)]
pub struct Args {
    db: PathBuf,
    /// For another program: open no browser, print one line of JSON, and stop when the standard input
    /// ends
    #[arg(long)]
    app: bool,
}

/// `open` gets the path of the database and the bytes for the page cache.
pub fn run(args: &Args, open: impl FnOnce(&Path, usize) -> Result<Database>) -> Result<ExitCode> {
    if args.app && io::stdout().is_terminal() {
        bail!("--app is for another program, and its output has a password. Leave it out");
    }
    let mut is_told = false;
    match serve_both(args, open, &mut is_told) {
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
    open: impl FnOnce(&Path, usize) -> Result<Database>,
    is_told: &mut bool,
) -> Result<()> {
    web::refuse_root()?;
    let server = serve::Private::open(&args.db, open)?;
    let folder = Folder::new(&std::env::temp_dir())?;
    let password = Zeroizing::new(hex(&random::<16>()?));
    let accounts = folder.0.join(NAME);
    // The accounts are always beside a database, so this file stands for one.
    private().create_new(true).open(&accounts)?;
    accounts::add(&accounts, NAME, "write", DAYS, &password)?;

    let (ready, is_ready) = oneshot::channel();
    let (end, is_end) = oneshot::channel::<()>();
    let (gone, is_gone) = oneshot::channel::<()>();
    let (dir, tokens) = (folder.0.clone(), accounts.clone());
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
        let show = |address: String| {
            let start = folder.start_page(&address, &password)?;
            if args.app {
                *is_told = true;
                return tell(&serde_json::json!({
                    "ok": true, "start": start, "link": address, "name": NAME, "password": *password,
                }));
            }
            show_browser(&start, &address, &password)
        };
        let stop = async {
            tokio::select! {
                () = serve::stop_signal() => {}
                () = hangup() => {}
                () = input_end(), if args.app => {}
                _ = is_gone => {}
            }
        };
        web::run_on_socket(&folder.0, &accounts, show, stop).await
    });
    runtime.shutdown_timeout(Duration::from_secs(1));
    // The web app is gone now, so nobody sends the server a new request.
    drop(end);
    let served = server.join().map_err(|_| anyhow!("the server stopped after a defect"))?;
    log::flush();
    // The end of the server is the reason for the end of the web app.
    served.and(result)
}

fn tell(line: &serde_json::Value) -> Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{line}")?;
    Ok(out.flush()?)
}

/// A new folder that only this user can open. It goes away with this value. After a crash it stays, and
/// nothing accepts its password then.
struct Folder(PathBuf);

impl Folder {
    fn new(parent: &Path) -> Result<Self> {
        // A socket needs a short path.
        let path = parent.join(format!("lobster-{}", hex(&random::<8>()?)));
        DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .with_context(|| format!("cannot make {}", path.display()))?;
        Ok(Self(path))
    }

    /// Writes the page that leads to the app. An address with a password must not be an argument of a
    /// program, because each user of the computer can see these.
    fn start_page(&self, address: &str, password: &str) -> Result<PathBuf> {
        let path = self.0.join("open.html");
        let link = Zeroizing::new(format!("{address}#panel={password}"));
        let page = Zeroizing::new(format!(
            "<!doctype html>\n<meta charset=\"utf-8\">\n<title>LobsterDB</title>\n\
             <meta name=\"referrer\" content=\"no-referrer\">\n\
             <script>location.replace(\"{0}\")</script>\n\
             <p><a href=\"{0}\">Open the database</a></p>\n",
            *link
        ));
        private().create_new(true).open(&path)?.write_all(page.as_bytes())?;
        Ok(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Opens the start page. Google Chrome comes first, because the app is tested there.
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
    let start = start.to_owned();
    // A browser can take long, and it can run until its window closes.
    thread::spawn(move || {
        let tries: &[&[&str]] = if cfg!(target_os = "macos") {
            &[&["/usr/bin/open", "-a", "Google Chrome"], &["/usr/bin/open"]]
        } else {
            &[&["xdg-open"]]
        };
        for command in tries {
            let mut open = Command::new(command[0]);
            open.args(&command[1..]).arg(&start);
            open.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            if open.status().is_ok_and(|status| status.success()) {
                return;
            }
        }
    });
    Ok(())
}

/// The window of the Terminal closed.
async fn hangup() {
    use tokio::signal::unix::{SignalKind, signal};
    match signal(SignalKind::hangup()) {
        Ok(mut hangup) => drop(hangup.recv().await),
        Err(_) => std::future::pending().await,
    }
}

/// The other program closed its end of the pipe, or it is gone.
async fn input_end() {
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

    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn only_this_user_can_read_the_password() {
        let folder = Folder::new(&std::env::temp_dir()).unwrap();
        let page = folder.start_page("http://a.localhost:1/", "secret").unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&folder.0), mode(&page)), (0o700, 0o600));
        let text = fs::read_to_string(&page).unwrap();
        assert!(text.contains("replace(\"http://a.localhost:1/#panel=secret\")"), "{text}");
        let path = folder.0.clone();
        drop(folder);
        assert!(!path.exists());
    }
}
