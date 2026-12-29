//! The page with the user agreement and the license at the first start of the app.
//!
//! The installer for Windows has the same page, and nobody sees it two times. The disk image for the Mac and the archives
//! have no such step, so the app itself asks there. Until the person agrees, the app shows nothing else.

use std::path::PathBuf;

use eframe::egui::{Align, Frame, Layout, Margin, RichText, ScrollArea, Ui, ViewportCommand, vec2};
use egui_phosphor::regular as icon;

use crate::known::{List, lock, write};
use crate::theme::{palette, title};
use crate::ui::{Look, button, card_frame, problem};

/// The page shows both texts without a change.
const AGREEMENT: &str = include_str!("../../../AGREEMENT.txt");
const LICENSE: &str = include_str!("../../../LICENSE");
/// Another agreement or license gets another name, and then the app asks again.
const NAME: &str = "agreement 1, Apache-2.0";
const FILE: &str = "agreement.txt";
const SHORT: [&str; 3] = [
    "You use HonkDB by your own decision and at your own risk. It comes as is, without a warranty of any kind.",
    "Its author and contributors are not responsible for any damage, for example to your data or your infrastructure. You \
     give up claims and legal action against them, to the fullest extent that the law allows.",
    "If you do not agree, quit HonkDB and remove it.",
];

/// The question, until the person agrees.
pub struct License {
    /// `None` when this computer has no folder for it. The app then asks at each start.
    file: Option<PathBuf>,
    error: Option<String>,
}

/// `None` when this person agreed already.
pub fn ask(list: &List) -> Option<License> {
    let file = list.beside(FILE);
    let is_accepted = file
        .as_deref()
        .and_then(|file| std::fs::read(file).ok())
        .is_some_and(|text| text.trim_ascii() == NAME.as_bytes());
    (!is_accepted && !is_installed()).then_some(License { file, error: None })
}

/// The installer for Windows does not go on without the agreement, and puts this program next to the app.
fn is_installed() -> bool {
    cfg!(windows)
        && std::env::current_exe()
            .is_ok_and(|app| app.parent().is_some_and(|dir| dir.join("uninstall.exe").is_file()))
}

impl License {
    /// Returns true when the person agrees and the app remembers it.
    pub fn show(&mut self, ui: &mut Ui) -> bool {
        let p = palette(ui);
        let window = ui.available_rect_before_wrap();
        ui.painter().rect_filled(window, 0.0, p.base);
        let width = (window.width() - 64.0).min(720.0);
        let area = window.shrink2(vec2((window.width() - width) / 2.0, 40.0));
        let mut is_over = false;
        ui.scope_builder(eframe::egui::UiBuilder::new().max_rect(area), |ui| {
            ui.label(title("User agreement", 26.0));
            ui.add_space(8.0);
            for text in SHORT {
                ui.label(RichText::new(text).size(14.0));
                ui.add_space(4.0);
            }
            ui.add_space(8.0);
            // The buttons stay visible in a small window.
            let height = (ui.available_height() - 110.0).max(80.0);
            card_frame(p).inner_margin(Margin::same(14)).show(ui, |ui| {
                ScrollArea::vertical().auto_shrink(false).max_height(height).show(ui, |ui| {
                    for text in [AGREEMENT, "", LICENSE] {
                        ui.label(RichText::new(text.trim_matches('\n')).monospace().size(12.0));
                    }
                });
            });
            ui.add_space(12.0);
            if let Some(error) = &self.error {
                problem(ui, error);
            }
            Frame::NONE.show(ui, |ui| {
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let accept = if self.error.is_none() { "I agree" } else { "Continue" };
                    if button(ui, icon::CHECK, accept, Look::Main).clicked() {
                        is_over = self.accept();
                    }
                    if button(ui, "", "Quit", Look::Ghost).clicked() {
                        ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                    }
                });
            });
        });
        is_over
    }

    /// A full disk must not lock a person out, so after an error the next click goes on.
    fn accept(&mut self) -> bool {
        let Some(file) = &self.file else { return true };
        let result = lock(file).and_then(|_lock| write(file, NAME.as_bytes()));
        let is_first = self.error.is_none();
        match result {
            Err(error) if is_first => {
                self.error = Some(format!(
                    "The app cannot save this: {error}. You can continue, and the app asks again at its next start."
                ));
                false
            }
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;
    use crate::test_dir::TestDir;

    #[test]
    fn the_app_asks_until_the_person_agrees() {
        let dir = TestDir::new("app-license");
        let list = List::at(dir.join("app/databases.json"));
        assert!(ask(&list).unwrap().accept() && ask(&list).is_none());
        for other in [&b""[..], b"agreement 0, Apache-2.0", b"\xff"] {
            std::fs::write(dir.join("app").join(FILE), other).unwrap();
            assert!(ask(&list).is_some(), "{other:?}");
        }
        // Without a place for the answer, it asks each time and still goes on.
        std::fs::write(dir.join("file"), "").unwrap();
        let mut lost = ask(&List::at(dir.join("file/databases.json"))).unwrap();
        assert!(!lost.accept() && lost.error.is_some() && lost.accept());
        assert!(
            LICENSE.contains("Version 2.0, January 2004")
                && LICENSE.contains("8. Limitation of Liability")
        );
    }
}
