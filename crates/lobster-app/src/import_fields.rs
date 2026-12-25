//! The question before an import adds fields to a collection that exists.
//!
//! A line of a recipe names the fields, but only the person at the screen can say yes to them.

use eframe::egui::{Label, Ui};
use lobster_core::Catalog;
use lobster_import::NewField;

use crate::schema::type_name;
use crate::ui::problem;

/// The label of the checkbox.
pub const YES: &str = "Add these fields";

/// The error when all rows give another question than the first rows of the preview.
pub const ASKS_AGAIN: &str = "Nothing was saved. The new fields differ from the ones that you said \
                              yes to, because the import reads all rows. Look at the question again.";

/// The yes of the person. It is for the exact text of one question, so another field, type or role
/// needs another yes.
#[derive(Clone, Default)]
pub struct Consent {
    agreed: Option<String>,
}

impl Consent {
    /// Whether the import can add these fields.
    pub fn is_given(&self, catalog: &Catalog, into: &str, fields: &[NewField]) -> bool {
        match question(catalog, into, fields) {
            Ok(None) => true,
            Ok(question) => question == self.agreed,
            Err(_) => false,
        }
    }

    /// Shows the question, when there is one.
    pub fn show(&mut self, ui: &mut Ui, catalog: &Catalog, into: &str, fields: &[NewField]) {
        let question = match question(catalog, into, fields) {
            Ok(Some(question)) => question,
            Ok(None) => return,
            Err(error) => return problem(ui, &error),
        };
        ui.add(Label::new(&question).wrap());
        let mut is_on = self.agreed.as_ref() == Some(&question);
        if ui.checkbox(&mut is_on, YES).changed() {
            self.agreed = is_on.then_some(question);
        }
    }
}

/// The new fields, and who can use them. There is no question without a new field.
fn question(catalog: &Catalog, into: &str, fields: &[NewField]) -> Result<Option<String>, String> {
    if fields.is_empty() {
        return Ok(None);
    }
    let (readers, writers) = catalog.roles_of(into).map_err(|error| error.to_string())?;
    let names = |names: Vec<String>| match names.is_empty() {
        true => "no role".to_owned(),
        false => names.join(", "),
    };
    let fields: Vec<_> =
        fields.iter().map(|field| format!("{}: {}", field.name, type_name(&field.ty))).collect();
    Ok(Some(format!(
        "The recipe adds fields to {into}: {}. Can read them: {}. Can write them: {}.",
        fields.join(", "),
        names(readers),
        names(writers),
    )))
}
