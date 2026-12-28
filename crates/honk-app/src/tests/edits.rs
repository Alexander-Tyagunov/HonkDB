//! A record that changes while a person edits it.

use super::*;

/// Each save compares again, so also a change after the first message is not lost.
#[test]
fn an_edit_does_not_replace_a_change_that_the_user_did_not_see() {
    let mut shop = Shop::new("changed");
    let db = shop.ui.state_mut().workspace().database().clone();
    let customers = db.read().unwrap().catalog().collection("customers").unwrap().clone();
    let position = |name: &str| customers.field(name).unwrap();
    let (name, email, country) = (position("name"), position("email"), position("country"));
    let text = |text: &'static str| Value::Str(text.into());
    // The numbers of marks at edited fields and at the other ones.
    let marks = |shop: &Shop| {
        ["Saved now: ", "Changed while you edited."]
            .map(|mark| shop.ui.query_all_by_label_contains(mark).count())
    };
    let mut values = vec![Value::Null; customers.fields.len()];
    values[name] = text("Ada");
    values[email] = text("ada@example.com");
    let id = db.change(move |w| w.insert("customers", None, &values)).unwrap();
    let change = |changes: Vec<(usize, Value<'static>)>| {
        db.change(move |w| w.update("customers", id, &changes)).unwrap();
    };
    let saved = |shop: &mut Shop| {
        ["name", "email", "country"]
            .map(|field| shop.value(&format!("customers | where id = {id} | select {field}")))
    };

    shop.show("customers", id);
    shop.click("Edit");
    shop.ui.get_by_label_contains("name  (").focus();
    shop.settle();
    shop.ui.key_press(Key::End);
    shop.ui.get_by_label_contains("name  (").type_text("X");
    shop.settle();

    // Somebody changes the same field and another one.
    change(vec![(name, text("Bo")), (country, text("FR"))]);
    shop.click("Save changes");
    assert!(shop.has("Nothing was saved: this record changed while you edited it."));
    assert_eq!(saved(&mut shop), ["Bo", "ada@example.com", "FR"]);
    // The edit stays, with the saved value beside it. The country has its new value and a mark. The
    // email did not change, so it has no mark.
    assert!(shop.has_input("AdaX") && shop.has("Saved now: Bo") && shop.has_input("FR"));
    assert_eq!(marks(&shop), [1, 1]);

    change(vec![(email, text("bo@example.com"))]);
    shop.click("Save changes");
    assert_eq!(saved(&mut shop), ["Bo", "bo@example.com", "FR"]);
    assert!(shop.has_input("AdaX") && shop.has_input("bo@example.com"));
    // Only the email changed since the last message.
    assert_eq!(marks(&shop), [0, 1]);

    shop.click("Save changes");
    assert_eq!(saved(&mut shop), ["AdaX", "bo@example.com", "FR"]);
    assert!(shop.has(&format!("Saved record {id} in customers")));

    shop.click("Edit");
    assert_eq!(marks(&shop), [0, 0]);
    change(vec![(country, text("DE"))]);
    shop.click("Save changes");
    assert_eq!(marks(&shop), [0, 1]);
    shop.click("Discard");
    shop.click("Edit");
    assert_eq!(marks(&shop), [0, 0]);
    db.change(move |w| w.delete("customers", id)).unwrap();
    shop.click("Save changes");
    assert!(shop.has("Nothing was saved: this record was deleted while you edited it."));
}

/// The save starts while another writer works, and that writer changes the record. A form that compared
/// before it waited would replace the change.
#[test]
fn a_save_compares_after_it_waited_for_another_writer() {
    let mut shop = Shop::new("waits");
    let db = shop.ui.state_mut().workspace().database().clone();
    let country = db.read().unwrap().catalog().collection("customers").unwrap().field("country");
    let country = country.unwrap();
    shop.show("customers", 3);
    shop.click("Edit");
    shop.ui.get_by_label_contains("name  (").focus();
    shop.settle();
    shop.ui.get_by_label_contains("name  (").type_text("X");
    shop.settle();
    let query = "customers | where id = 3 | select name";
    let old = shop.value(query);

    let (ready, is_ready) = std::sync::mpsc::channel();
    let other = std::thread::spawn(move || {
        let mut writer = db.write().unwrap();
        ready.send(()).unwrap();
        // Time for the click. A later click makes the test weaker, but never wrong.
        std::thread::sleep(Duration::from_millis(500));
        writer.update("customers", 3, &[(country, Value::Str("XX".into()))]).unwrap();
        writer.commit().unwrap();
    });
    is_ready.recv().unwrap();
    shop.click("Save changes");
    other.join().unwrap();
    assert!(shop.has("Nothing was saved: this record changed while you edited it."));
    assert_eq!(shop.value(query), old);
    assert_eq!(shop.value("customers | where id = 3 | select country"), "XX");
}

/// The number of characters is the same, so the text of the file does not change. Its content does.
#[test]
fn a_file_with_the_same_name_and_size_counts_as_a_change() {
    let mut shop = Shop::new("same-file");
    let db = shop.ui.state_mut().workspace().database().clone();
    let scan = |content: &str| {
        let file = File::new("scan.txt", None, content.as_bytes().to_vec()).unwrap();
        Value::File(Box::new(file))
    };
    let first = scan("one");
    db.change_alone(|w| {
        let fields = vec![Field::new("note", Type::String), Field::new("scan", Type::File)];
        w.create_collection("papers", fields)?;
        w.insert("papers", None, &[Value::Null, first])
    })
    .unwrap();
    let replace = |content: &str| {
        db.change_alone(|w| w.update("papers", 1, &[(1, scan(content))])).unwrap();
    };
    let content = || {
        let snapshot = db.read().unwrap();
        let file = snapshot.file("papers", 1, "scan").unwrap();
        String::from_utf8(snapshot.content(&file).unwrap()).unwrap()
    };
    shop.go(Action::Browse { collection: "papers".into(), filter: String::new() });
    shop.show("papers", 1);
    shop.click("Edit");
    shop.ui.get_by_label_contains("note  (").focus();
    shop.settle();
    shop.ui.get_by_label_contains("note  (").type_text("checked");
    shop.settle();

    replace("two");
    shop.click("Save changes");
    assert!(shop.has("Nothing was saved: this record changed while you edited it."));
    assert!(shop.has("Changed while you edited. This is the new value."));
    assert_eq!(shop.value("papers | select note"), "null");

    // The person removes the file that they know, and not the one that came after it.
    shop.click("Remove scan");
    replace("six");
    shop.click("Save changes");
    assert!(shop.has("Saved now: scan.txt"));
    assert_eq!(content(), "six");

    shop.click("Save changes");
    assert_eq!(shop.value("papers | select scan"), "null");
    assert_eq!(shop.value("papers | select note"), "checked");
}

#[test]
fn a_field_that_is_added_during_an_edit_comes_into_the_form() {
    let mut shop = Shop::new("new-field");
    let db = shop.ui.state_mut().workspace().database().clone();
    db.change_alone(|w| {
        w.create_collection("bills", vec![Field::new("name", Type::String)])?;
        w.insert("bills", None, &[Value::Str("Ada".into())])
    })
    .unwrap();
    let write = |shop: &mut Shop, text: &str| {
        shop.ui.get_by_label_contains("name  (").focus();
        shop.settle();
        shop.ui.key_press(Key::End);
        shop.ui.get_by_label_contains("name  (").type_text(text);
        shop.settle();
    };
    shop.go(Action::Browse { collection: "bills".into(), filter: String::new() });
    shop.show("bills", 1);
    shop.click("Edit");
    write(&mut shop, "X");
    db.change_alone(|w| {
        let level = Field::new("level", Type::String).default_value("new");
        let fill = [("level".to_owned(), "gold".into())];
        w.add_fields("bills", vec![level], &fill.into_iter().collect())
    })
    .unwrap();
    shop.settle();
    assert!(shop.has_input("AdaX") && shop.has_input("gold"));
    // Nobody changed a value that the person saw, so the first save works.
    shop.click("Save changes");
    assert!(shop.has("Saved record 1 in bills"));
    assert_eq!(shop.value("bills | select name"), "AdaX");
    assert_eq!(shop.value("bills | select level"), "gold");

    // The form of a new record gets the default.
    shop.click("Add record");
    write(&mut shop, "Bo");
    db.change_alone(|w| {
        let state = Field::new("state", Type::String).default_value("open");
        w.add_fields("bills", vec![state], &Default::default())
    })
    .unwrap();
    shop.settle();
    assert!(shop.has_input("Bo") && shop.has_input("open"));
    shop.click("Save record");
    let query =
        "bills | where name = \"Bo\" and level = \"new\" and state = \"open\" | agg count()";
    assert_eq!(shop.value(query), "1");
}

#[test]
fn a_record_that_changed_after_the_question_is_not_deleted() {
    for button in ["Delete record", "Delete for ever"] {
        let mut shop = Shop::new("delete-changed");
        let db = shop.ui.state_mut().workspace().database().clone();
        // Nothing links to an item.
        shop.show("items", 1);
        shop.click("More for this record");
        shop.click("Delete");
        db.change_alone(|w| {
            let items = w.catalog().collection("items")?;
            let quantity = items.field("quantity").unwrap();
            w.update("items", 1, &[(quantity, Value::Int(77))])
        })
        .unwrap();
        shop.click(button);
        assert!(shop.has("Nothing was deleted: this record changed"));
        assert_eq!(shop.value("items | where id = 1 | select quantity"), "77");
        shop.click("More for this record");
        shop.click("Delete");
        shop.click(button);
        assert_eq!(shop.value("items | where id = 1 | agg n = count()"), "0");
    }
}

/// Another program can have changed the names, and then another collection can have the old one.
#[test]
fn a_form_stays_at_its_record_when_the_names_change() {
    let mut shop = Shop::new("renamed");
    let db = shop.ui.state_mut().workspace().database().clone();
    let name = shop.value("customers | where id = 1 | select name");
    shop.show("customers", 1);
    shop.click("Edit");
    shop.ui.get_by_label_contains("name  (").focus();
    shop.settle();
    shop.ui.key_press(Key::End);
    shop.ui.get_by_label_contains("name  (").type_text("X");
    shop.settle();
    db.change_alone(|w| {
        w.rename_field("customers", "name", "title")?;
        w.rename_collection("customers", "clients")?;
        w.reuse_names(&["customers".to_owned()])?;
        w.create_collection("customers", vec![Field::new("name", Type::String)])?;
        w.insert("customers", Some(1), &[Value::Str("other".into())])
    })
    .unwrap();
    shop.settle();
    assert!(shop.has("title  (") && shop.has("Record 1 in clients"));
    shop.click("Save changes");
    assert!(shop.has("Saved record 1 in clients"));
    assert_eq!(shop.value("clients | where id = 1 | select title"), format!("{name}X"));
    assert_eq!(shop.value("customers | where id = 1 | select name"), "other");
    // The table shows the collection that has the name now.
    shop.go(Action::Browse { collection: "clients".into(), filter: String::new() });
    assert!(shop.has("title"));
}
