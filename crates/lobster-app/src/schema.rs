//! Fields: the editor for one field, and the dialog for a new collection.

use eframe::egui::{ComboBox, Id, Modal, TextEdit, Ui};
use egui_phosphor::regular as icon;
use lobster_core::{Catalog, Database, Field, Type};

use crate::app::Action;
use crate::history::BY;
use crate::theme::{palette, title};
use crate::ui::{Look, button, icon_button};

const SIMPLE_TYPES: [Type; 10] = [
    Type::String,
    Type::Int,
    Type::Decimal,
    Type::Float,
    Type::Bool,
    Type::Date,
    Type::Timestamp,
    Type::Appointment,
    Type::File,
    Type::Json,
];

pub const CHOICE: &str = "Choice";
pub const NUMBER: &str = "Automatic number";
pub const MONEY: &str = "Money";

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
        Type::Appointment => "Appointment".into(),
        Type::Json => "JSON".into(),
        Type::File => "File".into(),
        Type::Link(target) => format!("Link to {target}"),
        Type::Choice(_) => CHOICE.into(),
        Type::Money(currency) => format!("{MONEY} in {currency}"),
    }
}

/// The types without a list of choices.
fn type_options(catalog: &Catalog) -> impl Iterator<Item = Type> {
    let links = catalog.collections.iter().map(|c| Type::Link(c.name.clone()));
    SIMPLE_TYPES.into_iter().chain(links)
}

/// Selects a type. A link can go to each collection in the catalog. `choice` is one
/// more type, and it comes first because the list can be long.
pub fn type_picker(
    ui: &mut Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    ty: &mut Type,
    choice: Option<&Type>,
    catalog: &Catalog,
) {
    ComboBox::from_id_salt(salt).width(170.0).selected_text(type_name(ty)).show_ui(ui, |ui| {
        for option in choice.cloned().into_iter().chain(type_options(catalog)) {
            let name = type_name(&option);
            ui.selectable_value(ty, option, name);
        }
    });
}

/// A field in the dialog.
struct NewField {
    field: Field,
    details: Details,
}

/// The text that a type needs, while the user writes it.
enum Details {
    None,
    Choices(String),
    /// The template of the automatic numbers.
    Numbers(String),
    /// The code of the currency.
    Money(String),
}

impl NewField {
    fn new(name: &str) -> Self {
        Self { field: Field::new(name, Type::String), details: Details::None }
    }

    /// Selects the type, which can also be a list of choices or automatic numbers.
    fn show_type(&mut self, ui: &mut Ui, i: usize, catalog: &Catalog) {
        let ty = &mut self.field.ty;
        let shown = match self.details {
            Details::None => type_name(ty),
            Details::Choices(_) => CHOICE.into(),
            Details::Numbers(_) => NUMBER.into(),
            Details::Money(_) => MONEY.into(),
        };
        let picker = ComboBox::from_id_salt(("new field", i)).width(170.0).selected_text(shown);
        picker.show_ui(ui, |ui| {
            for option in type_options(catalog) {
                let is_selected = matches!(self.details, Details::None) && *ty == option;
                if ui.selectable_label(is_selected, type_name(&option)).clicked() {
                    (*ty, self.details) = (option, Details::None);
                }
            }
            let is_choice = matches!(self.details, Details::Choices(_));
            if ui.selectable_label(is_choice, CHOICE).clicked() && !is_choice {
                self.details = Details::Choices(String::new());
            }
            let is_money = matches!(self.details, Details::Money(_));
            if ui.selectable_label(is_money, MONEY).clicked() && !is_money {
                self.details = Details::Money("EUR".into());
            }
            let is_number = matches!(self.details, Details::Numbers(_));
            if ui.selectable_label(is_number, NUMBER).clicked() && !is_number {
                self.details = Details::Numbers("INV-{year}-{0000}".into());
            }
        });
    }

    fn finish(&self) -> lobster_core::Result<Field> {
        let mut field = self.field.clone();
        match &self.details {
            Details::None => {}
            Details::Choices(names) => field.ty = Type::Choice(format!("[{names}]").parse()?),
            Details::Money(code) => field.ty = Type::Money(code.trim().parse()?),
            Details::Numbers(template) => {
                field.ty = Type::String;
                field = field.auto(template);
            }
        }
        Ok(field)
    }
}

/// The dialog for a new collection.
pub struct NewCollection {
    name: String,
    fields: Vec<NewField>,
    error: Option<String>,
}

impl Default for NewCollection {
    fn default() -> Self {
        let fields = vec![NewField::new("name")];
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
            for (i, new) in self.fields.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.add(TextEdit::singleline(&mut new.field.name).desired_width(160.0));
                    new.show_type(ui, i, catalog);
                    let field = &mut new.field;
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
                let (label, text, hint) = match &mut new.details {
                    Details::None => continue,
                    Details::Choices(names) => {
                        ("Choices, in their order", names, "draft, sent, paid")
                    }
                    Details::Money(code) => ("Currency", code, "EUR"),
                    Details::Numbers(text) => ("Numbers look like", text, "INV-{year}-{0000}"),
                };
                ui.horizontal(|ui| {
                    ui.add_space(18.0);
                    let label = ui.label(label);
                    ui.add(TextEdit::singleline(text).hint_text(hint)).labelled_by(label.id);
                });
            }
            if let Some(i) = removed {
                self.fields.remove(i);
            }
            if button(ui, icon::PLUS, "Add a field", Look::Quiet).clicked() {
                self.fields.push(NewField::new(""));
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
        let fields = self.fields.iter().map(NewField::finish).collect::<Result<_, _>>()?;
        let mut writer = db.write()?;
        writer.sign(BY, None);
        writer.create_collection(&self.name, fields)?;
        writer.commit()
    }
}
