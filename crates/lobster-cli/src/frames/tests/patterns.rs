//! Frames of data that patterns choose. A pattern can have a `|`, a `#`, a `)` and a backslash, and
//! all of them have another meaning outside of a text.

use lobster_core::Computed;

use super::*;

/// It fits `north` and `west`.
const PATTERN: &str = r#""(?i)n\w+|(we[a-z]{2}|#\))""#;

fn set_near(db: &Database, expression: &str) {
    let near = Computed { name: "near".into(), expression: expression.into() };
    db.change(move |writer| writer.set_computed("orders", vec![near.clone()])).unwrap();
}

fn query(text: &str) -> Json {
    let mut shows = bars();
    shows["of"] = json!({ "query": text });
    shows
}

/// Exactly the orders in the north and in the west.
fn check_chosen(numbers: &str) {
    assert!(numbers.contains("north") && numbers.contains("west"), "{numbers}");
    assert!(!numbers.contains("south") && !numbers.contains(HIDDEN), "{numbers}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pattern_in_a_query_of_a_frame_chooses_its_records() {
    let frames = Frames::start().await;
    for (name, text) in [
        ("plain", format!("orders | where region matches {PATTERN}")),
        ("comment", format!("orders | where region matches {PATTERN} # a | comment\n | take 90")),
        ("not", r#"orders | where not (region matches "sou\w*")"#.to_owned()),
    ] {
        let frame = frames.publish(name, &prepared("Orders", &query(&text))).await;
        check_chosen(&frames.numbers(&frame).await);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_frame_keeps_the_pattern_of_a_computed_field() {
    let frames = Frames::start().await;
    let published = format!("region matches {PATTERN} # a comment");
    set_near(&frames.db, &published);
    let frame = frames.publish("near", &prepared("Orders", &query("orders | where near"))).await;
    let first = frames.numbers(&frame).await;
    check_chosen(&first);
    let told = frames.tested(&frame.id).await.unwrap();
    assert!(told.contains(PATTERN), "the person sees the kept pattern: {told}");

    // Only the pattern is another one.
    set_near(&frames.db, &published.replace("we", "so"));
    until("the frame goes on", async || {
        frames.data(&frame.id, &frames.open(&frame).await).await.status == 403
    })
    .await;
    let reason = format!("{:#}", frames.tested(&frame.id).await.unwrap_err());
    assert!(reason.contains("the computed field 'near'"), "{reason}");

    set_near(&frames.db, &published);
    until("the frame does not come back", async || {
        frames.data(&frame.id, &frames.open(&frame).await).await.status == 200
    })
    .await;
    check_chosen(&frames.numbers_again(&frame).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_role_with_a_pattern_hides_records_from_a_frame() {
    let frames = Frames::start().await;
    frames.set_role(&format!("read orders where region matches {PATTERN}"));
    let frame = frames.publish("role", &prepared("Orders", &bars())).await;
    check_chosen(&frames.numbers(&frame).await);

    // A text that is too long for a search is no "does not fit", so `not` cannot show its record.
    let long = "z".repeat((64 << 10) + 1);
    frames.db.change(move |writer| insert(writer, &long, 1)).unwrap();
    frames.set_role(r#"read orders where not (region matches "south|secret")"#);
    let numbers = frames.numbers_again(&frame).await;
    check_chosen(&numbers);
    assert!(!numbers.contains("zzz"), "a record without an answer is hidden");
}
