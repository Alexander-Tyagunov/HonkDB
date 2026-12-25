//! The plots of the page: the server makes them, and the page only paints them.

use std::collections::HashSet;

use lobster_core::{Field, Type};
use lobster_plot::{MAX_FILE, MAX_NAME};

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

impl Web {
    /// Asks for one file, as the window does when a person saves it.
    async fn chart_file(&self, person: &Person, chart: &Json, kind: &str, state: &Json) -> Answer {
        let mut body = chart.clone();
        (body["file"], body["state"]) = (kind.into(), state.clone());
        self.call(person, "/api/plot", &body).await
    }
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
        let spots = picture["spots"].as_array().unwrap();
        assert!(!spots.is_empty(), "{kind}");
        // The page finds each name by its number.
        let count = picture["names"].as_array().unwrap().len() as u64;
        let numbers = spots.iter().filter_map(|spot| spot["group"].as_u64());
        assert!(numbers.max() < Some(count), "{kind}: {shown}");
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
    let about = web.call(&bo, "/api/plot", &body).await;
    assert_eq!(about.status, 200, "{}", about.body);
    let about = about.json();
    assert!(about["embed"].as_str().unwrap().contains("sandbox=\"\""));
    assert!(about["names"]["csv"].as_str().unwrap().ends_with(".csv"));
    // The server makes a file only when a person saves it.
    assert_eq!(
        (&about["file"], &about["html"], &about["csv"]),
        (&Json::Null, &Json::Null, &Json::Null)
    );
    for kind in ["svg", "html", "shown", "exact"] {
        let answer = web.chart_file(&bo, &body, kind, &about["state"]).await;
        assert_eq!(answer.status, 200, "{}", answer.body);
        // Not even the condition of the query is in a file.
        assert!(!answer.body.contains("where total") && !answer.body.contains("sales"));
        // A browser never gets a file as a page of the app.
        assert_eq!(answer.header("content-type"), Some("application/json"));
        let answer = answer.json();
        assert_eq!(answer.as_object().unwrap().len(), 1, "{answer}");
        let text = answer["file"].as_str().unwrap();
        for part in ["<script", "<b>", "bo\"", web.dir.to_str().unwrap(), &web.host()] {
            // A CSV file has the text of a record as it is.
            let is_name = part == "<b>" && ["shown", "exact"].contains(&kind);
            assert!(is_name || !text.contains(part), "{kind}: {part}");
        }
        match kind {
            "svg" => assert!(text.starts_with("<svg")),
            "html" => assert!(text.contains("default-src 'none'")),
            _ => assert!(text.contains("'=paid") && !text.contains("\n=paid"), "{text}"),
        }
    }
    assert_eq!(web.chart_file(&bo, &body, "png", &Json::Null).await.status, 400);
}

#[tokio::test(flavor = "multi_thread")]
async fn incomplete_months_and_values_of_single_records_are_marked() {
    let web = Web::start_of(program(), fill).await;
    let bo = web.sign_in("bo").await;
    // Each month has only its tenth day.
    let shown = web.call(&bo, "/api/plot", &draw(&settings("line"))).await.json();
    let names = shown["table"]["names"].to_string();
    for (month, is_part) in [("2026-01", true), ("2026-02", false), ("2026-06", true)] {
        assert_eq!(names.contains(&format!("{month} (a part)")), is_part, "{names}");
    }
    let chart = json!({ "act": "shown", "kind": "line", "title": "x", "x_name": "month",
        "value_name": "n", "zone": "UTC", "groups": ["May", "June"], "parts": [false, true],
        "series": [{ "name": null, "values": [2, 1] }] });
    let csv = web.chart_file(&bo, &chart, "shown", &Json::Null).await.json();
    assert_eq!(csv["file"], "month,n\nMay,2\nJune (a part),1\n");

    let mut plot = settings("number");
    (plot["measure"], plot["field"]) = ("max".into(), "total".into());
    let body = json!({ "act": "files", "of": { "collection": "sales" }, "plot": plot });
    let about = web.call(&bo, "/api/plot", &body).await.json();
    let warning = about["warning"].as_str().unwrap();
    assert!(warning.contains("the exact value of a single record: "), "{warning}");
}

#[tokio::test(flavor = "multi_thread")]
async fn one_person_has_a_limit_for_plots_at_one_time() {
    let web = Web::start_of(program(), fill).await;
    let (anna, bo) = (web.sign_in("anna").await, web.sign_in("bo").await);
    // The connections of the sign-in end.
    tokio::time::sleep(Duration::from_millis(700)).await;
    let body = draw(&settings("bars"));
    let query = json!({ "query": "sales | group state | agg n = count()", "max_rows": 1000 });
    web.delay.store(500, Ordering::Relaxed);
    let plot = |person| web.call(person, "/api/plot", &body);
    // The automatic charts of a page are some queries at one time. They are no plots, so they go on.
    let chart = || web.call(&bo, "/api/query", &query);
    let late = async {
        tokio::time::sleep(Duration::from_millis(150)).await;
        tokio::join!(plot(&bo), plot(&anna), chart(), chart(), chart(), chart())
    };
    let four = async { tokio::join!(plot(&bo), plot(&bo), plot(&bo), plot(&bo)) };
    let ((a, b, c, d), (fifth, other, e, f, g, h)) = tokio::join!(four, late);
    for answer in [a, b, c, d, other, e, f, g, h] {
        assert_eq!(answer.status, 200, "{}", answer.body);
    }
    assert_eq!(fifth.status, 409, "{}", fifth.body);
    web.delay.store(0, Ordering::Relaxed);
    assert_eq!(plot(&bo).await.status, 200, "the places are free again");
}

/// A person reads what is in a file before the export, so it never has other numbers.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_with_other_numbers_than_the_window_is_refused() {
    let web = Web::start_of(program(), fill).await;
    let anna = web.sign_in("anna").await;
    let body = json!({ "act": "files", "of": { "collection": "sales" }, "plot": settings("bars") });
    let state = web.call(&anna, "/api/plot", &body).await.json()["state"].clone();
    assert_eq!(web.chart_file(&anna, &body, "exact", &state).await.status, 200);
    let changes = json!([{ "op": "insert", "collection": "sales", "record": { "state": "sent" } }]);
    let written = web.call(&anna, "/api/write", &json!({ "changes": changes })).await;
    assert_eq!(written.status, 200, "{}", written.body);
    let answer = web.chart_file(&anna, &body, "exact", &state).await;
    assert_eq!((answer.status, &answer.json()["error"]["code"]), (409, &"plot_changed".into()));
    // The new picture and its file are of one reading, so no later change can come between them.
    let mut newest = body.clone();
    (newest["file"], newest["is_new"]) = ("exact".into(), true.into());
    let answer = web.call(&anna, "/api/plot", &newest).await;
    assert_eq!(answer.status, 200, "{}", answer.body);
    let answer = answer.json();
    assert!(answer["file"].as_str().unwrap().contains("sent,9\n"), "{answer}");
    assert!(answer["picture"].is_object() && answer["fields"].is_array(), "{answer}");
    let file = web.chart_file(&anna, &body, "exact", &answer["state"]).await.json();
    assert_eq!(file["file"], answer["file"]);
}

/// 800 groups with 8 series, and names of 210 apostrophes that differ only in their last signs.
/// This is near the most that one query of the small test server can hold.
fn fill_with_long_names(writer: &mut Writer<'_>) -> lobster_core::Result<()> {
    let fields = vec![Field::new("name", Type::String), Field::new("state", Type::String)];
    writer.create_collection("sales", fields)?;
    let long = "'".repeat(210);
    for i in 0..6_400 {
        let (name, state) = (i / 8, i % 8);
        let record = json!({ "name": format!("{long}{name}"), "state": format!("{state}") });
        writer.insert_json("sales", record.as_object().unwrap())?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn long_names_cannot_make_a_large_answer() {
    let web = Web::start_of(program(), fill_with_long_names).await;
    let bo = web.sign_in("bo").await;
    let mut plot = settings("heatmap");
    (plot["x"], plot["bucket"]) = ("name".into(), Json::Null);
    let answer = web.call(&bo, "/api/plot", &draw(&plot)).await;
    let shown = answer.json();
    assert_eq!((answer.status, &shown["refusal"]), (200, &Json::Null), "{shown:.300}");
    let names: HashSet<&str> = shown["table"]["names"]
        .as_array()
        .unwrap()
        .iter()
        .map(|name| name.as_str().unwrap())
        .collect();
    assert_eq!(names.len(), 800 + 8);
    assert!(names.iter().all(|name| name.chars().count() <= MAX_NAME));
    // Each name is there a few times, and not one time for each of the 6,400 numbers.
    assert!(answer.body.len() < 4 << 20, "{}", answer.body.len());
    let body = json!({ "act": "files", "of": { "collection": "sales" }, "plot": plot });
    let state = web.call(&bo, "/api/plot", &body).await.json()["state"].clone();
    for kind in ["svg", "html", "shown", "exact"] {
        let answer = web.chart_file(&bo, &body, kind, &state).await;
        assert!(answer.body.len() <= MAX_FILE, "{kind}: {}", answer.body.len());
        // Each apostrophe has five signs in a page.
        assert_eq!(answer.status, if kind == "html" { 422 } else { 200 }, "{kind}");
        if kind == "html" {
            let error = &answer.json()["error"];
            assert!(error["message"].as_str().unwrap().contains("too large"), "{error}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn one_person_has_a_limit_for_exports_at_one_time() {
    let web = Web::start_of(program(), fill).await;
    let (anna, bo) = (web.sign_in("anna").await, web.sign_in("bo").await);
    // The connections of the sign-in end.
    tokio::time::sleep(Duration::from_millis(700)).await;
    let body = json!({ "act": "files", "of": { "collection": "sales" }, "plot": settings("bars") });
    web.delay.store(500, Ordering::Relaxed);
    let export = |person| web.call(person, "/api/plot", &body);
    let late = async {
        tokio::time::sleep(Duration::from_millis(150)).await;
        tokio::join!(export(&bo), export(&anna))
    };
    let (first, second, (third, other)) = tokio::join!(export(&bo), export(&bo), late);
    assert_eq!((first.status, second.status, other.status), (200, 200, 200));
    assert_eq!(third.status, 409, "{}", third.body);
    web.delay.store(0, Ordering::Relaxed);
    assert_eq!(export(&bo).await.status, 200, "the places are free again");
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
    let about = answer.json();
    assert_eq!(about["names"]["png"], "x.png");
    let html = web.chart_file(&bo, &chart, "html", &about["state"]).await.json();
    assert!(!html["file"].as_str().unwrap().contains("<i>"));
    // A view in 3D needs all numbers.
    let mut whole = chart.clone();
    whole["is_solid"] = true.into();
    let refused = web.chart_file(&bo, &whole, "html", &Json::Null).await;
    assert_eq!(refused.status, 422, "{}", refused.body);
    whole["series"][0]["values"] = json!([1.5, 4]);
    let about = web.call(&bo, "/api/plot", &whole).await.json();
    assert_eq!(about["picture"], Json::Null);
    let solid = web.chart_file(&bo, &whole, "html", &about["state"]).await.json();
    let solid = solid["file"].as_str().unwrap();
    assert!(solid.contains("script-src 'sha256-") && !solid.contains("<i>"));
    for part in ["bo\"", web.dir.to_str().unwrap(), &web.host()] {
        assert!(!solid.contains(part), "{part}");
    }
    let embed = about["embed"].as_str().unwrap();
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

/// WEB-07, WEB-09: the time of a session, and the name of the session in each request, also count for
/// all that a chart asks.
#[tokio::test(flavor = "multi_thread")]
async fn an_ended_or_another_session_gets_no_plot_and_no_file() {
    let web = Web::start_of(program(), fill).await;
    let files =
        json!({ "act": "files", "of": { "collection": "sales" }, "plot": settings("bars") });
    let chart = json!({ "act": "shown", "kind": "line", "title": "x", "x_name": "month",
        "value_name": "n", "zone": "UTC", "groups": ["May", "June"],
        "series": [{ "name": null, "values": [2, 1] }] });
    let with_file = |chart: &Json| {
        let mut body = chart.clone();
        body["file"] = "svg".into();
        body
    };
    let jobs = [
        ("/api/plot", draw(&settings("bars"))),
        ("/api/plot", with_file(&files)),
        ("/api/plot", files),
        ("/api/plot", with_file(&chart)),
        ("/api/plot", chart),
        ("/api/export", json!({ "query": "sales", "kind": "csv", "name": "sales" })),
    ];
    let (anna, bo) = (web.sign_in("anna").await, web.sign_in("bo").await);
    let mixed = bo.head().replace(&bo.session, &anna.session);
    for (path, body) in &jobs {
        let answer = web.post(path, &mixed, &body.to_string()).await;
        assert_eq!(answer.status, 401, "{body}: {}", answer.body);
        assert_eq!(answer.header("clear-site-data"), None, "Bo keeps the key");
        let answer = web.call(&bo, path, body).await;
        assert_eq!(answer.status, 200, "{body}: {}", answer.body);
    }

    let (now, night) = (Some(0), Some(13 * 60 * 60));
    let clocks = [(night, now), (now, night), (None, now), (now, None)];
    for (i, (path, body)) in jobs.iter().enumerate() {
        let (steady, day) = clocks[i % clocks.len()];
        let bo = web.sign_in("bo").await;
        web.hands.set(steady, day);
        let answer = web.call(&bo, path, body).await;
        assert_eq!(answer.status, 401, "{steady:?} {day:?} {body}: {}", answer.body);
        web.hands.set(now, now);
    }

    // The time is over while the database server works.
    for (path, body) in [&jobs[0], &jobs[1], &jobs[5]] {
        let bo = web.sign_in("bo").await;
        // The connections of the sign-in end.
        tokio::time::sleep(Duration::from_millis(700)).await;
        web.delay.store(500, Ordering::Relaxed);
        let end = async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            web.hands.set(night, night);
        };
        let (answer, ()) = tokio::join!(web.call(&bo, path, body), end);
        assert_eq!(answer.status, 401, "{body}: {}", answer.body);
        web.delay.store(0, Ordering::Relaxed);
        web.hands.set(now, now);
    }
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
        let file = web.chart_file(&bo, &part, numbers, &answer["state"]).await.json();
        let csv = file["file"].as_str().unwrap();
        assert_eq!(csv.lines().count(), 3, "{csv}");
        assert!(!csv.contains("state") && !csv.contains("day"), "{csv}");
    }
    assert_eq!(answer["fields"], json!(["weight", "total"]));
}

/// The page keeps the old names until it reads the schema again.
#[tokio::test(flavor = "multi_thread")]
async fn a_plot_with_an_old_name_says_so() {
    let web = Web::start_of(program(), fill).await;
    let bo = web.sign_in("bo").await;
    let mut of_query = draw(&settings("bars"));
    of_query["of"] = json!({ "query": "sales | where state != \"sent\"" });
    let requests = [draw(&settings("bars")), of_query];
    web.database
        .change(|writer| writer.rename_field("sales", "state", "status").map(drop))
        .unwrap();
    for request in &requests {
        let answer = web.call(&bo, "/api/plot", request).await;
        assert!(answer.body.contains("state"), "{} {}", answer.status, answer.body);
        assert_eq!(answer.json()["picture"], Json::Null, "{}", answer.body);
        assert!(answer.status < 500, "{} {}", answer.status, answer.body);
    }
    // The person can still change the settings.
    let shown = web.call(&bo, "/api/plot", &requests[0]).await.json();
    assert!(shown["controls"].to_string().contains("status"), "{shown}");
    web.database.change(|writer| writer.rename_collection("sales", "bills").map(drop)).unwrap();
    for request in &requests {
        let answer = web.call(&bo, "/api/plot", request).await;
        assert!((400..500).contains(&answer.status), "{} {}", answer.status, answer.body);
        assert!(answer.body.contains("sales"), "{}", answer.body);
    }
}
