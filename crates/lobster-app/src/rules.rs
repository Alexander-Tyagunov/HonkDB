//! The dialog for the rules of an existing collection: types, required and unique fields, checks,
//! defaults and computed fields.

use eframe::egui::{Grid, Key, ScrollArea, TextEdit, Ui};
use egui_phosphor::regular as icon;
use lobster_core::{
    Catalog, Check, Collection, Computed, Database, Field, Role, Schedule, Trigger,
};

use crate::app::Action;
use crate::history::BY;
use crate::retype::Retype;
use crate::schema::Answer;
use crate::task::{CHANGE_FAULT, Task, finished};
use crate::theme::{note, palette, title};
use crate::ui::{Look, button, dialog, icon_button, problem, tabs};

/// A part of the dialog.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Fields,
    Defaults,
    Checks,
    Groups,
    Computed,
    Triggers,
    Schedules,
    Roles,
}

pub struct Rules {
    collection: String,
    part: Part,
    /// For each field: its name, `required` and `unique`.
    fields: Vec<(String, bool, bool)>,
    /// The type of each field.
    types: Vec<Retype>,
    /// The fields with a default, and its text, see [`Field::default_text`].
    defaults: Vec<(String, String)>,
    /// The condition and the message of each check.
    checks: Vec<(String, String)>,
    /// The fields that are unique together, with commas between them.
    groups: Vec<(String, String)>,
    /// The name and the expression of each computed field.
    computed: Vec<(String, String)>,
    /// The name and the rule of each trigger.
    triggers: Vec<(String, String)>,
    /// The name and the rule of each scheduled action of the database.
    schedules: Vec<(String, String)>,
    /// The name and the rule of each role of the database.
    roles: Vec<(String, String)>,
    /// The rules are saved now, on another thread, which reads all records.
    running: Option<Task<Result<(), String>>>,
    error: Option<String>,
}

impl Rules {
    pub fn new(schema: &Collection, catalog: &Catalog) -> Self {
        let field = |f: &Field| (f.name.clone(), f.required, f.unique);
        let default = |f: &Field| Some((f.name.clone(), f.default_text()?));
        let check = |c: &Check| (c.condition.clone(), c.message.clone().unwrap_or_default());
        let computed = |c: &Computed| (c.name.clone(), c.expression.clone());
        let trigger = |t: &Trigger| (t.name.clone(), t.rule.clone());
        let schedule = |s: &Schedule| (s.name.clone(), s.rule.clone());
        let role = |r: &Role| (r.name.clone(), r.rule.clone());
        Self {
            collection: schema.name.clone(),
            part: Part::Fields,
            fields: schema.fields.iter().map(field).collect(),
            types: schema.fields.iter().map(Retype::new).collect(),
            defaults: schema.fields.iter().filter_map(default).collect(),
            checks: schema.checks.iter().map(check).collect(),
            groups: schema.together.iter().map(|g| (g.fields.join(", "), String::new())).collect(),
            computed: schema.computed.iter().map(computed).collect(),
            triggers: schema.triggers.iter().map(trigger).collect(),
            schedules: catalog.schedules.iter().map(schedule).collect(),
            roles: catalog.roles.iter().map(role).collect(),
            running: None,
            error: None,
        }
    }

    #[cfg(test)]
    pub fn is_ready(&self) -> bool {
        self.running.is_none()
    }

    pub fn show(&mut self, ui: &Ui, db: &Database, catalog: &Catalog) -> Answer {
        let Ok(schema) = catalog.collection(&self.collection) else { return Answer::Cancelled };
        match finished(&mut self.running) {
            Some(Ok(())) => {
                let message = format!("Saved the rules of {}", self.collection);
                return Answer::Created(vec![Action::Changed(message)]);
            }
            Some(Err(error)) => self.error = Some(error),
            None => {}
        }
        let mut answer = Answer::Open;
        let p = palette(ui);
        let is_running = self.running.is_some();
        dialog(ui.ctx(), "rules").show(ui.ctx(), |ui| {
            ui.set_width(620.0);
            ui.label(title(format!("Rules for {}", self.collection), 20.0));
            ui.label(note(
                "No one can save a record that breaks a rule, also not an agent or a program.",
                p,
            ));
            ui.add_space(8.0);
            ui.add_enabled_ui(!is_running, |ui| {
                let parts = [
                    (Part::Fields, icon::TEXTBOX, "Fields"),
                    (Part::Defaults, icon::PENCIL_LINE, "Defaults"),
                    (Part::Checks, icon::SHIELD_CHECK, "Checks"),
                    (Part::Groups, icon::FINGERPRINT, "Unique together"),
                    (Part::Computed, icon::FUNCTION, "Computed fields"),
                    (Part::Triggers, icon::LIGHTNING, "Triggers"),
                    (Part::Schedules, icon::CLOCK, "Schedules"),
                    (Part::Roles, icon::USERS, "Roles"),
                ];
                tabs(ui, "rule parts", &parts, &mut self.part);
                ui.add_space(10.0);
                ScrollArea::vertical().max_height(380.0).show(ui, |ui| match self.list() {
                    Some(list) => list.show(ui),
                    None => self.show_fields(ui, schema),
                });
            });
            if let Some(error) = &self.error {
                problem(ui, error);
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if is_running {
                    ui.spinner();
                    ui.label("Reading the records");
                } else if button(ui, icon::CHECK, "Save rules", Look::Main).clicked() {
                    self.save(ui, db, schema);
                } else if button(ui, "", "Cancel", Look::Ghost).clicked() {
                    answer = Answer::Cancelled;
                }
            });
        });
        // The answer of the other thread must arrive, also when it is an error.
        // A click next to the dialog does not close it, because it would lose the texts.
        if self.running.is_none() && ui.input(|i| i.key_pressed(Key::Escape)) {
            answer = Answer::Cancelled;
        }
        answer
    }

    fn show_fields(&mut self, ui: &mut Ui, schema: &Collection) {
        let grid = Grid::new("field rules").num_columns(4).min_col_width(110.0);
        grid.spacing([18.0, 8.0]).show(ui, |ui| {
            let rows = self.fields.iter_mut().zip(&mut self.types);
            for (field, ((_, required, unique), ty)) in schema.fields.iter().zip(rows) {
                ui.label(&field.name);
                ty.show_type(ui);
                ui.checkbox(required, "Required").on_hover_text("Each record must have a value");
                // An automatic number is always unique.
                let can_be_unique = field.auto.is_none() && field.ty.can_have_index();
                ui.add_enabled_ui(can_be_unique, |ui| {
                    ui.checkbox(unique, "Unique")
                        .on_hover_text("Two records cannot have the same value");
                });
                ui.end_row();
            }
        });
        for ty in &mut self.types {
            ty.show_text(ui);
        }
    }

    /// The rows of the open part, or `None` for the fields.
    fn list(&mut self) -> Option<List<'_>> {
        Some(match self.part {
            Part::Fields => return None,
            Part::Defaults => List {
                note: "A new record gets this value when no one gives another one. Start with = \
                       to calculate it from the other fields.",
                rows: &mut self.defaults,
                hints: ["due", "= issued + 14"],
                add: "Add a default",
                remove: "Remove this default",
            },
            Part::Checks => List {
                note: "Each check must be true for each record. An empty field makes it false. In a \
                       pattern, .* stops at the end of a line: use contains or [\\s\\S]*.",
                rows: &mut self.checks,
                hints: ["total >= 0", "The total cannot be negative"],
                add: "Add a check",
                remove: "Remove this check",
            },
            Part::Groups => List {
                note: "Two records cannot have the same values in all of these fields.",
                rows: &mut self.groups,
                hints: ["customer, month", ""],
                add: "Add a group",
                remove: "Remove this group",
            },
            Part::Computed => List {
                note: "Each query computes them from the other fields. No one can write them.",
                rows: &mut self.computed,
                hints: ["overdue", "status = \"sent\" and due < today()"],
                add: "Add a computed field",
                remove: "Remove this field",
            },
            Part::Triggers => List {
                note: "After a write, a trigger makes more writes in the same change. When one \
                       fails, nothing is saved.",
                rows: &mut self.triggers,
                hints: ["restock", "on delete do update products where id = old.product set ..."],
                add: "Add a trigger",
                remove: "Remove this trigger",
            },
            Part::Schedules => List {
                note: "Actions of the complete database at planned times. Only a server (lobster \
                       serve) runs them, and not this app.",
                rows: &mut self.schedules,
                hints: ["clean up", "every day at 09:00 do delete drafts where day < today() - 30"],
                add: "Add a scheduled action",
                remove: "Remove this action",
            },
            Part::Roles => List {
                note: "What a client of a server can read and write in the complete database. me() \
                       is the name of its token. This app always shows everything. In a \
                       pattern, .* stops at the end of a line: use contains or [\\s\\S]*.",
                rows: &mut self.roles,
                hints: ["sales", "read customers; write orders where owner = me()"],
                add: "Add a role",
                remove: "Remove this role",
            },
        })
    }

    fn save(&mut self, ui: &Ui, db: &Database, schema: &Collection) {
        let (db, collection) = (db.clone(), self.collection.clone());
        let mut fields = Vec::new();
        let mut defaults = self.defaults.clone();
        defaults.retain(|(name, text)| !(name.trim().is_empty() && text.trim().is_empty()));
        for (field, (_, required, unique)) in schema.fields.iter().zip(&self.fields) {
            let place = defaults.iter().position(|(name, _)| name.trim() == field.name);
            let text = place.map(|i| defaults.remove(i).1).unwrap_or_default();
            let mut rules = field.rules();
            (rules.required, rules.unique) = (*required, *unique);
            // The text of a default that no one changed can be another JSON value.
            if field.default_text().unwrap_or_default() != text {
                rules.read_default(&text, &field.ty);
            }
            if rules != field.rules() {
                fields.push((field.name.clone(), rules));
            }
        }
        if let Some((name, _)) = defaults.first() {
            let name = name.trim();
            self.error = Some(match schema.field(name) {
                Ok(_) => format!("'{name}' has two defaults"),
                Err(error) => error.to_string(),
            });
            return;
        }
        let text = |text: &str| Some(text.trim().to_owned()).filter(|text| !text.is_empty());
        let check = |(condition, message): &(String, String)| {
            Some(Check { condition: text(condition)?, message: text(message) })
        };
        let checks: Vec<Check> = self.checks.iter().filter_map(check).collect();
        let names = |(fields, _): &(String, String)| {
            Some(text(fields)?.split(',').map(|name| name.trim().to_owned()).collect())
        };
        let groups: Vec<Vec<String>> = self.groups.iter().filter_map(names).collect();
        // A name without an expression gives an error, so no text is lost in silence.
        let field = |(name, expression): &(String, String)| {
            let (name, expression) = (name.trim().to_owned(), expression.trim().to_owned());
            (!(name.is_empty() && expression.is_empty())).then_some(Computed { name, expression })
        };
        let computed: Vec<Computed> = self.computed.iter().filter_map(field).collect();
        let trigger = |(name, rule): &(String, String)| {
            let (name, rule) = (name.trim().to_owned(), rule.trim().to_owned());
            (!(name.is_empty() && rule.is_empty())).then_some(Trigger { name, rule })
        };
        let triggers: Vec<Trigger> = self.triggers.iter().filter_map(trigger).collect();
        let schedules = self.schedules.iter().filter_map(trigger);
        let schedules: Vec<Schedule> =
            schedules.map(|Trigger { name, rule }| Schedule { name, rule }).collect();
        let roles = self.roles.iter().filter_map(trigger);
        let roles: Vec<Role> = roles.map(|Trigger { name, rule }| Role { name, rule }).collect();
        let types = self.types.clone();
        self.error = None;
        let work = move || {
            let mut writer = db.write()?;
            writer.sign(BY, None);
            for (field, rules) in fields {
                writer.set_rules(&collection, &field, rules)?;
            }
            for ty in types {
                ty.save(&mut writer, &collection)?;
            }
            // The new checks can use the new computed fields, and the old checks the old ones.
            writer.set_computed(&collection, computed)?;
            writer.set_checks(&collection, checks)?;
            writer.set_unique_together(&collection, groups)?;
            writer.set_triggers(&collection, triggers)?;
            writer.set_schedules(schedules)?;
            writer.set_roles(roles)?;
            writer.commit()
        };
        let task =
            Task::start(ui.ctx(), move || work().map_err(|e: lobster_core::Error| e.to_string()));
        self.running = Some(task.on_fault(CHANGE_FAULT));
    }
}

/// Rows with one or two texts, and buttons to add and to remove them.
struct List<'r> {
    note: &'static str,
    rows: &'r mut Vec<(String, String)>,
    /// An example for each text. A row has no second text when its example is empty.
    hints: [&'static str; 2],
    add: &'static str,
    remove: &'static str,
}

impl List<'_> {
    fn show(self, ui: &mut Ui) {
        ui.label(note(self.note, palette(ui)));
        let mut removed = None;
        for (i, (first, second)) in self.rows.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                let text = TextEdit::singleline(first).hint_text(self.hints[0]);
                ui.add(text.desired_width(220.0));
                if !self.hints[1].is_empty() {
                    let text = TextEdit::singleline(second).hint_text(self.hints[1]);
                    ui.add(text.desired_width(300.0));
                }
                if icon_button(ui, icon::TRASH, self.remove).clicked() {
                    removed = Some(i);
                }
            });
        }
        if let Some(i) = removed {
            self.rows.remove(i);
        }
        if button(ui, icon::PLUS, self.add, Look::Quiet).clicked() {
            self.rows.push(<(String, String)>::default());
        }
    }
}
