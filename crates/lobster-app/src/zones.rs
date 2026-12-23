//! The dialog that sets the time zone of the database.

use eframe::egui::{Id, Modal, ScrollArea, TextEdit, Ui};
use egui_phosphor::regular as icon;
use lobster_core::{Catalog, Database, Zone};

use crate::app::Action;
use crate::history::BY;
use crate::schema::Answer;
use crate::theme::{note, palette, title};
use crate::ui::{Look, button};

/// The most zones in the list. More text in the search shows the others.
const MAX_SHOWN: usize = 60;

#[derive(Default)]
pub struct Zones {
    search: String,
    error: Option<String>,
}

/// The time zone of this computer, or UTC when it does not say.
pub fn local() -> Zone {
    let zone = jiff::tz::TimeZone::try_system().ok();
    zone.and_then(|zone| Zone::find(zone.iana_name()?).ok()).unwrap_or(Zone::UTC)
}

impl Zones {
    pub fn show(&mut self, ui: &Ui, db: &Database, catalog: &Catalog) -> Answer {
        let current = catalog.zone().unwrap_or(Zone::UTC);
        let mut answer = Answer::Open;
        let mut chosen = None;
        let p = palette(ui);
        let modal = Modal::new(Id::unique("time zones")).show(ui.ctx(), |ui| {
            ui.set_width(440.0);
            ui.label(title("Time zone", 20.0));
            ui.label(note(
                "It decides when a day starts: for today(), for the months in charts, and for the \
                 year in automatic numbers. The saved times do not change.",
                p,
            ));
            ui.add_space(8.0);
            let local = local();
            if local != current {
                let text = format!("Use the zone of this computer, {}", local.name());
                if button(ui, icon::DESKTOP, &text, Look::Main).clicked() {
                    chosen = Some(local);
                }
                ui.add_space(8.0);
            }
            let label = ui.label(note("City or region", p));
            let input = TextEdit::singleline(&mut self.search).desired_width(f32::INFINITY);
            ui.add(input).labelled_by(label.id);
            ui.add_space(6.0);
            ScrollArea::vertical().max_height(300.0).auto_shrink([false, true]).show(ui, |ui| {
                let words = self.search.trim().to_lowercase().replace(' ', "_");
                let is_found = |name: &&str| name.to_lowercase().contains(&words);
                let mut names: Vec<_> = Zone::names().filter(is_found).collect();
                names.sort_unstable();
                for name in names.iter().take(MAX_SHOWN) {
                    if ui.selectable_label(*name == current.name(), *name).clicked() {
                        chosen = Zone::find(name).ok();
                    }
                }
                if names.is_empty() {
                    ui.label(note("No zone has this name. Try a large city near you.", p));
                } else if names.len() > MAX_SHOWN {
                    let more = names.len() - MAX_SHOWN;
                    ui.label(note(format!("{more} more: type a part of the name"), p));
                }
            });
            if let Some(error) = &self.error {
                ui.colored_label(p.cooked, error);
            }
            ui.add_space(10.0);
            if button(ui, "", "Done", Look::Ghost).clicked() {
                answer = Answer::Cancelled;
            }
        });
        if let Some(zone) = chosen {
            let saved = db.change(move |writer| {
                writer.sign(BY, None);
                writer.set_zone(zone)
            });
            match saved {
                Ok(()) => {
                    let message = format!("The time zone is {} now", zone.name());
                    return Answer::Created(vec![Action::Changed(message)]);
                }
                Err(error) => self.error = Some(error.to_string()),
            }
        }
        if modal.should_close() { Answer::Cancelled } else { answer }
    }
}
