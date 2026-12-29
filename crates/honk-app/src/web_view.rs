//! The Web view: the web app for the database that was open here.
//!
//! One program at a time can have the file open. The app thus closes the database, and
//! `honk web-view` has it until the person selects Stop. That program also stops when its input
//! closes, so it never keeps the file after the end of this app.

use std::fs;
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::process::Command;
use std::process::{Child, ChildStdout, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use eframe::egui::{CentralPanel, Frame, Margin, RichText, Ui};
use egui_phosphor::regular as icon;
use honk_core::{Database, Error, StoreError};
use serde_json::Value as Json;

use crate::known::List;
use crate::program;
use crate::ring::Ring;
use crate::task::{Task, finished};
use crate::theme::{palette, title};
use crate::ui::{Look, button, card, problem};
use crate::vault::Vault;

mod home;
pub use home::StartPage;

/// A query of this app can still have the file open for this time.
const LAST_QUERY: Duration = Duration::from_secs(10);
/// The program finishes its last request, which can take 45 seconds.
const LAST_REQUEST: Duration = Duration::from_secs(60);
/// The answer is one short line. More comes from another program.
const LONGEST_ANSWER: u64 = 64 * 1024;
const ENDED: &str = "The Web view stopped, so the database is open here again.";

/// The programs that the Web view needs. The tests have others.
#[derive(Clone)]
pub struct Programs {
    pub honk: PathBuf,
    /// Opens a page of this computer in the browser.
    pub browser: fn(&Path) -> io::Result<()>,
    /// The key ring of this person, for all windows of the app.
    pub ring: Ring,
    /// The tokens of the saved connections.
    pub vault: Vault,
    /// The list of the saved connections.
    pub list: List,
}

impl Default for Programs {
    /// The installers put `honk` next to the app.
    fn default() -> Self {
        let app = std::env::current_exe().and_then(fs::canonicalize).unwrap_or_default();
        let name = format!("honk{}", std::env::consts::EXE_SUFFIX);
        Self {
            honk: app.with_file_name(name),
            browser,
            ring: Ring::default(),
            vault: Vault::default(),
            list: List::default(),
        }
    }
}

pub struct WebView {
    pub path: PathBuf,
    browser: fn(&Path) -> io::Result<()>,
    starting: Option<Task<Result<(Server, ChildStdout), String>>>,
    server: Option<Server>,
    /// Ends when the program ends.
    running: Option<Task<()>>,
    opening: Option<Task<Result<(), String>>>,
    stopping: Option<Task<()>>,
    /// The program stopped, and nobody asked for it.
    has_ended: bool,
    /// Why there is no Web view, or no page.
    error: Option<String>,
}

/// The program that has the database. It stops when its input closes, also without `stop`.
struct Server {
    child: Child,
    access: Access,
}

/// What the person needs to sign in. It is valid until the program stops.
#[derive(Clone)]
struct Access {
    /// A private page that signs the person in. Other people on this computer can see the arguments
    /// of a program, so only the path of the page goes to the browser.
    start: PathBuf,
    /// The address, without the password.
    link: String,
    name: String,
    password: String,
}

/// The app must open the database again, and show this message.
pub struct Closed(pub Option<String>);

impl WebView {
    /// Starts the Web view. The caller has closed the database.
    pub fn start(ui: &Ui, path: PathBuf, programs: &Programs) -> Self {
        let (honk, database) = (programs.honk.clone(), path.clone());
        let starting = Task::start(ui.ctx(), move || start(&honk, Some(&database)));
        Self {
            path,
            browser: programs.browser,
            starting: Some(starting),
            server: None,
            running: None,
            opening: None,
            stopping: None,
            has_ended: false,
            error: None,
        }
    }

    /// Follows the program, also while the window shows another database.
    pub fn poll(&mut self, ui: &Ui) -> Option<Closed> {
        match finished(&mut self.starting) {
            Some(Ok((server, output))) => {
                self.server = Some(server);
                self.running = Some(Task::start(ui.ctx(), move || wait_for_end(output)));
                self.open_page(ui);
            }
            Some(Err(error)) => self.error = Some(error),
            None => {}
        }
        if let Some(Err(error)) = finished(&mut self.opening) {
            self.error = Some(error);
        }
        if finished(&mut self.stopping).is_some() {
            return Some(Closed(self.has_ended.then(|| ENDED.into())));
        }
        if finished(&mut self.running).is_some() {
            self.has_ended = true;
            self.stop(ui);
        }
        None
    }

    pub fn show(&mut self, ui: &mut Ui) -> Option<Closed> {
        let p = palette(ui);
        ui.painter().rect_filled(ui.available_rect_before_wrap(), 0.0, p.base);
        let frame = Frame::new().inner_margin(Margin::symmetric(72, 96));
        CentralPanel::default().frame(frame).show(ui, |ui| self.show_card(ui)).inner
    }

    fn show_card(&mut self, ui: &mut Ui) -> Option<Closed> {
        let p = palette(ui);
        let muted = |text: &str| RichText::new(text).color(p.muted);
        let name = self.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let mut closed = None;
        card(ui, |ui| {
            ui.set_max_width(560.0);
            let Some(access) = self.server.as_ref().map(|server| server.access.clone()) else {
                if let Some(error) = &self.error {
                    ui.label(title("The Web view did not start", 24.0));
                    problem(ui, error);
                    ui.add_space(10.0);
                    if button(ui, icon::ARROW_LEFT, "Back to the database", Look::Main).clicked() {
                        closed = Some(Closed(None));
                    }
                } else {
                    let is_starting = self.starting.is_some();
                    let text = if is_starting { "The Web view starts" } else { "It stops" };
                    ui.label(title(text, 24.0));
                    ui.label(muted(&name));
                    ui.spinner();
                }
                return;
            };
            ui.label(title("The Web view is open", 24.0));
            ui.label(muted(&name));
            ui.add_space(8.0);
            ui.label(
                "It is in your browser, and only this computer can reach it. The database is \
                 closed here until you select Stop.",
            );
            if let Some(error) = &self.error {
                ui.add_space(8.0);
                problem(ui, error);
            }
            ui.add_space(8.0);
            let sign_in = format!(
                "If the page does not open, go to {} and sign in as {}.",
                access.link, access.name
            );
            ui.label(muted(&sign_in));
            ui.add_space(12.0);
            ui.horizontal_wrapped(|ui| {
                if button(ui, icon::STOP, "Stop", Look::Main).clicked() {
                    self.stop(ui);
                }
                if button(ui, icon::COPY, "Copy password", Look::Quiet).clicked() {
                    ui.ctx().copy_text(access.password);
                }
                ui.add_enabled_ui(self.opening.is_none(), |ui| {
                    if button(ui, icon::BROWSER, "Open the page again", Look::Quiet).clicked() {
                        self.open_page(ui);
                    }
                });
            });
        });
        closed
    }

    fn open_page(&mut self, ui: &Ui) {
        let Some(server) = &self.server else { return };
        self.error = None;
        let (page, browser) = (server.access.start.clone(), self.browser);
        self.opening = Some(Task::start(ui.ctx(), move || {
            browser(&page).map_err(|e| format!("Cannot open the browser: {e}."))
        }));
    }

    fn stop(&mut self, ui: &Ui) {
        let Some(server) = self.server.take() else { return };
        (self.running, self.opening, self.error) = Default::default();
        self.stopping = Some(Task::start(ui.ctx(), move || stop(server.child)));
    }

    #[cfg(all(test, unix))]
    pub fn is_ready(&self) -> bool {
        self.starting.is_none() && self.opening.is_none() && self.stopping.is_none()
    }
}

/// Closes the input, which stops the program, and waits until it has closed the file.
fn stop(mut child: Child) {
    drop(child.stdin.take());
    let end = Instant::now() + LAST_REQUEST;
    while matches!(child.try_wait(), Ok(None)) {
        if Instant::now() > end {
            // The end of a process also frees its file.
            let _ = child.kill();
            let _ = child.wait();
            return;
        }
        sleep(Duration::from_millis(20));
    }
}

/// Without a database, the program shows the start page.
fn start(honk: &Path, database: Option<&Path>) -> Result<(Server, ChildStdout), String> {
    let mut command = program::quiet(honk);
    command.arg("web-view");
    if let Some(database) = database {
        wait_until_free(database)?;
        // A relative path can start with a hyphen.
        command.arg(std::path::absolute(database).map_err(|e| e.to_string())?);
    }
    let mut child = command
        .arg("--app")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        // Only the log goes there.
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Cannot start {}: {e}. Install HonkDB again.", honk.display()))?;
    let output = child.stdout.take().expect("the output is a pipe");
    match read_answer(output) {
        Ok((access, output)) => Ok((Server { child, access }, output)),
        Err(error) => {
            stop(child);
            Err(error)
        }
    }
}

/// Waits for the last query of this app, which can still have the file open.
fn wait_until_free(database: &Path) -> Result<(), String> {
    let end = Instant::now() + LAST_QUERY;
    loop {
        match Database::open(database) {
            Ok(_) => return Ok(()),
            Err(Error::Store(StoreError::Locked)) if Instant::now() < end => {
                sleep(Duration::from_millis(50));
            }
            Err(error) => return Err(error.to_string()),
        }
    }
}

fn read_answer(output: ChildStdout) -> Result<(Access, ChildStdout), String> {
    // The program prints one line, so the reader has no bytes after it.
    let mut reader = BufReader::new(output.take(LONGEST_ANSWER));
    let mut line = String::new();
    reader.read_line(&mut line).map_err(|e| format!("The Web view gave no answer: {e}"))?;
    Ok((parse(&line)?, reader.into_inner().into_inner()))
}

/// Reads `{"ok":true,"start":…,"link":…,"name":…,"password":…}` or `{"ok":false,"error":…}`.
fn parse(line: &str) -> Result<Access, String> {
    // No error here shows the line, because it can have the password.
    let answer: Json = serde_json::from_str(line).unwrap_or_default();
    let text = |name: &str| answer[name].as_str().map(str::to_owned);
    let access = || {
        let start = text("start").map(PathBuf::from).filter(|path| path.is_absolute())?;
        let (link, name) = (text("link")?, text("name")?);
        Some(Access { start, link, name, password: text("password")? })
    };
    if answer["ok"] == true
        && let Some(access) = access()
    {
        return Ok(access);
    }
    let unknown = "The Web view gave no answer that this app knows. Install HonkDB again.";
    Err(text("error").unwrap_or_else(|| unknown.into()))
}

fn wait_for_end(mut output: ChildStdout) {
    // An error is an end too.
    let _ = io::copy(&mut output, &mut io::sink());
}

/// Opens a page in Chrome, or in the browser of the system when there is no Chrome.
#[cfg(target_os = "macos")]
fn browser(page: &Path) -> io::Result<()> {
    let open = || Command::new("/usr/bin/open");
    let chrome = open().args(["-a", "Google Chrome"]).arg(page).stderr(Stdio::null()).status()?;
    if chrome.success() { Ok(()) } else { check(open().arg(page).status()?) }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn browser(page: &Path) -> io::Result<()> {
    check(Command::new("xdg-open").arg(page).status()?)
}

#[cfg(windows)]
fn browser(page: &Path) -> io::Result<()> {
    honk_views::explorer::open(page)
}

#[cfg(unix)]
fn check(status: std::process::ExitStatus) -> io::Result<()> {
    if status.success() { Ok(()) } else { Err(io::Error::other("no browser took the page")) }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::parse;

    #[test]
    fn an_answer_has_all_parts_or_gives_its_error() {
        // An absolute path starts with a drive on Windows.
        let start = if cfg!(windows) { "C:/a/open.html" } else { "/a/open.html" };
        let good = |start| {
            format!(
                r#"{{"ok":true,"start":"{start}","link":"http://a.localhost:9/","name":"web-view","password":"p\"q"}}"#
            )
        };
        assert_eq!(parse(&good(start)).ok().unwrap().password, "p\"q");
        assert!(parse(&good("a/open.html")).is_err());
        let error = |line| parse(line).err().unwrap();
        assert_eq!(error(r#"{"ok":false,"error":"It is busy."}"#), "It is busy.");
        for line in [
            "",
            "secret",
            "[1]",
            r#"{"ok":true,"link":"http://a.localhost/","name":"secret","password":"secret"}"#,
        ] {
            let error = error(line);
            assert!(error.contains("Install HonkDB again") && !error.contains("secret"), "{line}");
        }
    }
}
