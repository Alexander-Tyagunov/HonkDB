//! Tokens that change, a server that goes away, and groups that tell too much.

use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn a_frame_takes_only_a_token_that_can_only_read() {
    use crate::token::Role::{Admin, Read, Write};
    let frames = Frames::start().await;
    let file = prepared("Orders", &bars());
    let refused = async |name: &str, token: PathBuf| {
        let error = frames.try_publish(name, &file, token, "yes").await.err().unwrap();
        assert!(frames.folder.all().unwrap().is_empty(), "{name}");
        format!("{error:#}")
    };
    for (name, role) in [("admin", Admin), ("write", Write), ("read", Read)] {
        refused(name, frames.token(name, role, None, Some(1))).await;
    }
    let endless = refused("endless", frames.token("endless", Write, Some("viewer"), None)).await;
    assert!(endless.contains("last day"), "{endless}");
    let open = frames.token("open", Write, Some("viewer"), Some(1));
    fs::set_permissions(&open, fs::Permissions::from_mode(0o644)).unwrap();
    refused("open", open).await;

    // The same role, with a right to write for one record.
    frames.set_role("read orders where total > 0; write orders where total = 1");
    let writes = refused("writes", frames.token("writes", Write, Some("viewer"), Some(1))).await;
    assert!(writes.contains("can write"), "{writes}");

    frames.set_role(READS);
    let good = frames.token("good", Write, Some("viewer"), Some(1));
    let answer = frames.try_publish("good", &file, good.clone(), "y").await;
    assert!(answer.is_err() && frames.folder.all().unwrap().is_empty(), "only yes is a yes");
    frames.try_publish("good", &file, good, "yes").await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removed_token_ends_a_stored_result() {
    let frames = Frames::start().await;
    let frame = frames.publish("removed", &prepared("Orders", &bars())).await;
    let session = frames.open(&frame).await;
    assert_eq!(frames.data(&frame.id, &session).await.status, 200);
    assert_eq!(frames.check(&frame.id, &session).await.status, 200);
    token::remove(&frames.path, "removed").unwrap();
    // Nobody asks for new numbers, so only the check of the token can find it.
    until("the result stays", async || frames.check(&frame.id, &session).await.status == 403).await;
    let answer = frames.data(&frame.id, &frames.open(&frame).await).await;
    assert_eq!(answer.status, 403);
    assert_eq!(answer.json()["error"]["message"], "This chart is not available.");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_role_that_gains_a_right_to_write_ends_the_frame() {
    let frames = Frames::start().await;
    let frame = frames.publish("gains", &prepared("Orders", &bars())).await;
    let session = frames.open(&frame).await;
    assert_eq!(frames.data(&frame.id, &session).await.status, 200);
    frames.set_role("read orders where region != \"secret\"; write orders where total = 1");
    until("the result stays", async || frames.check(&frame.id, &session).await.status == 403).await;
    assert_eq!(frames.data(&frame.id, &frames.open(&frame).await).await.status, 403);

    // Before the next check, a new reader starts a query. The check of the rights comes first.
    frames.app.results.end(&frame.id);
    let before = frames.seen.lock().unwrap().len();
    assert_eq!(frames.data(&frame.id, &frames.open(&frame).await).await.status, 403);
    let seen = frames.seen.lock().unwrap()[before..].to_vec();
    assert!(!String::from_utf8_lossy(&seen).contains("/v1/query"), "no query with this token");

    frames.set_role(READS);
    until("the frame does not come back", async || {
        frames.data(&frame.id, &frames.open(&frame).await).await.status == 200
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_role_that_loses_a_right_to_read_ends_its_numbers() {
    let frames = Frames::start().await;
    // Without a condition, the age of the numbers has no limit that could end them here.
    frames.set_role("read orders");
    let frame = frames.publish("loses", &prepared("Orders", &bars())).await;
    let session = frames.open(&frame).await;
    let first = frames.data(&frame.id, &session).await.json();
    let is_old = async |number: &Json| {
        let answer = frames.check_result(&frame.id, &session, number).await;
        assert_eq!(answer.status, 200, "{}", answer.body);
        answer.json()["is_old"] == true
    };
    assert!(!is_old(&first["result"]).await);

    // The role is still good for a frame, but it cannot read the orders any more.
    let fields = || vec![Field::new("a", Type::Int)];
    frames.db.change(move |writer| writer.create_collection("other", fields())).unwrap();
    frames.set_role("read other");
    until("the page keeps its numbers", async || is_old(&first["result"]).await).await;
    let answer = frames.data(&frame.id, &session).await;
    assert_eq!(answer.status, 403);
    assert!(!answer.body.contains("north"), "{}", answer.body);

    // The numbers come back, and a page with the earlier ones must load them.
    frames.set_role("read orders");
    until("the frame does not come back", async || {
        frames.data(&frame.id, &frames.open(&frame).await).await.status == 200
    })
    .await;
    assert!(is_old(&first["result"]).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_narrower_condition_of_a_role_ends_its_numbers() {
    let frames = Frames::start().await;
    let frame = frames.publish("narrow", &prepared("Orders", &bars())).await;
    let session = frames.open(&frame).await;
    let first = frames.data(&frame.id, &session).await;
    assert!(first.body.contains("west"));
    // The server tells no difference between the two roles, so only the age of the result counts.
    frames.set_role("read orders where region = \"north\"");
    let number = first.json()["result"].clone();
    until("the page keeps its numbers", async || {
        frames.check_result(&frame.id, &session, &number).await.json()["is_old"] == true
    })
    .await;
    let new = frames.numbers(&frame).await;
    assert!(new.contains("north") && !new.contains("west"), "{new}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_goes_away_takes_the_result_with_it() {
    let mut frames = Frames::start().await;
    let frame = frames.publish("away", &prepared("Orders", &bars())).await;
    let session = frames.open(&frame).await;
    assert_eq!(frames.data(&frame.id, &session).await.status, 200);
    frames.stop_server();
    assert_eq!(frames.data(&frame.id, &session).await.status, 200, "it can come back soon");
    until("the result stays", async || frames.check(&frame.id, &session).await.status == 503).await;
    let answer = frames.data(&frame.id, &session).await;
    assert_eq!(answer.status, 503);
    assert!(!answer.body.contains("north"), "{}", answer.body);
    frames.start_server();
    frames.numbers(&frame).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_database_server_gets_only_requests_that_read() {
    let frames = Frames::start().await;
    let frame = frames.publish("reads", &prepared("Orders", &bars())).await;
    let session = frames.open(&frame).await;
    frames.numbers(&frame).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let body = json!({ "frame": frame.id.to_string(), "query": "count orders" });
    assert_eq!(frames.post("/data", &session, &body).await.status, 400);
    for path in ["/v1/query", "/v1/records/orders", "/api/query", "/pass/../v1/query"] {
        assert_eq!(frames.post(path, &session, &json!({})).await.status, 404, "{path}");
    }
    let asked = frames.asked();
    let paths: BTreeSet<&str> = asked.iter().map(|line| line.split_once(' ').unwrap().1).collect();
    assert_eq!(paths, BTreeSet::from(["/v1/info", "/v1/query", "/v1/schema"]));
}

#[tokio::test(flavor = "multi_thread")]
async fn many_readers_need_one_query() {
    let frames = Arc::new(Frames::start().await);
    let frame = frames.publish("many", &prepared("Orders", &bars())).await;
    let queries = |frames: &Frames| {
        let seen = frames.seen.lock().unwrap();
        String::from_utf8_lossy(&seen).matches("/v1/query").count()
    };
    let before = queries(&frames);
    frames.numbers(&frame).await;
    let for_one = queries(&frames) - before;
    frames.app.results.end(&frame.id);
    let mut tasks = JoinSet::new();
    for _ in 0..12 {
        let (frames, frame) = (Arc::clone(&frames), frame.clone());
        tasks.spawn(async move { frames.numbers(&frame).await });
    }
    let all: BTreeSet<String> = tasks.join_all().await.into_iter().map(without_time).collect();
    assert_eq!(all.len(), 1);
    assert_eq!(queries(&frames) - before, 2 * for_one);
}

/// The answer without the seconds until the next numbers.
fn without_time(answer: String) -> String {
    let mut answer: Json = serde_json::from_str(&answer).unwrap();
    answer["next"] = Json::Null;
    answer.to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn small_groups_are_never_in_an_answer() {
    let frames = Frames::start_with(&[("north", 20), ("south", 9), ("west", 3), ("east", 1)]).await;
    for kind in ["bars", "pie", "donut", "shares", "stacked", "heatmap"] {
        let frame = frames.publish(kind, &prepared("Orders", &bars_as(kind))).await;
        let numbers = frames.numbers(&frame).await;
        assert!(numbers.contains("north"), "{kind}: {numbers}");
        for small in ["west", "east", HIDDEN] {
            assert!(!numbers.contains(small), "{kind} shows {small}: {numbers}");
        }
    }
}

fn bars_as(kind: &str) -> Json {
    let mut shows = bars();
    shows["plot"]["kind"] = kind.into();
    if ["shares", "stacked", "heatmap"].contains(&kind) {
        shows["plot"]["split"] = "region".into();
    }
    shows
}

#[tokio::test(flavor = "multi_thread")]
async fn an_other_with_one_group_does_not_name_or_show_it() {
    // "Other" with only the 3 orders of the west would be the west.
    let frames = Frames::start_with(&[("north", 20), ("south", 9), ("west", 3)]).await;
    let frame = frames.publish("other", &prepared("Orders", &bars())).await;
    let numbers = frames.numbers(&frame).await;
    assert!(!numbers.contains("west"), "{numbers}");
    let answer: Json = serde_json::from_str(&numbers).unwrap();
    let mut texts = Vec::new();
    all_texts(&answer["data"], &mut texts);
    assert!(!texts.iter().any(|text| text == "3"), "{texts:?}");
}

/// Each text and number in a value.
fn all_texts(value: &Json, texts: &mut Vec<String>) {
    match value {
        Json::Array(all) => all.iter().for_each(|value| all_texts(value, texts)),
        Json::Object(all) => all.values().for_each(|value| all_texts(value, texts)),
        Json::String(text) => texts.push(text.clone()),
        Json::Number(number) => texts.push(number.to_string()),
        Json::Bool(_) | Json::Null => {}
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_group_that_becomes_small_goes_away() {
    let frames = Frames::start_with(&[("north", 20), ("south", 9), ("west", 5)]).await;
    let frame = frames.publish("falls", &prepared("Orders", &bars())).await;
    assert!(frames.numbers(&frame).await.contains("west"));
    // The orders of the west are the last ones before the hidden ones.
    frames.db.change(|writer| writer.delete("orders", 34)).unwrap();
    let numbers = frames.numbers_again(&frame).await;
    assert!(!numbers.contains("west") && numbers.contains("north"), "{numbers}");
}

#[tokio::test(flavor = "multi_thread")]
async fn one_number_follows_the_rule_too() {
    let frames = Frames::start_with(&[("north", 5)]).await;
    let mut shows = plot("number", None);
    shows["plot"]["measure"] = "sum".into();
    shows["plot"]["field"] = "weight".into();
    let frame = frames.publish("number", &prepared("Weight", &shows)).await;
    // 0 + 2 + 4 + 6 + 8
    assert!(frames.numbers(&frame).await.contains("\"20\""));
    frames.db.change(|writer| writer.delete("orders", 1)).unwrap();
    frames.app.results.end(&frame.id);
    let answer = frames.data(&frame.id, &frames.open(&frame).await).await;
    assert!(!answer.body.contains("\"20\""), "{}", answer.body);
}

#[tokio::test(flavor = "multi_thread")]
async fn single_records_show_only_the_selected_fields() {
    let frames = Frames::start().await;
    let frame = frames.publish("points", &prepared("Each order", &records())).await;
    let answer: Json = serde_json::from_str(&frames.numbers(&frame).await).unwrap();
    assert_eq!(answer["view"], "records");
    let text = answer.to_string();
    assert!(text.contains("north") && !text.contains(HIDDEN), "{text}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_mark_of_a_month_comes_only_from_records_of_the_frame() {
    let frames = Frames::start().await;
    let visit = |region: &str, day: &str, total: usize| {
        json!({ "region": region, "day": day, "total": total }).as_object().unwrap().clone()
    };
    // The visible records have the complete month. The hidden ones start before it and end after it.
    let mut visits = vec![visit(HIDDEN, "2026-01-20", 0), visit(HIDDEN, "2026-06-10", 0)];
    for (total, day) in ["01", "04", "08", "12", "15", "18", "31"].into_iter().enumerate() {
        visits.push(visit("north", &format!("2026-03-{day}"), total));
    }
    let change = move |writer: &mut Writer<'_>| {
        let fields = vec![
            Field::new("region", Type::String),
            Field::new("day", Type::Date),
            Field::new("total", Type::Int),
        ];
        writer.create_collection("visits", fields)?;
        for visit in &visits {
            writer.insert_json("visits", visit)?;
        }
        writer.set_roles(roles("read visits where region != \"secret\""))
    };
    frames.db.change(change).unwrap();

    let mut shows = plot("bars", Some("day"));
    shows["of"]["collection"] = "visits".into();
    shows["plot"]["bucket"] = "month".into();
    shows["plot"]["order"] = "natural".into();
    let all = frames.publish("all", &prepared("Visits", &shows)).await;
    let numbers = frames.numbers(&all).await;
    assert!(numbers.contains("2026-03") && !numbers.contains("(a part)"), "{numbers}");
    assert!(!numbers.contains("2026-01") && !numbers.contains("2026-06"), "{numbers}");

    // Without its last record, the month ends on day 18.
    shows["of"] = json!({ "query": "visits | where total < 6" });
    let some = frames.publish("some", &prepared("Visits", &shows)).await;
    let numbers = frames.numbers(&some).await;
    assert!(numbers.contains("2026-03 (a part)"), "{numbers}");
}
