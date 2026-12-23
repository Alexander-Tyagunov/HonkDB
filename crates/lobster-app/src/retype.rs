//! The editor for the type of an existing field: its choices, its automatic numbers, its currency.

use eframe::egui::{ComboBox, TextEdit, Ui};
use lobster_core::{Choices, Field, Replace, Result, Type, Writer};

use crate::schema::{CHOICE, MONEY, NUMBER, type_name};
use crate::theme::{note, palette};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// The type of the field, without a text to edit.
    Plain,
    Choices,
    Numbers,
    Money,
}

/// The type of one field, while the user changes it.
#[derive(Clone)]
pub struct Retype {
    field: Field,
    kind: Kind,
    /// The choices with commas, the template of the numbers, or the currency.
    text: String,
    /// The new choice for each choice that is not in the text. No value is `None`.
    replace: Replace,
}

impl Retype {
    pub fn new(field: &Field) -> Self {
        let (kind, text) = match (&field.auto, &field.ty) {
            (Some(template), _) => (Kind::Numbers, template.clone()),
            (None, Type::Choice(choices)) => (Kind::Choices, text_of(choices)),
            _ => (Kind::Plain, String::new()),
        };
        Self { field: field.clone(), kind, text, replace: Replace::new() }
    }

    /// The types that this field can get, with the text to begin with.
    fn options(&self) -> &'static [(Kind, &'static str)] {
        match (&self.field.auto, &self.field.ty) {
            (Some(_), _) => &[(Kind::Plain, ""), (Kind::Numbers, "")],
            (None, Type::String) => {
                &[(Kind::Plain, ""), (Kind::Choices, ""), (Kind::Numbers, "INV-{year}-{0000}")]
            }
            (None, Type::Decimal) => &[(Kind::Plain, ""), (Kind::Money, "EUR")],
            _ => &[],
        }
    }

    fn name(&self, kind: Kind) -> String {
        match kind {
            Kind::Plain => type_name(&self.field.ty),
            Kind::Choices => CHOICE.into(),
            Kind::Numbers => NUMBER.into(),
            Kind::Money => MONEY.into(),
        }
    }

    /// Shows the type. It is a list when the field can get another one.
    pub fn show_type(&mut self, ui: &mut Ui) {
        let options = self.options();
        if options.is_empty() {
            ui.label(note(self.name(self.kind), palette(ui)));
            return;
        }
        let picker = ComboBox::from_id_salt(("type of", &self.field.name)).width(150.0);
        picker.selected_text(self.name(self.kind)).show_ui(ui, |ui| {
            for (kind, start) in options {
                let is_selected = self.kind == *kind;
                if ui.selectable_label(is_selected, self.name(*kind)).clicked() && !is_selected {
                    self.kind = *kind;
                    self.text = self.field.auto.clone().unwrap_or_else(|| (*start).into());
                }
            }
        });
    }

    /// Shows the text for the type, and a new choice for each choice that is not in it.
    pub fn show_text(&mut self, ui: &mut Ui) {
        let (label, hint) = match self.kind {
            Kind::Plain => return,
            Kind::Choices => ("Choices, in their order", "draft, sent, paid"),
            Kind::Numbers => ("Numbers look like", "INV-{year}-{0000}"),
            Kind::Money => ("Currency", "EUR"),
        };
        ui.horizontal(|ui| {
            ui.add_space(18.0);
            let label = ui.label(format!("{label} ({})", self.field.name));
            let text = TextEdit::singleline(&mut self.text).hint_text(hint).desired_width(300.0);
            ui.add(text).labelled_by(label.id);
        });
        let Type::Choice(old) = &self.field.ty else { return };
        // While the text is not a list, the last answers stay.
        let Ok(new) = choices_of(&self.text) else { return };
        let is_new = |name: &str| new.names().any(|new| new == name);
        self.replace.retain(|old, to| !is_new(old) && to.as_deref().is_none_or(is_new));
        for old in old.names().filter(|old| !is_new(old)) {
            ui.horizontal(|ui| {
                ui.add_space(18.0);
                ui.label(format!("Records with '{old}' get"));
                let shown = match self.replace.get(old) {
                    None => "Select a choice",
                    Some(None) => "No value",
                    Some(Some(name)) => name,
                };
                let picker = ComboBox::from_id_salt(("instead of", &self.field.name, old));
                let mut selected = None;
                picker.selected_text(shown).show_ui(ui, |ui| {
                    for name in new.names() {
                        if ui.selectable_label(shown == name, name).clicked() {
                            selected = Some(Some(name.to_owned()));
                        }
                    }
                    if ui.selectable_label(shown == "No value", "No value").clicked() {
                        selected = Some(None);
                    }
                });
                if let Some(selected) = selected {
                    self.replace.insert(old.to_owned(), selected);
                }
            });
        }
    }

    /// Changes the field in the database. Without a change by the user, it does nothing.
    pub fn save(&self, writer: &mut Writer<'_>, collection: &str) -> Result<()> {
        let field = &self.field.name;
        match self.kind {
            Kind::Plain if self.field.auto.is_some() => writer.set_numbers(collection, field, None),
            Kind::Plain => Ok(()),
            Kind::Numbers => writer.set_numbers(collection, field, Some(self.text.trim())),
            Kind::Money => writer.set_currency(collection, field, self.text.trim()),
            Kind::Choices => {
                let names: Vec<_> =
                    choices_of(&self.text)?.names().map(ToOwned::to_owned).collect();
                writer.set_choices(collection, field, &names, &self.replace)
            }
        }
    }
}

fn choices_of(text: &str) -> std::result::Result<Choices, lobster_core::InputError> {
    format!("[{text}]").parse()
}

/// The names with commas between them, and with quotes where a name needs them.
fn text_of(choices: &Choices) -> String {
    let text = choices.to_string();
    let names = text.strip_prefix("choice [").and_then(|text| text.strip_suffix(']'));
    names.unwrap_or(&text).to_owned()
}
