//! The question before an import adds fields to a collection that exists.
//!
//! A line of a recipe names the fields, but only the person at the screen can say yes to them.

use eframe::egui::{Label, Ui};
use lobster_core::{Catalog, RoleChange};
use lobster_import::NewField;

use crate::schema::type_name;
use crate::ui::problem;

/// The label of the checkbox.
pub const YES: &str = "Add these fields";

/// The label of the checkbox for the roles that work again.
pub const YES_ROLES: &str = "Give the clients of these roles their rights back";

/// The error when all rows give another question than the first rows of the preview.
pub const ASKS_AGAIN: &str = "Nothing was saved. The new fields or the roles differ from the ones \
                              that you said yes to, because the import reads all rows. Look at the \
                              question again.";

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

/// The yes of the person to the roles that work again with the new names of all tabs. It is for the
/// exact text of one question.
#[derive(Clone, Default)]
pub struct RoleConsent {
    agreed: Option<String>,
}

impl RoleConsent {
    /// Whether the clients of these roles can have their rights back.
    pub fn is_given(&self, changed: &[RoleChange]) -> bool {
        let question = role_question(changed);
        question.is_none() || question == self.agreed
    }

    /// Shows the question, when there is one.
    pub fn show(&mut self, ui: &mut Ui, changed: &[RoleChange]) {
        let Some(question) = role_question(changed) else { return };
        ui.add(Label::new(&question).wrap());
        let mut is_on = self.agreed.as_ref() == Some(&question);
        if ui.checkbox(&mut is_on, YES_ROLES).changed() {
            self.agreed = is_on.then_some(question);
        }
    }
}

fn role_question(changed: &[RoleChange]) -> Option<String> {
    if changed.is_empty() {
        return None;
    }
    let lines: Vec<_> =
        changed.iter().map(|role| format!("With the new names, {role}.")).collect();
    Some(lines.join("\n"))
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

#[cfg(test)]
mod tests {
    use eframe::egui::vec2;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    use super::*;

    #[test]
    fn a_yes_is_only_for_the_roles_that_the_person_saw() {
        let role = |name: &str, writes: &[&str]| RoleChange {
            name: name.into(),
            works: true,
            reads: vec!["notes".into()],
            writes: writes.iter().map(|&name| name.into()).collect(),
        };
        let asked = vec![role("staff", &[])];
        let show = |ui: &mut Ui, state: &mut (RoleConsent, Vec<RoleChange>)| {
            state.0.show(ui, &state.1);
        };
        let state = (RoleConsent::default(), asked.clone());
        let mut ui = Harness::builder().with_size(vec2(800.0, 200.0)).build_ui_state(show, state);
        let question = "With the new names, the role 'staff' works again. It can read: notes. \
                        It can write: nothing.";
        assert!(ui.query_by_label(question).is_some());
        assert!(!ui.state().0.is_given(&asked));
        ui.get_by_label(YES_ROLES).click();
        ui.run();
        assert!(ui.state().0.is_given(&asked));

        // More rights or another role need another yes, and without a role there is no question.
        assert!(!ui.state().0.is_given(&[role("staff", &["notes"])]));
        assert!(!ui.state().0.is_given(&[role("staff", &[]), role("boss", &[])]));
        assert!(RoleConsent::default().is_given(&[]));
        ui.state_mut().1.push(role("boss", &[]));
        ui.run();
        ui.get_by_label(YES_ROLES).click();
        ui.run();
        assert!(!ui.state().0.is_given(&asked));
    }
}
