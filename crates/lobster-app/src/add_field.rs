//! The dialog that adds a field to an existing collection.
//!
//! It has two pages. The first one is the form. The second one shows what the change does, and who can
//! read and write the new field. Only its button saves something, and only when the change still does
//! exactly what the page shows.

use eframe::egui::{Key, TextEdit, Ui};
use egui_phosphor::regular as icon;
use lobster_core::{
    AddedFields, Catalog, Database, Error, ErrorCode, Field, InputError, Result, Rules, Snapshot,
    Writer,
};

use crate::app::Action;
use crate::confirm::{self, Step, Steps, Summary};
use crate::grid::with_separators;
use crate::schema::{Answer, NewField, type_name};
use crate::theme::{note, palette, title};
use crate::ui::{Look, button, dialog, problem};

const YES: &str = "These roles can use the new field";

pub struct AddField {
    collection: String,
    new: NewField,
    /// The text of the default for new records.
    default: String,
    /// The text of the value for the records that are there.
    fill: String,
    /// The person said yes to the roles on the second page.
    is_agreed: bool,
    steps: Steps<Plan>,
}

#[derive(Clone, PartialEq)]
struct Plan {
    collection: String,
    field: Field,
    /// Its default is the value for the records that are there.
    fill: Rules,
}

#[derive(Clone, PartialEq)]
struct Effect {
    records: u64,
    added: AddedFields,
    /// The names of the roles that can read and write the collection.
    readers: Vec<String>,
    writers: Vec<String>,
}

impl confirm::Plan for Plan {
    type Effect = Effect;

    fn run(&self, before: &Snapshot, writer: &mut Writer<'_>) -> Result<Effect> {
        let records = before.count(before.catalog().collection(&self.collection)?)?;
        let value = self.fill.default.clone().map(|value| (self.field.name.clone(), value));
        let fill = value.into_iter().collect();
        let added = writer.add_fields(&self.collection, vec![self.field.clone()], &fill)?;
        let (readers, writers) = writer.catalog().roles_of(&self.collection)?;
        Ok(Effect { records, added, readers, writers })
    }

    fn explain(error: Error) -> String {
        match error {
            Error::Input(error) if error.code == ErrorCode::Required => format!(
                "{}. Write a value for them, or add the field without Required.",
                error.message
            ),
            Error::Input(error) if error.code == ErrorCode::NameRetired => format!(
                "{}. Programs can still use the old name. Pick another name.",
                error.message
            ),
            other => other.to_string(),
        }
    }
}

impl AddField {
    pub fn new(collection: String) -> Self {
        Self {
            collection,
            new: NewField::new(""),
            default: String::new(),
            fill: String::new(),
            is_agreed: false,
            steps: Steps::new(),
        }
    }

    #[cfg(test)]
    pub fn is_ready(&self) -> bool {
        !self.steps.is_running()
    }

    pub fn show(&mut self, ui: &Ui, db: &Database, snapshot: &Snapshot) -> Answer {
        let catalog = snapshot.catalog();
        let Ok(schema) = catalog.collection(&self.collection) else { return Answer::Cancelled };
        if let Some(answer) = self.finish() {
            return answer;
        }
        let records = snapshot.count(schema).unwrap_or_default();
        let mut answer = Answer::Open;
        dialog(ui.ctx(), "add field").show(ui.ctx(), |ui| {
            ui.set_width(560.0);
            ui.label(title(format!("New field in {}", self.collection), 20.0));
            let is_idle = !self.steps.is_running();
            ui.add_enabled_ui(is_idle, |ui| match self.steps.shown.clone() {
                None => self.show_form(ui, catalog, records),
                Some(shown) => self.show_summary(ui, &shown),
            });
            if let Some(error) = &self.steps.error {
                ui.add_space(6.0);
                problem(ui, error);
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if !is_idle {
                    ui.spinner();
                    ui.label("Working on the records");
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
        // A click next to the dialog does not close it, because it would lose the texts.
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            answer = Answer::Cancelled;
        }
        answer
    }

    fn show_form(&mut self, ui: &mut Ui, catalog: &Catalog, records: u64) {
        let p = palette(ui);
        ui.label(note("The new field is the last one. You cannot remove a field yet.", p));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let label = ui.label("Name");
            let name = TextEdit::singleline(&mut self.new.field.name).hint_text("phone");
            ui.add(name.desired_width(180.0)).labelled_by(label.id);
            self.new.show_type(ui, 0, catalog);
        });
        self.new.show_details(ui);
        ui.horizontal(|ui| {
            let field = &mut self.new.field;
            ui.checkbox(&mut field.required, "Required")
                .on_hover_text("Each record must have a value");
            ui.checkbox(&mut field.unique, "Unique")
                .on_hover_text("Two records cannot have the same value");
            ui.checkbox(&mut field.indexed, "Index")
                .on_hover_text("An index makes filters and sorts on this field fast");
        });
        if self.new.can_have_value() {
            ui.add_space(6.0);
            // Two records with the same default would not be unique.
            if !self.new.field.unique {
                input(ui, "Default for new records", &mut self.default, "none");
            }
            if records > 0 {
                let label = format!("Value for the {}", records_text(records));
                input(ui, &label, &mut self.fill, "empty");
                ui.label(note(
                    "The records that are there stay empty in the new field without this value. They \
                     do not get the default.",
                    p,
                ));
            }
        } else if records > 0 {
            let text = if self.new.has_numbers() {
                "The records that are there stay without a number. New records get one."
            } else {
                "The records that are there are empty in the new field."
            };
            ui.label(note(text, p));
        }
    }

    fn show_summary(&mut self, ui: &mut Ui, shown: &Summary<Plan>) {
        let p = palette(ui);
        let (field, effect) = (&shown.plan.field, &shown.effect);
        let kind = if self.new.has_numbers() {
            crate::schema::NUMBER.to_owned()
        } else {
            type_name(&field.ty)
        };
        ui.label(note("Nothing is saved yet. This is what the change does:", p));
        ui.add_space(8.0);
        ui.label(format!("{} gets the field {} ({kind}).", shown.plan.collection, field.name));
        let filled = effect.added.fields.iter().map(|(_, count)| count).sum::<u64>();
        if filled > 0 {
            let count = records_text(filled);
            ui.label(format!("Value for the {count} that are there: {}", self.fill.trim()));
        } else if effect.records > 0 {
            let count = records_text(effect.records);
            ui.label(format!("The {count} that are there stay empty in this field."));
        }
        for link in &effect.added.second_links {
            let (from, target, instead) = (&link.collection, &link.target, &link.instead);
            ui.add_space(6.0);
            problem(
                ui,
                &format!(
                    "This is the second link from {from} to {target}. Queries with has({from}) stop \
                     working, also in other programs. Write {instead} in them."
                ),
            );
        }
        let has_default = field.default.is_some() || field.default_expression.is_some();
        if field.required && !has_default && field.auto.is_none() {
            ui.add_space(6.0);
            problem(
                ui,
                "The field is required and has no default. A program that adds records without it \
                 gets an error from now on. Go back to give it a default.",
            );
        }
        self.steps.ask_roles(ui, "this field");
        ui.add_space(8.0);
        if effect.readers.is_empty() {
            ui.label("No role can use this collection, so no role can see the new field.");
            return;
        }
        let names = |roles: &[String]| {
            if roles.is_empty() { "nobody".to_owned() } else { roles.join(", ") }
        };
        ui.label(format!("Roles that can read it: {}", names(&effect.readers)));
        ui.label(format!("Roles that can write it: {}", names(&effect.writers)));
        ui.label(note(
            "A role can use all fields of a collection. Put values that a role must not see in \
             another collection.",
            p,
        ));
        ui.checkbox(&mut self.is_agreed, YES);
    }

    fn show_buttons(&mut self, ui: &mut Ui, db: &Database) {
        let Some(shown) = &self.steps.shown else {
            if button(ui, icon::ARROW_RIGHT, "Continue", Look::Main).clicked() {
                self.steps.look(ui, db, self.plan());
            }
            return;
        };
        let has_yes = shown.effect.readers.is_empty() || self.is_agreed;
        let missing = self.steps.missing().or((!has_yes).then_some(YES));
        let add = ui.add_enabled_ui(missing.is_none(), |ui| {
            button(ui, icon::CHECK, "Add field", Look::Main)
        });
        let add = add
            .inner
            .on_disabled_hover_text(format!("First select: {}", missing.unwrap_or_default()));
        if add.clicked() {
            self.steps.save(ui, db);
        }
        if button(ui, icon::ARROW_LEFT, "Back", Look::Quiet).clicked() {
            self.steps.back();
        }
    }

    /// Reads the form.
    fn plan(&self) -> Result<Plan> {
        let mut field = self.new.finish()?;
        field.name = field.name.trim().to_owned();
        let mut fill = Rules::default();
        if self.new.can_have_value() {
            let mut rules = field.rules();
            let default = if field.unique { "" } else { &self.default };
            rules.read_default(default, &field.ty);
            (field.default, field.default_expression) = (rules.default, rules.default_expression);
            fill.read_default(&self.fill, &field.ty);
            if fill.default_expression.is_some() {
                let error = "the value for the records that are there cannot be an expression";
                return Err(InputError::new(error)
                    .code(ErrorCode::InvalidValue)
                    .hint("write a value. For a date, today() is also possible")
                    .into());
            }
        }
        Ok(Plan { collection: self.collection.clone(), field, fill })
    }

    fn finish(&mut self) -> Option<Answer> {
        match self.steps.finish()? {
            Step::Look => {
                self.is_agreed = false;
                None
            }
            Step::Saved => {
                let name = self.new.field.name.trim();
                let message = format!("{} has the field {name} now", self.collection);
                Some(Answer::Created(vec![Action::Changed(message)]))
            }
        }
    }
}

fn records_text(count: u64) -> String {
    match count {
        1 => "1 record".to_owned(),
        n => format!("{} records", with_separators(&n.to_string())),
    }
}

fn input(ui: &mut Ui, label: &str, text: &mut String, hint: &str) {
    ui.horizontal(|ui| {
        let label = ui.label(label);
        ui.add(TextEdit::singleline(text).hint_text(hint).desired_width(220.0))
            .labelled_by(label.id);
    });
}
