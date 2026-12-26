//! A field or a collection that gets another name after the publishing of a frame.

use super::added::{fill, shown};
use super::*;

/// The collection, the field or `None` for the collection itself, and its name before and after.
type Rename = (&'static str, Option<&'static str>, &'static str);

const NEW: &str = "newer_";

/// Gives the new name, or the old one back. No two parts can have the same new name, because the file
/// keeps the names that were used before.
fn rename(db: &Database, (collection, field, old): Rename, is_back: bool) {
    let mut names = [old.to_owned(), format!("{NEW}{old}")];
    if is_back {
        names.reverse();
    }
    let [from, to] = names;
    db.change(move |writer| match field {
        Some(_) => writer.rename_field(collection, &from, &to).map(drop),
        None => writer.rename_collection(&from, &to).map(drop),
    })
    .unwrap();
}

fn of_sales(kind: &str, x: Option<&str>) -> Json {
    let mut shows = plot(kind, x);
    shows["of"]["collection"] = "sales".into();
    shows
}

async fn start() -> Frames {
    let frames = Frames::start().await;
    fill(&frames.db);
    frames
}

/// The frame keeps the names of its publishing, so it can never show what has the old name later.
#[tokio::test(flavor = "multi_thread")]
async fn a_renamed_part_of_a_frame_stops_it_until_the_name_is_back() {
    let frames = start().await;
    let mut sum = of_sales("bars", Some("kind"));
    (sum["plot"]["measure"], sum["plot"]["field"]) = ("sum".into(), "weight".into());
    let mut text = of_sales("bars", Some("kind"));
    text["of"] = json!({ "query": "sales | where total > 0" });
    let mut single = records();
    (single["collection"], single["color"]) = ("sales".into(), "kind".into());
    single["axes"] = json!(["total", "weight", "day"]);
    let all: [(&str, Json, Rename); 7] = [
        ("group", of_sales("bars", Some("kind")), ("sales", Some("kind"), "kind")),
        ("value", sum, ("sales", Some("weight"), "weight")),
        ("condition", text, ("sales", Some("total"), "total")),
        ("axis", single, ("sales", Some("day"), "day")),
        ("link", of_sales("pie", Some("customer")), ("sales", Some("customer"), "customer")),
        ("name", of_sales("pie", Some("customer")), ("customers", Some("name"), "name")),
        ("collection", of_sales("bars", Some("kind")), ("sales", None, "sales")),
    ];
    for (name, shows, change) in all {
        let frame = frames.publish(name, &prepared("Sales", &shows)).await;
        let session = frames.open(&frame).await;
        let first = frames.data(&frame.id, &session).await;
        assert_eq!(first.status, 200, "{name}: {}", first.body);

        rename(&frames.db, change, false);
        let answer = async || frames.data(&frame.id, &frames.open(&frame).await).await;
        until(name, async || answer().await.status != 200).await;
        let refused = answer().await;
        assert!(!refused.body.contains(NEW), "{name}: {}", refused.body);
        let reason = format!("{:#}", frames.tested(&frame.id).await.unwrap_err());
        assert!(reason.contains(change.2), "{name}: {reason}");

        rename(&frames.db, change, true);
        let mut last = Json::Null;
        until(name, async || {
            let answer = answer().await;
            let is_back = answer.status == 200;
            if is_back {
                last = shown(&answer);
            }
            is_back
        })
        .await;
        assert_eq!(last, shown(&first), "{name}");
    }
}

/// The engine writes the new name into the links and into the role of the frame.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_name_that_a_frame_does_not_use_does_not_stop_it() {
    let frames = start().await;
    let shows = of_sales("bars", Some("customer"));
    let frame = frames.publish("customers", &prepared("Sales", &shows)).await;
    let session = frames.open(&frame).await;
    let mut last = frames.data(&frame.id, &session).await;
    let first = shown(&last);
    for change in [("sales", Some("weight"), "weight"), ("customers", None, "customers")] {
        rename(&frames.db, change, false);
        let result = last.json()["result"].clone();
        until("the page keeps its numbers", async || {
            let answer = frames.check_result(&frame.id, &session, &result).await;
            answer.status == 200 && answer.json()["is_old"] == true
        })
        .await;
        last = frames.data(&frame.id, &session).await;
        assert_eq!((last.status, shown(&last)), (200, first.clone()), "{}", last.body);
    }
}
