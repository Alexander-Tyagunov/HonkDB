//! The start page of the Web view, with the same saved connections as this app. It has no database of this app, so
//! nothing closes here. It ends with the app.

use std::process::ChildStdout;

use eframe::egui::Ui;

use super::{Programs, Server, start, wait_for_end};
use crate::task::{Task, finished};

const OPEN: &str =
    "Your saved connections are open in the browser. The page works until you close this app.";

#[derive(Default)]
pub struct StartPage {
    starting: Option<Task<Result<(Server, ChildStdout), String>>>,
    server: Option<Server>,
    /// Ends when the program ends.
    running: Option<Task<()>>,
    opening: Option<Task<Result<(), String>>>,
}

impl StartPage {
    /// Starts the page, or shows the one that runs.
    pub fn open(&mut self, ui: &Ui, programs: &Programs) {
        if self.server.is_some() {
            self.show(ui, programs);
        } else if self.starting.is_none() {
            let honk = programs.honk.clone();
            self.starting = Some(Task::start(ui.ctx(), move || start(&honk, None)));
        }
    }

    fn show(&mut self, ui: &Ui, programs: &Programs) {
        let Some(server) = &self.server else { return };
        let (page, browser) = (server.access.start.clone(), programs.browser);
        self.opening = Some(Task::start(ui.ctx(), move || {
            browser(&page).map_err(|error| format!("Cannot open the browser: {error}."))
        }));
    }

    /// Returns what the person must know, and whether it is an error.
    pub fn poll(&mut self, ui: &Ui, programs: &Programs) -> Option<(String, bool)> {
        if finished(&mut self.running).is_some() {
            self.server = None;
        }
        match finished(&mut self.starting) {
            Some(Ok((server, output))) => {
                self.server = Some(server);
                self.running = Some(Task::start(ui.ctx(), move || wait_for_end(output)));
                self.show(ui, programs);
            }
            Some(Err(error)) => return Some((error, true)),
            None => {}
        }
        finished(&mut self.opening).map(|opened| match opened {
            Ok(()) => (OPEN.to_owned(), false),
            Err(error) => (error, true),
        })
    }
}
