//! Tests of the dialog that renames a field or a collection.

use super::*;
use crate::import_fields::YES_ROLES;

impl Shop {
    /// Opens the dialog for the customers, selects a field or the collection, and shows the summary.
    fn rename(&mut self, field: Option<&str>, to: &str) {
        self.click("Rename");
        if let Some(field) = field {
            self.ui.get_by_role_and_label(Role::ComboBox, "Rename").click();
            self.ui.run_steps(4);
            self.ui.get_by_role_and_label(Role::Button, field).click();
            self.settle();
        }
        self.write("New name", to);
        self.click("Continue");
    }

    fn picture(&mut self) {
        if let Ok(path) = std::env::var("LOBSTER_PICTURE") {
            picture(&mut self.ui, false, Path::new(&path));
        }
    }
}

fn customers(name: &str) -> Shop {
    let mut shop = Shop::new(name);
    shop.go(Action::Browse { collection: "customers".into(), filter: String::new() });
    shop
}

#[test]
fn a_new_name_of_a_field_shows_its_rules_and_waits_for_the_button() {
    let mut shop = customers("rename-field");
    shop.set_roles(&[("sales", "read customers where country = \"DE\"")]);
    shop.rename(Some("country"), "land");
    shop.picture();
    assert!(shop.has("Nothing is saved yet"));
    assert!(shop.has("The field country of customers gets the name land."));
    assert!(shop.has("the role 'sales'"));
    assert!(shop.has_field("country") && !shop.has_field("land"));

    shop.click("Save the new name");
    assert!(shop.has("country has the name land now"));
    assert!(shop.has_field("land") && !shop.has_field("country"));
    let snapshot = shop.ui.state_mut().workspace().database().read().unwrap();
    assert_eq!(snapshot.catalog().roles[0].rule, "read customers where land = \"DE\"");

    // The file keeps the old name for programs that still use it.
    shop.rename(Some("email"), "country");
    assert!(shop.has("Pick another name.") && !shop.has("reuse_names"));
    // The field can have its own old name again.
    shop.click("Cancel");
    shop.rename(Some("land"), "country");
    shop.click("Save the new name");
    assert!(shop.has_field("country"));
}

#[test]
fn the_views_follow_the_new_name_of_a_collection() {
    let mut shop = customers("rename-collection");
    shop.go(Action::ShowRecord { collection: "customers".into(), id: 7 });
    shop.rename(None, "clients");
    assert!(shop.has("The collection customers gets the name clients."));
    assert!(shop.has("Link fields that get the new name: 1"));
    shop.click("Save the new name");
    let records = shop.ui.state_mut().workspace().records.as_ref().unwrap();
    assert_eq!(records.collection, "clients");
    assert!(shop.has("Record 7 in clients") && !shop.has("Record 7 in customers"));
    assert_eq!(
        shop.value("orders | where customer.id = 7 and customer.id != 7 | agg n = count()"),
        "0"
    );
}

#[test]
fn an_open_form_stays_at_the_renamed_collection() {
    let mut shop = customers("rename-form");
    shop.go(Action::ShowRecord { collection: "customers".into(), id: 7 });
    shop.click("Edit");
    let name = shop.value("customers | where id = 7 | select name");
    shop.ui.get_by_label_contains("name  (").focus();
    shop.settle();
    shop.ui.key_press(Key::End);
    shop.ui.get_by_label_contains("name  (").type_text("X");
    shop.settle();
    shop.rename(None, "clients");
    shop.click("Save the new name");
    assert!(shop.has("Record 7 in clients"));
    shop.click("Save changes");
    assert_eq!(shop.value("clients | where id = 7 | select name"), format!("{name}X"));
}

#[test]
fn a_role_that_works_again_needs_a_yes() {
    let mut shop = Shop::new("rename-role");
    shop.break_role();
    shop.rename(Some("country"), "tier");
    assert!(shop.has("With this name, the role 'staff' works again. It can read: customers."));
    shop.click("Save the new name");
    assert!(!shop.has_field("tier"));
    shop.click(YES_ROLES);
    shop.click("Save the new name");
    assert!(shop.has_field("tier"));
}

#[test]
fn a_change_since_the_summary_saves_nothing() {
    let mut shop = customers("rename-race");
    shop.rename(Some("country"), "land");
    shop.set_roles(&[("sales", "read customers where country = \"DE\"")]);
    shop.click("Save the new name");
    assert!(shop.has("nothing is saved") && shop.has("the role 'sales'"));
    assert!(!shop.has_field("land"));
    shop.click("Save the new name");
    assert!(shop.has_field("land"));
}
