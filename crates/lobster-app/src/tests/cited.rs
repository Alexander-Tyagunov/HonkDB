//! A person pastes what an agent cited: a record, or the query of a total.

use eframe::egui::{Event, Key, accesskit::Role};
use egui_kittest::kittest::Queryable;
use lobster_core::{Timestamp, Value, Zone};

use super::Shop;
use crate::app::Action;
use crate::workspace::View;

const UNKNOWN: &str = "The history does not say if they changed since then.";

impl Shop {
    fn paste(&mut self, text: &str) {
        self.ui.event(Event::Paste(text.to_owned()));
        self.settle();
    }

    /// Opens "Go to" and pastes a text there.
    fn go_to(&mut self, text: &str) {
        self.ui.get_by_label_contains("Go to").click();
        self.settle();
        self.paste(text);
    }

    /// The citation of order 17 after the last change.
    fn order(&mut self, fields: &str) -> String {
        let change = self.ui.state_mut().workspace().database().read().unwrap().last_change();
        let at = Timestamp::now().to_string();
        let (second, part) = at.trim_end_matches('Z').split_once('.').unwrap_or((&at[..19], ""));
        let change = change.unwrap().unwrap();
        format!(
            "[orders 17](#record/orders/17?fields={fields}&at={second}.{:0<3}Z&change={change})",
            &part[..part.len().min(3)]
        )
    }

    fn change_order(&mut self, field: usize, value: &str) {
        let db = self.ui.state_mut().workspace().database();
        let ty =
            db.read().unwrap().catalog().collection("orders").unwrap().fields[field].ty.clone();
        let value = Value::from_text(value, &ty, Zone::UTC).unwrap();
        db.change_alone(|writer| writer.update("orders", 17, &[(field, value.clone())])).unwrap();
        self.settle();
    }

    fn query_text(&mut self) -> String {
        self.ui.state_mut().workspace().query.text().to_owned()
    }
}

#[test]
fn a_cited_record_opens_and_says_if_its_fields_changed() {
    let mut shop = Shop::new("cited-record");
    let citation = shop.order("customer,status");
    shop.go_to(&citation);
    assert!(!shop.has("Record 17 in orders"), "only the person opens it");
    shop.click("Open the cited record orders 17");
    assert!(shop.has("Record 17 in orders"));
    assert!(shop.has("These fields were cited: customer, status."));
    assert!(shop.has("customer, cited") && !shop.has("total, cited"));
    assert!(shop.has("They have the same values now."));
    // A field that nobody cited changes nothing here.
    shop.change_order(4, "late");
    assert!(shop.has("They have the same values now."));
    let status = shop.value("orders | where id = 17 | select status");
    let other = if status == "paid" { "open" } else { "paid" };
    shop.change_order(1, other);
    assert!(shop.has("They changed since then."));
    // The panel shows the time, so a number that says something else gives no answer, and neither does a
    // time that is still to come.
    let now = shop.order("customer,status");
    let time =
        |text: &str| text[text.find("&at=").unwrap() + 4..].chars().take(24).collect::<String>();
    let (then, now_time) = (time(&citation), time(&now));
    let no_number = |text: &str| format!("{})", &text[..text.find("&change=").unwrap()]);
    for (text, expected) in [
        (no_number(&citation), "They changed since then."),
        (now.clone(), "They have the same values now."),
        (now.replace(&now_time, &then), UNKNOWN),
        (now.replace(&now_time, "1999-01-01T00:00:00.000Z"), UNKNOWN),
        (now.replace(&now_time, "2099-01-01T00:00:00.000Z"), UNKNOWN),
        (no_number(&now).replace(&now_time, "2099-01-01T00:00:00.000Z"), UNKNOWN),
        (citation.clone(), "They changed since then."),
    ] {
        shop.go_to(&text);
        shop.ui.key_press(Key::Enter);
        shop.settle();
        assert!(shop.has(expected), "{text}");
    }
    if let Some(folder) = std::env::var_os("SHOTS") {
        let folder = std::path::Path::new(&folder);
        shop.ui.render().unwrap().save(folder.join("app-cited.png")).unwrap();
    }
    // The same citation in the help, for another record: the panel follows it.
    shop.click("Help");
    shop.look_for(&citation.replace("orders/17", "orders/18"));
    assert!(shop.has("The record of this citation"));
    shop.ui.key_press(Key::Enter);
    shop.settle();
    assert!(shop.has("Record 18 in orders") && shop.has("They have the same values now."));
}

#[test]
fn a_citation_that_the_history_cannot_check_says_so() {
    let mut shop = Shop::new("cited-unknown");
    let citation = shop.order("status");
    for (text, expected) in [
        (citation.replace("fields=status", "fields=status,secret"), "The history does not say"),
        (citation.replace("change=", "change=99"), "The history does not say"),
        (citation.replace("orders/17", "orders/99999999"), "This record does not exist anymore."),
    ] {
        shop.go_to(&text);
        shop.ui.key_press(Key::Enter);
        shop.settle();
        assert!(shop.has(expected), "{text}");
        assert!(!shop.has("secret"));
    }
}

#[test]
fn a_wrong_citation_opens_nothing() {
    let mut shop = Shop::new("cited-wrong");
    let citation = shop.order("status");
    let run = "#record/orders | take 1";
    for text in [&citation.replace("orders/", "nothing/"), &citation.replace("&at", "&on"), run] {
        shop.go_to(text);
        assert!(shop.has("This is no citation of a record in this database."), "{text}");
        shop.ui.key_press(Key::Enter);
        shop.settle();
        shop.ui.key_press(Key::Escape);
        shop.settle();
        assert_eq!(shop.ui.state_mut().workspace().view, View::Records);
        assert!(!shop.has("Record 17 in"));
    }
}

#[test]
fn a_citation_does_not_close_an_edit() {
    let mut shop = Shop::new("cited-edit");
    let citation = shop.order("status");
    shop.go(Action::ShowRecord { collection: "orders".into(), id: 3 });
    shop.click("Edit");
    shop.go_to(&citation);
    shop.ui.key_press(Key::Enter);
    shop.settle();
    assert!(shop.has("Save or discard these changes first."));
    assert!(shop.has("Record 3 in orders"));
}

#[test]
fn a_cited_query_waits_in_the_editor_until_a_person_runs_it() {
    let mut shop = Shop::new("cited-query");
    let query = "orders # all of them\n| where status = $status | agg n = count()";
    let text = format!(
        "Query of 2026-12-26T05:20:11.120Z, after change 7:\n```lobsterquery\n{query}\n```\n\
         with the params:\n```json\n{{\"status\":\"paid\"}}\n```"
    );
    shop.go_to(&text);
    assert_eq!(shop.ui.state_mut().workspace().view, View::Query);
    assert_eq!(shop.query_text(), query);
    // Its values are in their own input, and it is open.
    let values = "{\"status\":\"paid\"}";
    assert!(shop.has("Values for the names with a $, as JSON") && shop.has_text(values));
    assert!(!shop.has("Read ") && !shop.has("rows in"), "nothing ran");
    // In the editor, only the query stays too, and each sign is visible.
    shop.ui.query_all_by_role(Role::MultilineTextInput).next().unwrap().focus();
    shop.ui.run_steps(2);
    shop.paste("Query of X:\n```lobsterquery\norders | take 2 # \u{202e}x\n```");
    assert_eq!(shop.query_text(), "orders | take 2 # \u{202e}x");
    assert!(shop.has(r"With their codes, it is: orders | take 2 # \u{202e}x"));
    assert!(!shop.has_text(values) && !shop.has("Read "));
    shop.click("Run query");
    assert!(shop.has("2 rows"));
    // Another text goes in as it is.
    shop.ui.get_by_role(Role::MultilineTextInput).focus();
    shop.ui.run_steps(2);
    shop.paste("abc");
    assert!(shop.query_text().contains("abc") && shop.query_text().contains("take 2"));
}
