//! No frame has a file, or the hash of one.

use super::added::Mock;
use super::*;

/// The start of each hash that the mock writes.
const HASH: &str = "feedface";

/// A later server sends the hash of each file.
fn file(row: usize) -> Json {
    json!({ "name": "scan.pdf", "type": "application/pdf", "size": 987_654_321,
        "sha256": format!("{HASH}{row:056}"), "added_later": "marker" })
}

/// The groups of an answer are files, which the real server does not permit.
fn with_files(path: &str, answer: &mut Json) {
    if path != "/v1/query" {
        return;
    }
    // Single records have an axis `x` and a color `c`.
    let place = |own: &str| answer["columns"].as_array()?.iter().position(|name| name == own);
    let Some(at) = place("c").or_else(|| place("x")) else { return };
    answer["types"][at] = "file".into();
    for (row, cells) in answer["rows"].as_array_mut().unwrap().iter_mut().enumerate() {
        cells[at] = file(row);
    }
}

fn check_without_hash(name: &str, text: &str) {
    for hidden in [HASH, "marker", "987654321", "application/pdf"] {
        assert!(!text.contains(hidden), "{name}: {hidden} is in {text}");
    }
}

/// Each place of each kind that takes a field.
fn all_of_a_file() -> Vec<Json> {
    let mut all = Vec::new();
    for kind in ["bars", "line", "area", "progression", "pie", "donut", "histogram"] {
        all.push(plot(kind, Some("photo")));
    }
    for kind in ["grouped", "stacked", "shares", "heatmap"] {
        for (x, split) in [("photo", "region"), ("region", "photo")] {
            let mut shows = plot(kind, Some(x));
            shows["plot"]["split"] = split.into();
            all.push(shows);
        }
    }
    for (x, y) in [("photo", "total"), ("total", "photo")] {
        let mut shows = plot("points", Some(x));
        shows["plot"]["y"] = y.into();
        all.push(shows);
    }
    for measure in ["sum", "avg", "min", "max"] {
        let mut shows = plot("number", None);
        (shows["plot"]["measure"], shows["plot"]["field"]) = (measure.into(), "photo".into());
        all.push(shows);
    }
    for shows in &mut all {
        shows["of"]["collection"] = "scans".into();
    }
    for (axis, color) in [("total", "photo"), ("photo", "region")] {
        let mut shows = records();
        (shows["collection"], shows["color"]) = ("scans".into(), color.into());
        shows["axes"][0] = axis.into();
        all.push(shows);
    }
    all
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_cannot_be_in_a_frame() {
    let frames = Frames::start().await;
    let change = |writer: &mut Writer<'_>| {
        let fields = vec![
            Field::new("photo", Type::File),
            Field::new("region", Type::String),
            Field::new("total", Type::Int),
            Field::new("weight", Type::Int),
        ];
        writer.create_collection("scans", fields)?;
        for i in 0..6 {
            let photo = json!({ "name": "scan.txt", "text": format!("content {i}") });
            let scan = json!({ "photo": photo, "region": "north", "total": i, "weight": i });
            writer.insert_json("scans", scan.as_object().unwrap())?;
        }
        writer.set_roles(roles("read scans"))
    };
    frames.db.change(change).unwrap();
    for (i, shows) in all_of_a_file().iter().enumerate() {
        let name = format!("file-{i}");
        let token = frames.token(&name, users::Role::Write, Some("viewer"), Some(1));
        let error = frames.try_publish(&name, &prepared("Scans", shows), token, "yes").await;
        let error = format!("{:#}", error.err().unwrap());
        assert!(error.contains("'photo' is "), "{shows}: {error}");
    }
    // The other fields of the same records can be in a frame.
    let mut shows = records();
    shows["collection"] = "scans".into();
    let frame = frames.publish("others", &prepared("Scans", &shows)).await;
    let numbers = frames.numbers(&frame).await;
    assert!(numbers.contains("north") && !numbers.contains("scan.txt"), "{numbers}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_value_in_an_answer_gives_only_its_name() {
    let mut frames = Frames::start().await;
    let _mock = Mock::start(&mut frames, with_files);
    for (name, shows) in
        [("bars", bars()), ("pie", plot("pie", Some("region"))), ("records", records())]
    {
        let frame = frames.publish(name, &prepared("Orders", &shows)).await;
        let numbers = frames.numbers(&frame).await;
        assert!(numbers.contains("scan.pdf"), "{name}: {numbers}");
        // All 24 orders are in one group, because their files have one name.
        assert!(name == "records" || numbers.contains("24"), "{name}: {numbers}");
        let told = frames.tested(&frame.id).await.unwrap();
        assert!(told.contains("scan.pdf"), "{name}: {told}");
        check_without_hash(name, &numbers);
        check_without_hash(name, &told);
        check_without_hash(name, &frames.page(&frame.id).await.body);
    }
    for (path, (content, _)) in frames.files() {
        check_without_hash(&path.display().to_string(), &String::from_utf8_lossy(&content));
    }
}
