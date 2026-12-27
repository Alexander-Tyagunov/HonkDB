//! The same queries as for the server, see `tests/conformance/README.md`.

use std::time::{Duration, Instant};

use eframe::egui::epaint::text::MissingGlyphPolicy;
use lobster_core::{Computed, Database};
use serde_json::Value as Json;

use super::Shop;

fn cases() -> Vec<Json> {
    let cases = include_str!("../../../../tests/conformance/language.json");
    let mut cases: Json = serde_json::from_str(cases).unwrap();
    serde_json::from_value(cases["cases"].take()).unwrap()
}

/// Makes the collections and the records of the cases.
pub fn fill(db: &Database) {
    let changes = &cases()[0]["json"]["changes"];
    db.change_alone(|writer| {
        for change in changes.as_array().unwrap() {
            let name = change["collection"].as_str().unwrap();
            if change["op"] == "insert" {
                writer.insert_json(name, change["record"].as_object().unwrap())?;
                continue;
            }
            let fields = serde_json::from_value(change["fields"].clone()).unwrap();
            writer.create_collection(name, fields)?;
            let computed: Option<Vec<Computed>> =
                serde_json::from_value(change["computed"].clone()).unwrap();
            writer.set_computed(name, computed.unwrap_or_default())?;
        }
        Ok(())
    })
    .unwrap();
}

/// The app shows a box for a sign that its fonts do not have, and only a test stops there.
pub fn allow_all_signs(shop: &Shop) {
    shop.ui.ctx.set_missing_glyph_policy(MissingGlyphPolicy::Tofu);
}

/// Runs each query in the window.
pub fn check(shop: &mut Shop) {
    for case in &cases()[1..] {
        let json = &case["json"];
        // The app has its own limit.
        if json.get("max_rows").is_some() {
            continue;
        }
        let params = json.get("params").map(Json::to_string).unwrap_or_default();
        let zone = json["zone"].as_str().unwrap_or_default();
        let query = json["query"].as_str().unwrap();
        shop.start_query(query, &params, zone);
        let start = Instant::now();
        while !shop.ui.state_mut().workspace().query.is_ready() {
            assert!(start.elapsed() < Duration::from_secs(20), "{}", case["name"]);
            shop.ui.run_steps(1);
        }
        let answer = shop.ui.state_mut().workspace().query.json();
        let (wanted, name) = (&case["answer"], &case["name"]);
        assert_eq!(answer["error"]["code"], wanted["code"], "{name}: {answer}");
        for part in ["start", "end"] {
            assert_eq!(answer["error"][part], wanted["has"]["error"][part], "{name}: {answer}");
        }
        for part in ["columns", "types", "rows"] {
            assert_eq!(answer[part], wanted["has"][part], "{name}");
        }
    }
}

#[test]
fn a_query_means_the_same_in_the_desktop_app() {
    let mut shop = Shop::new("language");
    allow_all_signs(&shop);
    fill(shop.ui.state_mut().workspace().database());
    check(&mut shop);
}
