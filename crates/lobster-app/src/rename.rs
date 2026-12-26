//! The dialog that gives a collection or one of its fields another name.
//!
//! Links and saved rules get the new name with it. The second page lists them before anything is saved.

use eframe::egui::{ComboBox, Key, TextEdit, Ui};
use egui_phosphor::regular as icon;
use lobster_core::{Collection, Database, Error, ErrorCode, Renamed, Result, Snapshot, Writer};

use crate::app::Action;
use crate::confirm::{self, Step, Steps, Summary};
use crate::schema::Answer;
use crate::theme::{note, palette, title};
use crate::ui::{Look, button, dialog, problem};

pub struct Rename {
    plan: Plan,
    steps: Steps<Plan>,
}

#[derive(Clone, PartialEq)]
struct Plan {
    collection: String,
    /// `None` renames the collection.
    field: Option<String>,
    to: String,
}

impl confirm::Plan for Plan {
    type Effect = Renamed;

    fn run(&self, _: &Snapshot, writer: &mut Writer<'_>) -> Result<Renamed> {
        let to = self.to.trim();
        match &self.field {
            Some(field) => writer.rename_field(&self.collection, field, to),
            None => writer.rename_collection(&self.collection, to),
        }
    }

    fn explain(error: Error) -> String {
        match error {
            Error::Input(error) if error.code == ErrorCode::NameRetired => format!(
                "{}. Programs can still use the old name. Pick another name.",
                error.message
            ),
            other => other.to_string(),
        }
    }
}

impl Rename {
    pub fn new(collection: String) -> Self {
        let plan = Plan { collection, field: None, to: String::new() };
        Self { plan, steps: Steps::new() }
    }

    #[cfg(test)]
    pub fn is_ready(&self) -> bool {
        !self.steps.is_running()
    }

    pub fn show(&mut self, ui: &Ui, db: &Database, snapshot: &Snapshot) -> Answer {
        // A saved rename can be in the snapshot already, so this comes before the search for the name.
        if let Some(Step::Saved) = self.steps.finish() {
            let Plan { collection, field, to } = self.plan.clone();
            let to = to.trim().to_owned();
            let old = field.clone().unwrap_or_else(|| collection.clone());
            let message = format!("{old} has the name {to} now");
            let now = if field.is_some() { collection.clone() } else { to };
            let renamed = Action::Renamed { collection, now };
            return Answer::Created(vec![renamed, Action::Changed(message)]);
        }
        let is_idle = !self.steps.is_running();
        let schema = snapshot.catalog().collection(&self.plan.collection);
        // After a fault, the new name can be there already. The person must still read what happened.
        if schema.is_err() && is_idle && self.steps.error.is_none() {
            return Answer::Cancelled;
        }
        let mut answer = Answer::Open;
        dialog(ui.ctx(), "rename").show(ui.ctx(), |ui| {
            ui.set_width(560.0);
            ui.label(title(format!("Rename in {}", self.plan.collection), 20.0));
            ui.add_enabled_ui(is_idle, |ui| match (self.steps.shown.clone(), schema) {
                (Some(shown), _) => self.show_summary(ui, &shown),
                (None, Ok(schema)) => self.show_form(ui, schema),
                (None, Err(_)) => {}
            });
            if let Some(error) = &self.steps.error {
                ui.add_space(6.0);
                problem(ui, error);
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if !is_idle {
                    ui.spinner();
                    ui.label("Reading the rules");
                    return;
                }
                self.show_buttons(ui, db);
                if button(ui, "", "Cancel", Look::Ghost).clicked() {
                    answer = Answer::Cancelled;
                }
            });
        });
        // The answer of the other thread must arrive, also when it is an error.
        if self.steps.is_running() {
            return Answer::Open;
        }
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            answer = Answer::Cancelled;
        }
        answer
    }

    fn show_form(&mut self, ui: &mut Ui, schema: &Collection) {
        let text = "Links and saved rules get the new name too. Records do not change.";
        ui.label(note(text, palette(ui)));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let whole = format!("The collection {}", schema.name);
            let field = &mut self.plan.field;
            let label = ui.label("Rename");
            let shown = field.clone().unwrap_or_else(|| whole.clone());
            let picker = ComboBox::from_id_salt("rename what").width(240.0).selected_text(shown);
            let picker = picker.show_ui(ui, |ui| {
                ui.selectable_value(field, None, whole);
                // The fields of the memory of agents have fixed names.
                if schema.memory {
                    return;
                }
                let stored = schema.fields.iter().map(|field| &field.name);
                for name in stored.chain(schema.computed.iter().map(|field| &field.name)) {
                    ui.selectable_value(field, Some(name.clone()), name);
                }
            });
            picker.response.labelled_by(label.id);
        });
        ui.horizontal(|ui| {
            let label = ui.label("New name");
            let name = TextEdit::singleline(&mut self.plan.to).desired_width(240.0);
            ui.add(name).labelled_by(label.id);
        });
    }

    fn show_summary(&mut self, ui: &mut Ui, shown: &Summary<Plan>) {
        let p = palette(ui);
        let Renamed { collection, field, to, rules, links, roles_not_changed, is_first, .. } =
            &shown.effect;
        ui.label(note("Nothing is saved yet. This is what the change does:", p));
        ui.add_space(8.0);
        ui.label(match field {
            Some(field) => format!("The field {field} of {collection} gets the name {to}."),
            None => format!("The collection {collection} gets the name {to}."),
        });
        if *links > 0 {
            ui.label(format!("Link fields that get the new name: {links}"));
        }
        if !rules.is_empty() {
            ui.label("Rules that get the new name:");
            eframe::egui::ScrollArea::vertical().max_height(140.0).show(ui, |ui| {
                for rule in rules {
                    ui.label(note(rule, p));
                }
            });
        }
        for role in roles_not_changed {
            ui.add_space(6.0);
            let text = "does not work and keeps its text, which can have the old name. Correct it \
                        in Rules.";
            problem(ui, &format!("The role {role} {text}"));
        }
        self.steps.ask_roles(ui, "this name");
        ui.add_space(8.0);
        ui.label(
            "Programs, import recipes, published frames and saved queries keep the old name and get \
             an error. Correct them yourself. The messages of checks also keep it.",
        );
        if *is_first {
            ui.label(note(
                "This is the first old name in the file. LobsterDB 0.2.0 and older cannot open the \
                 file afterwards.",
                p,
            ));
        }
    }

    fn show_buttons(&mut self, ui: &mut Ui, db: &Database) {
        if self.steps.shown.is_none() {
            if button(ui, icon::ARROW_RIGHT, "Continue", Look::Main).clicked() {
                self.steps.look(ui, db, Ok(self.plan.clone()));
            }
            return;
        }
        let missing = self.steps.missing();
        let save = ui.add_enabled_ui(missing.is_none(), |ui| {
            button(ui, icon::CHECK, "Save the new name", Look::Main)
        });
        let hint = format!("First select: {}", missing.unwrap_or_default());
        if save.inner.on_disabled_hover_text(hint).clicked() {
            self.steps.save(ui, db);
        }
        if button(ui, icon::ARROW_LEFT, "Back", Look::Quiet).clicked() {
            self.steps.back();
        }
    }
}
