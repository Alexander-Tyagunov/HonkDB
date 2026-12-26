//! Tests of the dialog that deletes the complete history.

use super::*;

const YES: &str = "I know that nobody can undo this";
const DELETE: &str = "Delete the history for ever";

impl Shop {
    fn changes(&mut self) -> usize {
        let db = self.ui.state_mut().workspace().database();
        db.read().unwrap().changes(None, 100).unwrap().len()
    }

    fn keeps_history(&mut self) -> bool {
        let db = self.ui.state_mut().workspace().database();
        db.read().unwrap().catalog().history.is_some()
    }
}

#[test]
fn the_history_goes_away_only_after_a_yes() {
    let mut shop = Shop::new("delete-history");
    let before = shop.changes();
    let customers = shop.value("customers | agg count()");
    assert!(before > 0);
    shop.click("History");
    shop.click("Delete the history");
    if let Ok(path) = std::env::var("LOBSTER_PICTURE") {
        picture(&mut shop.ui, false, Path::new(&path));
    }
    assert!(shop.has("Your records stay as they are now.") && shop.has(AFTER_PURGE));

    // Without the yes, the button does nothing.
    shop.click(DELETE);
    assert!(shop.keeps_history() && shop.changes() == before);

    // A new dialog asks again.
    shop.click(YES);
    shop.click("Cancel");
    assert!(!shop.has(YES));
    shop.click("Delete the history");
    shop.click(DELETE);
    assert!(shop.keeps_history() && shop.changes() == before);

    shop.ui.key_press(Key::Escape);
    shop.settle();
    assert!(!shop.has(YES) && shop.keeps_history());

    shop.click("Delete the history");
    shop.click(YES);
    shop.click(DELETE);
    assert!(shop.has("Deleted the complete history.") && shop.has(AFTER_PURGE));
    assert!(!shop.keeps_history());
    assert!(shop.has("This database does not keep its earlier changes."));
    assert_eq!(shop.value("customers | agg count()"), customers);

    // A new history starts empty, and the old changes do not come back.
    shop.click("Keep a history");
    assert!(shop.keeps_history());
    assert!(shop.changes() <= 1);
}

#[test]
fn the_dialog_stays_until_the_answer_arrives() {
    let mut shop = Shop::new("delete-history-wait");
    let before = shop.changes();
    shop.click("History");
    shop.click("Delete the history");
    shop.click(YES);
    // Another write is open, so this one waits.
    let db = shop.ui.state_mut().workspace().database().clone();
    let writer = db.write().unwrap();
    shop.ui.get_by_label(DELETE).click();
    shop.ui.run_steps(5);
    assert!(shop.has("Deleting the history"));
    // The dialog waits for the answer.
    shop.ui.key_press(Key::Escape);
    shop.ui.run_steps(5);
    assert!(shop.has("Deleting the history"));
    assert_eq!(shop.changes(), before);
    drop(writer);
    shop.settle();
    assert!(!shop.keeps_history());
}

/// Renames customer 1 and shows its earlier name on the page "Ask a query". Gives the text of the query.
fn show_earlier_name(shop: &mut Shop) -> String {
    let db = shop.ui.state_mut().workspace().database().clone();
    let last = db.read().unwrap().changes(None, 1).unwrap()[0].number;
    let rename = |name: &'static str| {
        db.change(move |writer| {
            let field = writer.catalog().collection("customers")?.field("name")?;
            writer.update("customers", 1, &[(field, Value::Str(name.into()))])
        })
        .unwrap();
    };
    rename("Zoe Earlier");
    rename("Zoe Now");
    let query = format!("customers as of change {} | where id = 1", last + 1);
    shop.go(Action::Query(query.clone()));
    assert!(shop.has("Zoe Earlier"));
    query
}

#[test]
fn an_earlier_result_of_a_query_goes_away_with_the_history() {
    let mut shop = Shop::new("delete-history-query");
    let query = show_earlier_name(&mut shop);
    shop.click("History");
    shop.click("Delete the history");
    shop.click(YES);
    shop.click(DELETE);
    assert!(!shop.keeps_history());
    shop.click("Ask a query");
    assert!(!shop.has("Zoe Earlier"));
    assert_eq!(shop.ui.state_mut().workspace().query.text(), query);
    shop.click("Run query");
    assert!(!shop.has("Zoe Earlier"));
}

#[test]
fn an_earlier_result_of_a_query_goes_away_with_a_purge() {
    let mut shop = Shop::new("purge-query");
    show_earlier_name(&mut shop);
    // An order would keep the customer.
    let db = shop.ui.state_mut().workspace().database().clone();
    let id = db
        .change(|writer| {
            let customers = writer.catalog().collection("customers")?;
            let mut values = vec![Value::Null; customers.fields.len()];
            values[customers.field("name")?] = Value::Str("Ada".into());
            writer.insert("customers", None, &values)
        })
        .unwrap();
    shop.show("customers", id);
    shop.click("More for this record");
    shop.click("Delete");
    shop.click("Delete for ever");
    assert!(shop.has(AFTER_PURGE) && !shop.has("Zoe Earlier"));
}
