//! A collection with files has plots, and no plot has a file.

use lobster_core::{Field, File, Type};

use super::*;

/// Two files with one name and different contents.
const CONTENTS: [&str; 2] = ["the first content", "the second content"];

fn fill(writer: &mut Writer<'_>) -> lobster_core::Result<()> {
    writer.create_collection("scans", vec![Field::new("name", Type::File)])?;
    let sales = vec![
        Field::new("photo", Type::File),
        Field::new("scan", Type::Link("scans".into())),
        Field::new("state", Type::String),
        Field::new("total", Type::Int),
    ];
    writer.create_collection("sales", sales)?;
    for (i, content) in CONTENTS.iter().enumerate() {
        let file = json!({ "name": "scan.txt", "text": content });
        let id = writer.insert_json("scans", json!({ "name": file }).as_object().unwrap())?;
        let sale = json!({ "photo": file, "scan": id, "state": "open", "total": i });
        writer.insert_json("sales", sale.as_object().unwrap())?;
    }
    Ok(())
}

fn hashes() -> [String; 2] {
    CONTENTS.map(|content| hex(&File::new("a", None, content.as_bytes()).unwrap().sha256()))
}

fn plot(kind: &str, x: Option<&str>, more: &Json) -> Json {
    let mut plot = json!({ "kind": kind, "x": x, "y": null, "bucket": null, "split": null,
        "measure": "count", "field": null, "order": "natural", "limit": null });
    for (name, value) in more.as_object().unwrap() {
        plot[name] = value.clone();
    }
    plot
}

fn of_a_file(path: &str) -> Vec<Json> {
    let one = ["bars", "line", "area", "progression", "pie", "donut", "histogram"];
    let mut all: Vec<Json> = one.iter().map(|kind| plot(kind, Some(path), &json!({}))).collect();
    for kind in ["grouped", "stacked", "shares", "heatmap"] {
        all.push(plot(kind, Some(path), &json!({ "split": "state" })));
        all.push(plot(kind, Some("state"), &json!({ "split": path })));
    }
    all.push(plot("points", Some(path), &json!({ "y": "total" })));
    all.push(plot("points", Some("total"), &json!({ "y": path })));
    for measure in ["sum", "avg", "min", "max"] {
        all.push(plot("number", None, &json!({ "measure": measure, "field": path })));
    }
    all
}

#[tokio::test(flavor = "multi_thread")]
async fn no_plot_takes_a_file() {
    let web = Web::start_of(program(), fill).await;
    let bo = web.sign_in("bo").await;
    let sources =
        [json!({ "collection": "sales" }), json!({ "query": "sales | where total >= 0" })];
    for (of, path) in sources.iter().flat_map(|of| [(of, "photo"), (of, "scan.name")]) {
        for plot in of_a_file(path) {
            let draw = json!({ "act": "draw", "of": of, "plot": plot, "size": [800, 400] });
            let shown = web.call(&bo, "/api/plot", &draw).await;
            assert_eq!(shown.status, 200, "{plot}: {}", shown.body);
            let answer = shown.json();
            let reason = answer["refusal"]["message"].as_str().unwrap();
            assert!(reason.contains(&format!("'{path}' is a ")), "{plot}: {reason}");
            assert_eq!(answer["picture"], Json::Null, "{plot}");
            let files = json!({ "act": "files", "of": of, "plot": plot });
            let saved = web.call(&bo, "/api/plot", &files).await;
            assert_eq!(saved.status, 422, "{plot}: {}", saved.body);
            for text in [&shown.body, &saved.body] {
                assert!(hashes().iter().all(|hash| !text.contains(hash)), "{text}");
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_collection_with_files_still_has_plots() {
    let web = Web::start_of(program(), fill).await;
    let bo = web.sign_in("bo").await;
    let first = json!({ "act": "draw", "of": { "collection": "sales" }, "plot": null,
        "size": [800, 400] });
    let first = web.call(&bo, "/api/plot", &first).await.json();
    assert_eq!((&first["refusal"], &first["plot"]["x"]), (&Json::Null, &json!("state")));
    assert!(!first["controls"].to_string().contains("photo"), "{first}");
    let [first_hash, second_hash] = hashes();
    // The linked records have a file in the field `name`, so only their ids are there.
    for (path, group) in [("state", "open"), ("scan", "1")] {
        let body = json!({ "act": "files", "of": { "collection": "sales" },
            "plot": plot("bars", Some(path), &json!({})) });
        let about = web.call(&bo, "/api/plot", &body).await.json();
        for kind in ["svg", "html", "shown", "exact"] {
            let mut body = body.clone();
            (body["file"], body["state"]) = (kind.into(), about["state"].clone());
            let answer = web.call(&bo, "/api/plot", &body).await;
            assert_eq!(answer.status, 200, "{kind}: {}", answer.body);
            let file = answer.json()["file"].as_str().unwrap().to_owned();
            let is_there = match kind {
                "svg" | "html" => file.contains(&format!(">{group}</")),
                _ => file.contains(&format!("\n{group},")),
            };
            assert!(is_there, "{kind}: {file}");
            for hidden in ["scan.txt", first_hash.as_str(), second_hash.as_str()] {
                assert!(!answer.body.contains(hidden), "{kind}: {}", answer.body);
            }
        }
    }
}
