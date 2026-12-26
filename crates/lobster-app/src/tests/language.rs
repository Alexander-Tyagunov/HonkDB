//! The same queries as for the server, see `tests/conformance/README.md`.

use std::time::{Duration, Instant};

use eframe::egui::epaint::text::MissingGlyphPolicy;
use lobster_core::{Computed, Database};
use serde_json::Value as Json;

use super::Shop;
use crate::workspace::View;

/// Makes the collections and the records of the cases.
fn fill(db: &Database, changes: &Json) {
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

#[test]
fn a_query_means_the_same_in_the_desktop_app() {
    let cases = include_str!("../../../../tests/conformance/language.json");
    let cases: Json = serde_json::from_str(cases).unwrap();
    let (data, queries) = cases["cases"].as_array().unwrap().split_first().unwrap();
    let mut shop = Shop::new("language");
    let db = shop.ui.state_mut().workspace().database().clone();
    fill(&db, &data["json"]["changes"]);
    shop.ui.state_mut().workspace().view = View::Query;
    // The app shows a box for a sign that its fonts do not have, and only a test stops there.
    shop.ui.ctx.set_missing_glyph_policy(MissingGlyphPolicy::Tofu);
    for case in queries {
        // The editor has only the text of the query.
        let json = case["json"].as_object().unwrap();
        if json.len() > 1 {
            continue;
        }
        let ctx = shop.ui.ctx.clone();
        shop.ui.state_mut().workspace().query.run(
            &ctx,
            &db.clone().into(),
            json["query"].as_str().unwrap().into(),
        );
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
