//! A query with values apart from its text, and with its own time zone.

use std::path::Path;

use eframe::egui::accesskit::Role;
use egui_kittest::kittest::Queryable;

use super::Shop;
use crate::app::Action;
use crate::values::ValuesInput;

const NO_PLOT: &str = "A plot uses no values and no other time zone.";

pub const DAYS: &str = "orders | sort id | take 1 | select status = $status, day = date($at), at = $at\n| where day = day";
pub const PARAMS: &str =
    r#"{"status": "paid\" | drop", "at": {"type": "timestamp", "value": "2025-12-31T20:00:00Z"}}"#;

/// The text of the first table in an Excel file.
pub fn cells(path: &Path) -> String {
    let tabs = lobster_import::read_tabs(path).unwrap();
    format!("{:?}", tabs[0].source(1).unwrap().rows)
}

impl Shop {
    /// Finds the text of an input with more than one line.
    pub fn has_text(&self, text: &str) -> bool {
        let mut inputs = self.ui.query_all_by_role(Role::MultilineTextInput);
        inputs.any(|input| input.value().as_deref() == Some(text))
    }

    pub fn start_query(&mut self, query: &str, params: &str, zone: &str) {
        let ctx = self.ui.ctx.clone();
        let workspace = self.ui.state_mut().workspace();
        // This opens the page of the queries.
        workspace.go(&ctx, Action::Query(String::new()));
        let db = workspace.db().clone();
        workspace.query.run_with(&ctx, &db, query, ValuesInput::new(params, zone));
    }
}

#[test]
fn a_query_gets_its_values_and_its_zone_from_their_own_inputs() {
    let mut shop = Shop::new("values");
    // A name that needs a value opens the inputs.
    shop.go(Action::Query("orders | take 2".into()));
    assert!(!shop.has("Values for the names with a $"));
    shop.ui.get_by_role(Role::MultilineTextInput).focus();
    shop.ui.run_steps(2);
    shop.ui.get_by_role(Role::MultilineTextInput).type_text(" | where status = $s");
    shop.settle();
    shop.ui.run_steps(30);
    assert!(shop.has("Values for the names with a $, as JSON"));

    shop.start_query(DAYS, PARAMS, "Asia/Tokyo");
    shop.settle();
    assert!(shop.has("2026-01-01"), "the day in Tokyo");
    assert!(shop.has("2026-01-01 05:00"), "the times on the screen have the zone of the query");
    assert!(shop.has("paid\" | drop"), "the value is only a text");
    // The rows of the first step work too, although it does not use the values.
    assert!(shop.has(NO_PLOT) && shop.ui.query_by_label("Plot").is_none());

    shop.click("Export");
    assert!(shop.has("With the values and the time zone of the query"));
    let (ctx, path) = (shop.ui.ctx.clone(), shop.dir.join("days.xlsx"));
    shop.ui.state_mut().workspace().export_to(&ctx, path.clone());
    shop.settle();
    let file = cells(&path);
    assert!(file.contains("2026-01-01") && file.contains("| drop"), "{file}");
}

#[test]
fn wrong_values_say_what_is_wrong() {
    let mut shop = Shop::new("values-wrong");
    for (params, zone, text) in [
        ("{", "", "The values are not a JSON object."),
        ("{\"other\": 1}", "", "other"),
        ("", "Nowhere/Land", "Nowhere/Land"),
    ] {
        shop.start_query("orders | take 2", params, zone);
        shop.settle();
        assert!(shop.has(text), "{text}");
        assert!(!shop.has("2 rows") && shop.ui.query_by_label("Export").is_none());
    }
    shop.go(Action::Query("orders | take 2".into()));
    assert!(shop.has("2 rows"), "another query does not get the values");
}
