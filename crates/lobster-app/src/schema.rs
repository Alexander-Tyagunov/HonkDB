//! Fields: the editor for one field, and the dialog for a new collection.

use eframe::egui::{ComboBox, Id, Modal, TextEdit, Ui};
use egui_phosphor::regular as icon;
use lobster_core::{Catalog, Database, Field, Type};

use crate::app::Action;
use crate::theme::{palette, title};
use crate::ui::{Look, button, icon_button};

const SIMPLE_TYPES: [Type; 8] = [
    Type::String,
    Type::Int,
    Type::Decimal,
    Type::Float,
    Type::Bool,
    Type::Date,
    Type::Timestamp,
    Type::Json,
];

/// The name of a type for people.
pub fn type_name(ty: &Type) -> String {
    match ty {
        Type::String => "Text".into(),
        Type::Int => "Whole number".into(),
        Type::Decimal => "Exact number".into(),
        Type::Float => "Number".into(),
        Type::Bool => "Yes or no".into(),
        Type::Date => "Date".into(),
        Type::Timestamp => "Date and time".into(),
        Type::Json => "JSON".into(),
        Type::Link(target) => format!("Link to {target}"),
    }
}

/// Selects a type. A link can go to each collection in the catalog.
pub fn type_picker(
    ui: &mut Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    ty: &mut Type,
    catalog: &Catalog,
) {
    ComboBox::from_id_salt(salt).width(170.0).selected_text(type_name(ty)).show_ui(ui, |ui| {
        let links = catalog.collections.iter().map(|c| Type::Link(c.name.clone()));
        for option in SIMPLE_TYPES.into_iter().chain(links) {
            let name = type_name(&option);
            ui.selectable_value(ty, option, name);
        }
    });
}

/// The dialog for a new collection.
pub struct NewCollection {
    name: String,
    fields: Vec<Field>,
    error: Option<String>,
}

impl Default for NewCollection {
    fn default() -> Self {
        let fields = vec![Field::new("name", Type::String)];
        Self { name: String::new(), fields, error: None }
    }
}

/// What happened in the dialog.
pub enum Answer {
    Open,
    Cancelled,
    Created(Vec<Action>),
}

impl NewCollection {
    pub fn show(&mut self, ui: &Ui, db: &Database, catalog: &Catalog) -> Answer {
        let mut answer = Answer::Open;
        let p = palette(ui);
        let modal = Modal::new(Id::unique("new collection")).show(ui.ctx(), |ui| {
            ui.set_width(700.0);
            ui.label(title("New collection", 20.0));
            ui.horizontal(|ui| {
                ui.label("Name");
                ui.add(TextEdit::singleline(&mut self.name).hint_text("invoices"));
            });
            ui.add_space(6.0);
            ui.label("Fields");
            let mut removed = None;
            for (i, field) in self.fields.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.add(TextEdit::singleline(&mut field.name).desired_width(160.0));
                    type_picker(ui, ("new field", i), &mut field.ty, catalog);
                    ui.checkbox(&mut field.indexed, "Index")
                        .on_hover_text("An index makes filters and sorts on this field fast");
                    ui.checkbox(&mut field.required, "Required")
                        .on_hover_text("Each record must have a value");
                    ui.checkbox(&mut field.unique, "Unique")
                        .on_hover_text("Two records cannot have the same value");
                    if icon_button(ui, icon::TRASH, "Remove").clicked() {
                        removed = Some(i);
                    }
                });
            }
            if let Some(i) = removed {
                self.fields.remove(i);
            }
            if button(ui, icon::PLUS, "Add a field", Look::Quiet).clicked() {
                self.fields.push(Field::new("", Type::String));
            }
            if let Some(error) = &self.error {
                ui.colored_label(p.cooked, error);
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if button(ui, icon::CHECK, "Create collection", Look::Main).clicked() {
                    match self.create(db) {
                        Ok(()) => {
                            let collection = self.name.clone();
                            answer = Answer::Created(vec![
                                Action::Changed(format!("Created {collection}")),
                                Action::Browse { collection, filter: String::new() },
                            ]);
                        }
                        Err(error) => self.error = Some(error.to_string()),
                    }
                }
                if button(ui, "", "Cancel", Look::Ghost).clicked() {
                    answer = Answer::Cancelled;
                }
            });
        });
        if modal.should_close() && matches!(answer, Answer::Open) {
            answer = Answer::Cancelled;
        }
        answer
    }

    fn create(&self, db: &Database) -> lobster_core::Result<()> {
        let mut writer = db.write()?;
        writer.create_collection(&self.name, self.fields.clone())?;
        writer.commit()
    }
}
