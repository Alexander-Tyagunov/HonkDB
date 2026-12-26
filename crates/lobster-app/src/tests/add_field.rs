//! Tests of the dialog that adds a field.

use lobster_core::Role as DatabaseRole;
use lobster_store::Store;

use super::*;
use crate::import_fields::YES_ROLES;

const YES: &str = "These roles can use the new field";

impl Shop {
    pub(super) fn set_roles(&mut self, roles: &[(&str, &str)]) {
        let roles = roles
            .iter()
            .map(|(name, rule)| DatabaseRole { name: (*name).into(), rule: (*rule).into() });
        let roles = roles.collect::<Vec<_>>();
        let db = self.ui.state_mut().workspace().database().clone();
        db.change(move |writer| writer.set_roles(roles.clone())).unwrap();
        self.settle();
    }

    pub(super) fn has_field(&mut self, name: &str) -> bool {
        let db = self.ui.state_mut().workspace().database().clone();
        let snapshot = db.read().unwrap();
        let customers = snapshot.catalog().collection("customers").unwrap();
        customers.fields.iter().any(|field| field.name == name)
    }

    /// Opens the dialog for the customers and writes the name.
    fn new_field(&mut self, name: &str) {
        self.go(Action::Browse { collection: "customers".into(), filter: String::new() });
        self.click("New field");
        self.write("Name", name);
    }

    pub(super) fn write(&mut self, label: &str, text: &str) {
        self.ui.get_by_role_and_label(Role::TextInput, label).click();
        self.ui.run_steps(2);
        self.ui.key_press_modifiers(Modifiers::COMMAND, Key::A);
        self.ui.get_by_role_and_label(Role::TextInput, label).type_text(text);
        self.settle();
    }

    /// Leaves the role `staff`, which needs a field `tier` of the customers that is not there.
    pub(super) fn break_role(&mut self) {
        self.set_roles(&[("staff", "read customers where country = \"DE\"")]);
        // No version of the program saves a rule that does not work, so this changes the file. For that,
        // the app must close it.
        self.ui = harness(App::new(None), Theme::Light);
        let path = self.dir.join("shop.lobster");
        let store = Store::open(&path).unwrap();
        let bytes = store.read().unwrap().tree("schema").unwrap().get(b"catalog").unwrap().unwrap();
        let text = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(text.contains("where country"), "{text}");
        let text = text.replace("where country", "where tier");
        let mut txn = store.write().unwrap();
        txn.put("schema", b"catalog", text.as_bytes()).unwrap();
        txn.commit().unwrap();
        drop(store);
        self.ui = harness(App::new(Some(&path)), Theme::Light);
        self.settle();
    }

    fn fill_label(&mut self) -> String {
        let count = self.value("customers | agg n = count()");
        let count = crate::grid::with_separators(&count);
        format!("Value for the {count} records")
    }
}

#[test]
fn a_new_field_shows_its_roles_and_waits_for_a_yes() {
    let mut shop = Shop::new("field-roles");
    shop.set_roles(&[
        ("sales", "write customers"),
        ("support", "read customers"),
        ("stock", "read products"),
    ]);
    shop.new_field("tier");
    let label = shop.fill_label();
    shop.write(&label, "basic");
    shop.write("Default for new records", "new");
    shop.click("Continue");
    if let Ok(path) = std::env::var("LOBSTER_PICTURE") {
        picture(&mut shop.ui, false, Path::new(&path));
    }
    assert!(shop.has("Nothing is saved yet"));
    assert!(shop.ui.query_by_label("Roles that can read it: sales, support").is_some());
    assert!(shop.ui.query_by_label("Roles that can write it: sales").is_some());

    // Without a yes the button does nothing.
    shop.click("Add field");
    assert!(!shop.has_field("tier"));
    shop.click(YES);
    assert!(!shop.has_field("tier"));
    shop.click("Add field");
    assert!(shop.has("customers has the field tier now"));
    assert_eq!(shop.value("customers | where tier != \"basic\" | agg n = count()"), "0");
    let db = shop.ui.state_mut().workspace().database().clone();
    let snapshot = db.read().unwrap();
    let field = snapshot.catalog().collection("customers").unwrap().fields.last().unwrap().clone();
    assert_eq!((field.name.as_str(), field.default_text().as_deref()), ("tier", Some("new")));
}

#[test]
fn a_role_that_is_new_since_the_summary_needs_another_yes() {
    let mut shop = Shop::new("field-race");
    shop.set_roles(&[("support", "read customers")]);
    shop.new_field("tier");
    shop.click("Continue");
    shop.click(YES);
    shop.set_roles(&[("support", "read customers"), ("partner", "read customers")]);
    shop.click("Add field");
    assert!(shop.has("nothing is saved"));
    assert!(shop.has("Roles that can read it: support, partner"));
    // The yes was for other roles.
    shop.click("Add field");
    assert!(!shop.has_field("tier"));
    // The same names with a wider rule are other roles too.
    shop.click(YES);
    shop.set_roles(&[("support", "read customers"), ("partner", "read customers, orders")]);
    shop.click("Add field");
    assert!(shop.has("nothing is saved"));
    assert!(!shop.has_field("tier"));
    shop.click(YES);
    shop.click("Add field");
    assert!(shop.has_field("tier"));
}

#[test]
fn a_refused_field_keeps_the_form_and_cancel_saves_nothing() {
    let mut shop = Shop::new("field-refused");
    shop.new_field("tier");
    shop.click("Required");
    // The customers that are there need a value.
    shop.click("Continue");
    assert!(shop.has("Write a value for them, or add the field without Required"));
    assert!(shop.has_input("tier"));
    assert!(shop.ui.query_by_label("Add field").is_none());
    let label = shop.fill_label();
    shop.write(&label, "basic");
    shop.click("Continue");
    // The shop has no roles, so there is nothing to agree to.
    assert!(shop.has("No role can use this collection"));
    assert!(shop.ui.query_by_label(YES).is_none());
    assert!(shop.has("has no default"));
    shop.click("Back");
    assert!(shop.has_input("tier") && shop.has_input("basic"));
    shop.click("Continue");
    shop.click("Cancel");
    assert!(!shop.has_field("tier"));
}

#[test]
fn a_second_link_shows_the_longer_condition() {
    let mut shop = Shop::new("field-link");
    shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    shop.click("New field");
    shop.write("Name", "payer");
    shop.ui.get_all_by_role(Role::ComboBox).last().unwrap().click();
    shop.settle();
    // The list of the types is longer than its room.
    shop.ui.get_by_label("Link to customers").scroll_to_me();
    shop.settle();
    shop.click("Link to customers");
    shop.click("Continue");
    assert!(shop.has("the second link from orders to customers"));
    assert!(shop.has("Write has(orders.customer) in them"));
}

#[test]
fn a_field_can_be_added_while_a_record_has_unsaved_edits() {
    let mut shop = Shop::new("field-form");
    shop.show("customers", 1);
    shop.click("Edit");
    let name = "name  (";
    shop.ui.get_by_label_contains(name).focus();
    shop.settle();
    shop.ui.key_press(Key::End);
    shop.ui.get_by_label_contains(name).type_text("X");
    shop.settle();

    shop.click("New field");
    shop.write("Name", "tier");
    let label = shop.fill_label();
    shop.write(&label, "basic");
    shop.click("Continue");
    shop.click("Add field");
    assert!(shop.has_input("Dan JonesX") && shop.has_input("basic"));
    shop.click("Save changes");
    let saved = "customers | where name = \"Dan JonesX\" and tier = \"basic\" | agg n = count()";
    assert_eq!(shop.value(saved), "1");
}

#[test]
fn a_role_works_again_only_after_a_yes() {
    let mut shop = Shop::new("field-broken");
    shop.break_role();

    shop.new_field("tier");
    shop.click("Continue");
    assert!(shop.has("With this field, the role 'staff' works again. It can read: customers."));
    shop.click(YES);
    shop.click("Add field");
    assert!(!shop.has_field("tier"));
    shop.click(YES_ROLES);
    shop.click("Add field");
    assert!(shop.has_field("tier"));
}

#[test]
fn an_old_name_is_refused_with_words_of_the_app() {
    let mut shop = Shop::new("field-retired");
    let db = shop.ui.state_mut().workspace().database().clone();
    db.change_alone(|w| w.rename_field("customers", "country", "land")).unwrap();
    shop.new_field("country");
    shop.click("Continue");
    assert!(shop.has("'country' is not free: this name was used before"));
    assert!(shop.has("Pick another name.") && !shop.has("reuse_names"));
}
