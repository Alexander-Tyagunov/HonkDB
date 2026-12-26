//! The dialog that adds a field to an existing collection.
//!
//! It has two pages. The first one is the form. The second one shows what the change does, and who can
//! read and write the new field. Only its button saves something, and only when the change still does
//! exactly what the page shows.

use eframe::egui::{Key, TextEdit, Ui};
use egui_phosphor::regular as icon;
use lobster_core::{
    AddedFields, Catalog, Database, Error, ErrorCode, Field, InputError, Result, RoleChange, Rules,
    Snapshot, Writer,
};

use crate::app::Action;
use crate::grid::with_separators;
use crate::history::BY;
use crate::import_fields::YES_ROLES;
use crate::schema::{Answer, NewField, type_name};
use crate::task::{Task, finished};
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
    /// What the change does. It is there on the second page.
    shown: Option<Summary>,
    /// The person said yes to the roles on the second page.
    is_agreed: bool,
    /// The person said yes to the roles that work again.
    gives_back: bool,
    running: Option<Task<std::result::Result<Outcome, String>>>,
    error: Option<String>,
}

/// The change that the form describes.
#[derive(Clone, PartialEq)]
struct Plan {
    collection: String,
    field: Field,
    /// Its default is the value for the records that are there.
    fill: Rules,
}

/// What a plan does to the database as it is now.
#[derive(Clone, PartialEq)]
struct Summary {
    plan: Plan,
    records: u64,
    added: AddedFields,
    /// The names of the roles that can read and write the collection.
    readers: Vec<String>,
    writers: Vec<String>,
    /// The roles that work again with the new field.
    changed: Vec<RoleChange>,
    /// The schema before the change. A role with another rule needs another yes, also when no name
    /// changes, and so does another collection that has the same name now.
    before: Catalog,
}

enum Outcome {
    /// Nothing is saved. `is_other` is true when the person saw something else before.
    Look {
        now: Box<Summary>,
        is_other: bool,
    },
    Saved,
}

impl Plan {
    /// Makes the change in a transaction, and tells what it does.
    fn run(&self, before: &Snapshot, writer: &mut Writer<'_>) -> Result<Summary> {
        let records = before.count(before.catalog().collection(&self.collection)?)?;
        let value = self.fill.default.clone().map(|value| (self.field.name.clone(), value));
        let fill = value.into_iter().collect();
        let added = writer.add_fields(&self.collection, vec![self.field.clone()], &fill)?;
        let (readers, writers) = writer.catalog().roles_of(&self.collection)?;
        let (changed, before) = (writer.roles_changed()?, before.catalog().clone());
        Ok(Summary { plan: self.clone(), records, added, readers, writers, changed, before })
    }

    fn try_it(&self, db: &Database) -> Result<Summary> {
        db.dry_run(|before, writer| self.run(before, writer))
    }
}

impl Summary {
    /// Saves the change when it still does the same.
    fn save(self, db: &Database) -> Result<Outcome> {
        let mut writer = db.write()?;
        // No one can commit after the first line, so both have the same state.
        let before = db.read()?;
        writer.sign(BY, None);
        let now = self.plan.run(&before, &mut writer)?;
        if now == self {
            writer.commit()?;
            return Ok(Outcome::Saved);
        }
        drop(writer);
        Ok(Outcome::Look { now: Box::new(self.plan.try_it(db)?), is_other: true })
    }
}

impl AddField {
    pub fn new(collection: String) -> Self {
        Self {
            collection,
            new: NewField::new(""),
            default: String::new(),
            fill: String::new(),
            shown: None,
            is_agreed: false,
            gives_back: false,
            running: None,
            error: None,
        }
    }

    #[cfg(test)]
    pub fn is_ready(&self) -> bool {
        self.running.is_none()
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
            let is_idle = self.running.is_none();
            ui.add_enabled_ui(is_idle, |ui| match self.shown.clone() {
                None => self.show_form(ui, catalog, records),
                Some(shown) => self.show_summary(ui, &shown),
            });
            if let Some(error) = &self.error {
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
        if self.running.is_some() {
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

    fn show_summary(&mut self, ui: &mut Ui, shown: &Summary) {
        let p = palette(ui);
        let field = &shown.plan.field;
        let kind = if self.new.has_numbers() {
            crate::schema::NUMBER.to_owned()
        } else {
            type_name(&field.ty)
        };
        ui.label(note("Nothing is saved yet. This is what the change does:", p));
        ui.add_space(8.0);
        ui.label(format!("{} gets the field {} ({kind}).", shown.plan.collection, field.name));
        let filled = shown.added.fields.iter().map(|(_, count)| count).sum::<u64>();
        if filled > 0 {
            let count = records_text(filled);
            ui.label(format!("Value for the {count} that are there: {}", self.fill.trim()));
        } else if shown.records > 0 {
            let count = records_text(shown.records);
            ui.label(format!("The {count} that are there stay empty in this field."));
        }
        for link in &shown.added.second_links {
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
        if !shown.changed.is_empty() {
            ui.add_space(6.0);
            for role in &shown.changed {
                problem(ui, &format!("With this field, {role}."));
            }
            ui.checkbox(&mut self.gives_back, YES_ROLES);
        }
        ui.add_space(8.0);
        if shown.readers.is_empty() {
            ui.label("No role can use this collection, so no role can see the new field.");
            return;
        }
        let names = |roles: &[String]| {
            if roles.is_empty() { "nobody".to_owned() } else { roles.join(", ") }
        };
        ui.label(format!("Roles that can read it: {}", names(&shown.readers)));
        ui.label(format!("Roles that can write it: {}", names(&shown.writers)));
        ui.label(note(
            "A role can use all fields of a collection. Put values that a role must not see in \
             another collection.",
            p,
        ));
        ui.checkbox(&mut self.is_agreed, YES);
    }

    fn show_buttons(&mut self, ui: &mut Ui, db: &Database) {
        let Some(shown) = &self.shown else {
            if button(ui, icon::ARROW_RIGHT, "Continue", Look::Main).clicked() {
                match self.plan() {
                    Ok(plan) => {
                        self.start(ui, db, move |db| {
                            let now = Box::new(plan.try_it(db)?);
                            Ok(Outcome::Look { now, is_other: false })
                        });
                    }
                    Err(error) => self.error = Some(explain(error)),
                }
            }
            return;
        };
        let missing = if !shown.changed.is_empty() && !self.gives_back {
            Some(YES_ROLES)
        } else if !shown.readers.is_empty() && !self.is_agreed {
            Some(YES)
        } else {
            None
        };
        let shown = shown.clone();
        let add = ui.add_enabled_ui(missing.is_none(), |ui| {
            button(ui, icon::CHECK, "Add field", Look::Main)
        });
        let add = add
            .inner
            .on_disabled_hover_text(format!("First select: {}", missing.unwrap_or_default()));
        if add.clicked() {
            self.start(ui, db, move |db| shown.save(db));
        }
        if button(ui, icon::ARROW_LEFT, "Back", Look::Quiet).clicked() {
            self.shown = None;
            self.error = None;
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

    fn start(
        &mut self,
        ui: &Ui,
        db: &Database,
        work: impl FnOnce(&Database) -> Result<Outcome> + Send + 'static,
    ) {
        let db = db.clone();
        self.error = None;
        let work = move || work(&db).map_err(explain);
        self.running = Some(Task::start(ui.ctx(), work));
    }

    fn finish(&mut self) -> Option<Answer> {
        match finished(&mut self.running)? {
            Ok(Outcome::Look { now, is_other }) => {
                // A yes is only for what the person saw.
                (self.is_agreed, self.gives_back) = (false, false);
                self.shown = Some(*now);
                self.error = is_other.then(|| {
                    "The database changed in the meantime, so nothing is saved. This is what the \
                     change does now."
                        .to_owned()
                });
            }
            Ok(Outcome::Saved) => {
                let name = self.new.field.name.trim();
                let message = format!("{} has the field {name} now", self.collection);
                return Some(Answer::Created(vec![Action::Changed(message)]));
            }
            Err(error) => self.error = Some(error),
        }
        None
    }
}

/// The hints of the engine for these errors name operations that this dialog does not have.
fn explain(error: Error) -> String {
    match error {
        Error::Input(error) if error.code == ErrorCode::Required => {
            format!("{}. Write a value for them, or add the field without Required.", error.message)
        }
        Error::Input(error) if error.code == ErrorCode::NameRetired => {
            format!("{}. Programs can still use the old name. Pick another name.", error.message)
        }
        other => other.to_string(),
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
