//! Prepares a live frame: a chart in the page of a website that reads new numbers again and again.
//!
//! The app publishes nothing. It writes a file with the settings, and shows the command with which
//! the owner checks and publishes it.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use eframe::egui::{Label, RichText, TextEdit, Ui};
use egui_phosphor::regular as icon;
use lobster_plot::{Framed, Kind, Prepared, REFRESH, prepared_name, publish_command};

use crate::share;
use crate::theme::{note, palette};
use crate::ui::{Look, button, caption, problem};

/// `lobster frames publish` has the same limit.
const MOST_TITLE: usize = 120;

/// The form in the export dialog.
pub struct FrameForm {
    pub prepared: Prepared,
    /// The command for the file that is there.
    command: Option<String>,
    error: Option<String>,
}

impl FrameForm {
    pub fn new(title: &str, shows: Framed) -> Self {
        let title = title.chars().filter(|c| !c.is_control()).take(MOST_TITLE).collect();
        let (website, refresh_minutes) = (String::new(), 60);
        let prepared = Prepared { title, shows, website, refresh_minutes, is_rounded: false };
        Self { prepared, command: None, error: None }
    }

    /// Returns `true` when the person closes the dialog.
    pub fn show(&mut self, ui: &mut Ui) -> bool {
        let p = palette(ui);
        ui.label(
            "A chart in the page of your website that reads new numbers again and again. This step \
             publishes nothing. It writes a file with these settings, without numbers.",
        );
        ui.label(note("Live frames work only on this computer, with macOS or Linux.", p));
        ui.add_space(6.0);
        if let Some(command) = &self.command {
            caption(
                ui,
                "The file is in your folder for downloads. Check and publish it in a terminal",
            );
            ui.add(Label::new(RichText::new(command).monospace()).wrap());
            ui.label(note(
                "The command shows what other people will see, and asks before it publishes. It \
                 needs a running lobster serve, and a token that can only read.",
                p,
            ));
            ui.add_space(12.0);
            return ui
                .horizontal(|ui| {
                    if button(ui, icon::COPY, "Copy the command", Look::Main).clicked() {
                        ui.ctx().copy_text(command.clone());
                    }
                    button(ui, "", "Close", Look::Ghost).clicked()
                })
                .inner;
        }
        self.show_settings(ui);
        if let Some(error) = &self.error {
            problem(ui, error);
        }
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            let can_prepare = [&self.prepared.title, &self.prepared.website]
                .iter()
                .all(|text| !text.trim().is_empty());
            let prepare = ui.add_enabled_ui(can_prepare, |ui| {
                button(ui, icon::BROADCAST, "Prepare the file", Look::Main).clicked()
            });
            if prepare.inner {
                self.prepare();
            }
            button(ui, "", "Cancel", Look::Ghost).clicked()
        })
        .inner
    }

    fn show_settings(&mut self, ui: &mut Ui) {
        let Prepared { title, shows, website, refresh_minutes, is_rounded } = &mut self.prepared;
        caption(ui, "Title that other people see");
        ui.add(TextEdit::singleline(title).char_limit(MOST_TITLE).desired_width(f32::INFINITY));
        caption(ui, "The one website that can show it");
        let input = TextEdit::singleline(website).hint_text("https://shop.example");
        ui.add(input.desired_width(f32::INFINITY));
        caption(ui, "New numbers");
        ui.horizontal_wrapped(|ui| {
            for (minutes, text) in REFRESH {
                ui.radio_value(refresh_minutes, minutes, text);
            }
        });
        match shows {
            Framed::Plot { plot, has_blocks } => {
                if plot.kind == Kind::Heatmap {
                    ui.checkbox(has_blocks, "Show the table as blocks in 3D");
                }
                ui.checkbox(is_rounded, "Show only two digits of each number");
                if matches!(plot.kind, Kind::Scatter { .. }) {
                    problem(ui, "Each point is one record, so readers see single records.");
                } else {
                    let text = "Groups with fewer than 5 records go into Other, or are not shown.";
                    ui.label(note(text, palette(ui)));
                }
            }
            Framed::Records { .. } => {
                problem(ui, "Each point is one record, so readers see single records.");
            }
        }
    }

    fn prepare(&mut self) {
        let folder = std::env::home_dir().map(|home| home.join("Downloads"));
        let result = match folder.filter(|folder| folder.is_dir()) {
            Some(folder) => self.write(&folder),
            None => Err("There is no folder for downloads in your home folder.".to_owned()),
        };
        self.error = result.err();
    }

    /// Writes the file into `folder`. Its name has nothing from the database, because it is a part of
    /// the command.
    pub fn write(&mut self, folder: &Path) -> Result<(), String> {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e| e.to_string())?;
        let name = prepared_name(stamp.as_secs());
        let path = folder.join(format!("{name}.json"));
        if path.exists() {
            return Err("Wait one second, and try again.".to_owned());
        }
        share::write(&path, self.prepared.json().as_bytes())?;
        self.command = Some(publish_command(&name));
        Ok(())
    }
}
