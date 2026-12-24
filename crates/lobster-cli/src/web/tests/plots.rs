//! The plots of the page: the server makes them, and the page only paints them.

use lobster_core::{Field, Type};

use super::*;

const KINDS: [&str; 13] = [
    "number",
    "bars",
    "grouped",
    "stacked",
    "shares",
    "line",
    "area",
    "progression",
    "pie",
    "donut",
    "points",
    "histogram",
    "heatmap",
];

fn fill(writer: &mut Writer<'_>) -> lobster_core::Result<()> {
    let sales = vec![
        Field::new("day", Type::Date),
        Field::new("state", Type::String),
        Field::new("total", Type::Decimal),
        Field::new("weight", Type::Float),
    ];
    writer.create_collection("sales", sales)?;
    for i in 0..24 {
        let state = ["=paid", "<b>open</b>", "sent"][i % 3];
        let record = json!({ "day": format!("2026-{:02}-10", i % 6 + 1), "state": state,
            "total": format!("{}.25", i * 10), "weight": i as f64 / 3.0 });
        writer.insert_json("sales", record.as_object().unwrap())?;
    }
    Ok(())
}

fn settings(kind: &str) -> Json {
    let mut plot = json!({ "kind": kind, "x": "state", "y": null, "bucket": null, "split": null,
        "measure": "count", "field": null, "order": "natural", "limit": null });
    match kind {
        "bars" => plot["order"] = "largest".into(),
        "number" => plot["x"] = Json::Null,
        "histogram" => plot["x"] = "weight".into(),
        "points" => (plot["x"], plot["y"]) = ("weight".into(), "total".into()),
        "line" | "area" | "progression" | "heatmap" | "grouped" | "stacked" | "shares" => {
            (plot["x"], plot["bucket"]) = ("day".into(), "month".into());
            if kind != "progression" {
                plot["split"] = "state".into();
            }
        }
        _ => {}
    }
    plot
}

fn draw(plot: &Json) -> Json {
    json!({ "act": "draw", "of": { "collection": "sales" }, "plot": plot, "size": [800, 400] })
}

#[tokio::test(flavor = "multi_thread")]
async fn each_kind_of_plot_comes_ready_to_draw() {
    let web = Web::start_of(program(), fill).await;
    let bo = web.sign_in("bo").await;
    for kind in KINDS {
        let answer = web.call(&bo, "/api/plot", &draw(&settings(kind))).await;
        let shown = answer.json();
        assert_eq!((answer.status, &shown["refusal"]), (200, &Json::Null), "{kind}: {shown}");
        assert_eq!(shown["plot"], settings(kind), "{kind}");
        assert!(shown["query"].as_str().unwrap().starts_with("sales"), "{kind}");
        let picture = &shown["picture"];
        assert!(!picture["marks"].as_array().unwrap().is_empty(), "{kind}");
        // A single number is short in the picture, and its hint has all digits.
        assert!(!picture["spots"].as_array().unwrap().is_empty(), "{kind}");
        assert!(!shown["table"]["rows"].as_array().unwrap().is_empty(), "{kind}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plot_changes_by_the_choices_that_the_server_gave() {
    let web = Web::start_of(program(), fill).await;
    let bo = web.sign_in("bo").await;
    let mut request = draw(&Json::Null);
    let mut shown = web.call(&bo, "/api/plot", &request).await.json();
    let count = shown["controls"][0]["choices"].as_array().unwrap().len();
    assert!(count >= KINDS.len(), "{shown}");
    for i in 0..count {
        let control = &shown["controls"][0];
        let choice = control["choices"][i].clone();
        request["change"] = json!({ "control": control["name"], "choice": choice });
        request["plot"] = shown["plot"].clone();
        shown = web.call(&bo, "/api/plot", &request).await.json();
        assert_eq!(shown["refusal"], Json::Null, "{choice}: {shown}");
        assert_eq!(shown["controls"][0]["selected"], i, "{choice}");
    }
    request["change"]["choice"] = "Hologram".into();
    assert_eq!(web.call(&bo, "/api/plot", &request).await.status, 422);
}

/// WEB-21: no text of a request comes into a query, only a name that the schema has.
#[tokio::test(flavor = "multi_thread")]
async fn settings_cannot_carry_a_query() {
    let web = Web::start_of(program(), fill).await;
    let bo = web.sign_in("bo").await;
    let bad = "state | take 1";
    for name in ["x", "split", "field"] {
        let mut plot = settings("bars");
        plot[name] = bad.into();
        if name == "field" {
            plot["measure"] = "sum".into();
        }
        let shown = web.call(&bo, "/api/plot", &draw(&plot)).await.json();
        assert!(shown["refusal"]["message"].is_string(), "{name}: {shown}");
        assert_eq!(shown["picture"], Json::Null, "{name}");
        // The person can still change the settings.
        assert!(!shown["controls"].as_array().unwrap().is_empty(), "{name}");
    }
    let mut other = draw(&settings("bars"));
    other["of"] = json!({ "collection": "sales | take 1" });
    assert_eq!(web.call(&bo, "/api/plot", &other).await.status, 422);
    for (name, value) in [
        ("kind", json!("cake")),
        ("measure", json!("eval")),
        ("extra", json!(1)),
        ("limit", json!(-1)),
    ] {
        let mut plot = settings("bars");
        plot[name] = value;
        assert_eq!(web.call(&bo, "/api/plot", &draw(&plot)).await.status, 400, "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_files_of_a_plot_are_safe_to_share() {
    let web = Web::start_of(program(), fill).await;
    let bo = web.sign_in("bo").await;
    let body = json!({ "act": "files", "of": { "query": "sales | where total > 5" },
        "plot": settings("bars") });
    let answer = web.call(&bo, "/api/plot", &body).await;
    assert_eq!(answer.status, 200, "{}", answer.body);
    // Not even the condition of the query is in a file.
    assert!(!answer.body.contains("where total") && !answer.body.contains("sales"));
    // A browser never gets a file as a page of the app.
    assert_eq!(answer.header("content-type"), Some("application/json"));
    let files = answer.json();
    let text = |name: &str| files[name].as_str().unwrap().to_owned();
    for part in ["<script", "<b>", "bo\"", web.dir.to_str().unwrap(), &web.host()] {
        assert!(!text("html").contains(part) && !text("svg").contains(part), "{part}");
    }
    assert!(text("html").contains("default-src 'none'"));
    assert!(text("embed").contains("sandbox=\"\""));
    let csv = files["csv"]["shown"].as_str().unwrap();
    assert!(csv.contains("'=paid") && !csv.contains("\n=paid"), "{csv}");
    assert!(files["names"]["csv"].as_str().unwrap().ends_with(".csv"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chart_of_the_page_gets_the_same_files() {
    let web = Web::start().await;
    let bo = web.sign_in("bo").await;
    let chart = json!({ "act": "shown", "title": "../x", "kind": "heatmap", "x_name": "month",
        "value_name": "records", "split_name": "state", "groups": ["May", "June"], "zone": "UTC",
        "series": [{ "name": "<i>", "values": [1.5, null] }, { "name": "b", "values": [2, 3] }] });
    let answer = web.call(&bo, "/api/plot", &chart).await;
    assert_eq!(answer.status, 200, "{}", answer.body);
    let files = answer.json();
    assert_eq!(files["names"]["png"], "x.png");
    assert!(!files["html"].as_str().unwrap().contains("<i>"));
    // A view in 3D needs all numbers.
    assert_eq!(files["solid"], Json::Null);
    let mut whole = chart.clone();
    whole["series"][0]["values"] = json!([1.5, 4]);
    let files = web.call(&bo, "/api/plot", &whole).await.json();
    let solid = files["solid"]["html"].as_str().unwrap();
    assert!(solid.contains("script-src 'sha256-") && !solid.contains("<i>"));
    for part in ["bo\"", web.dir.to_str().unwrap(), &web.host()] {
        assert!(!solid.contains(part), "{part}");
    }
    let embed = files["solid"]["embed"].as_str().unwrap();
    assert!(embed.contains("sandbox=\"allow-scripts\"") && !embed.contains("same-origin"));
    for (name, value) in [
        ("groups", json!(["May"])),
        ("groups", json!([])),
        ("kind", json!("line")),
        ("places", json!([1])),
        ("zone", json!("../etc")),
    ] {
        let mut wrong = chart.clone();
        wrong[name] = value;
        assert_eq!(web.call(&bo, "/api/plot", &wrong).await.status, 400, "{name}");
    }
}

/// The files come from a new query, so they need the same session as each other request.
#[tokio::test(flavor = "multi_thread")]
async fn a_person_who_signed_out_gets_no_files() {
    let web = Web::start_of(program(), fill).await;
    let bo = web.sign_in("bo").await;
    // The connections of the sign-in end.
    tokio::time::sleep(Duration::from_millis(700)).await;
    let body =
        json!({ "act": "files", "of": { "collection": "sales" }, "plot": settings("points") });
    web.delay.store(500, Ordering::Relaxed);
    let sign_out = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        web.call(&bo, "/api/sign-out", &json!({})).await.status
    };
    let (answer, status) = tokio::join!(web.call(&bo, "/api/plot", &body), sign_out);
    assert_eq!((status, answer.status), (200, 401), "{}", answer.body);
    web.delay.store(0, Ordering::Relaxed);
    assert_eq!(web.call(&bo, "/api/plot", &body).await.status, 401);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_for_files_cannot_get_more_than_a_chart_has() {
    let web = Web::start_of(program(), fill).await;
    let bo = web.sign_in("bo").await;
    let files =
        json!({ "act": "files", "of": { "collection": "sales" }, "plot": settings("points") });
    for (kind, limit) in [("points", 5_001), ("bars", 1_201), ("pie", 7)] {
        let mut wrong = files.clone();
        wrong["plot"] = settings(kind);
        wrong["plot"]["limit"] = limit.into();
        assert_eq!(web.call(&bo, "/api/plot", &wrong).await.status, 422, "{kind}");
    }
    for name in ["max_rows", "limit", "skip"] {
        let mut wrong = files.clone();
        wrong[name] = 100_000.into();
        assert_eq!(web.call(&bo, "/api/plot", &wrong).await.status, 400, "{name}");
    }
    let mut part = files.clone();
    part["plot"]["limit"] = 2.into();
    let answer = web.call(&bo, "/api/plot", &part).await.json();
    let text = "The file contains the values of 2 single records: weight, total.";
    assert_eq!(answer["warning"], text, "{answer}");
    for numbers in ["shown", "exact"] {
        let csv = answer["csv"][numbers].as_str().unwrap();
        assert_eq!(csv.lines().count(), 3, "{csv}");
        assert!(!csv.contains("state") && !csv.contains("day"), "{csv}");
    }
    assert_eq!(answer["fields"], json!(["weight", "total"]));
}
