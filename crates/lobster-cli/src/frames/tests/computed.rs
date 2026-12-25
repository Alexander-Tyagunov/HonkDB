//! A computed field that somebody changes after the publishing of a frame.
//!
//! A computed field cannot use another one, and no path over a link ends at one: see
//! `a_computed_field_has_clear_limits` in the tests of `lobster-core`. So there is no frame that uses
//! one in these two ways.

use lobster_core::Computed;

use super::added::{Mock, fill, shown};
use super::*;

/// The formulas of two collections.
type Texts = [(&'static str, &'static [(&'static str, &'static str)]); 2];

const PUBLISHED: Texts = [
    (
        "orders",
        &[
            ("value", "total * 10"),
            ("place", "lower(region) # a comment"),
            ("big", "total < 100"),
            ("rank", "total"),
            ("other", "weight"),
        ],
    ),
    ("sales", &[("double", "total * 2")]),
];
/// Each formula that a frame uses has another result.
const CHANGED: Texts = [
    (
        "orders",
        &[
            ("value", "total * 10 + 70000"),
            ("place", "\"never chosen\""),
            ("big", "total < 1"),
            ("rank", "0 - total"),
            ("other", "weight"),
        ],
    ),
    ("sales", &[("double", "total * 2 + 70000")]),
];

fn change(db: &Database, texts: Texts) {
    db.change(move |writer| {
        for (collection, fields) in texts {
            let field = |(name, text): &(&str, &str)| Computed {
                name: (*name).to_owned(),
                expression: (*text).to_owned(),
            };
            writer.set_computed(collection, fields.iter().map(field).collect())?;
        }
        Ok(())
    })
    .unwrap();
}

async fn start() -> Frames {
    let frames = Frames::start().await;
    fill(&frames.db);
    frames.set_role(&format!("{READS}; read sales; read customers"));
    change(&frames.db, PUBLISHED);
    frames
}

/// Changes the formulas as a client with a token of the role `write`.
async fn write(frames: &Frames, token: &str, texts: Texts) {
    let changes = texts.map(|(collection, fields)| {
        let field = |(name, text): &(&str, &str)| json!({ "name": name, "expression": text });
        let computed: Vec<Json> = fields.iter().map(field).collect();
        json!({ "op": "set_computed", "collection": collection, "computed": computed })
    });
    let body = json!({ "changes": changes }).to_string();
    let head = format!("Authorization: Bearer {token}\r\n");
    let mut stream = UnixStream::connect(frames.dir.join("server").join(SOCKET)).await.unwrap();
    let request = request("POST", "/v1/write", SOCKET, &head, &body);
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut bytes = Vec::new();
    stream.read_to_end(&mut bytes).await.unwrap();
    let answer = read(&bytes);
    assert_eq!(answer.status, 200, "{}", answer.body);
}

/// A name, the computed field that the frame uses, and what it shows.
fn all_uses() -> Vec<(&'static str, &'static str, Json)> {
    let sum = |mut shows: Json, field: &str| {
        (shows["plot"]["measure"], shows["plot"]["field"]) = ("sum".into(), field.into());
        shows
    };
    let split = |kind: &str| {
        let mut shows = plot(kind, Some("region"));
        shows["plot"]["split"] = "place".into();
        shows
    };
    let of = |mut shows: Json, of: Json| {
        shows["of"] = of;
        shows
    };
    let mut points = plot("points", Some("total"));
    points["plot"]["y"] = "value".into();
    let mut single = records();
    single["axes"][0] = "value".into();
    let mut colored = records();
    colored["color"] = "place".into();
    let sales = || json!({ "collection": "sales" });
    let condition = json!({ "query": "orders | where big" });
    let order = json!({ "query": "orders # by rank\n | sort rank desc | take 10" });
    vec![
        ("value", "value", sum(bars(), "value")),
        ("group", "place", plot("bars", Some("place"))),
        ("split", "place", split("stacked")),
        ("heatmap", "place", split("heatmap")),
        ("condition", "big", of(bars(), condition)),
        ("order", "rank", of(sum(plot("number", None), "weight"), order)),
        ("points", "value", points),
        ("histogram", "double", of(plot("histogram", Some("double")), sales())),
        ("linked", "double", of(sum(plot("bars", Some("customer")), "double"), sales())),
        ("records", "value", single),
        ("color", "place", colored),
    ]
}

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_formula_stops_a_frame_until_it_is_back() {
    let frames = start().await;
    let token = token::add(&frames.path, "writer", token::Role::Write, None, Some(1)).unwrap();
    for (name, field, shows) in all_uses() {
        let frame = frames.publish(name, &prepared("Orders", &shows)).await;
        let session = frames.open(&frame).await;
        let answer = frames.data(&frame.id, &session).await;
        assert_eq!(answer.status, 200, "{name}: {}", answer.body);
        let first = shown(&answer);

        write(&frames, &token, CHANGED).await;
        until(name, async || frames.check(&frame.id, &session).await.status == 403).await;
        let answer = frames.data(&frame.id, &frames.open(&frame).await).await;
        assert_eq!(answer.status, 403, "{name}");
        assert!(!answer.body.contains(field), "{name}: {}", answer.body);
        let reason = format!("{:#}", frames.tested(&frame.id).await.unwrap_err());
        assert!(reason.contains(&format!("the computed field '{field}'")), "{name}: {reason}");

        write(&frames, &token, PUBLISHED).await;
        let mut last = Json::Null;
        until(name, async || {
            let answer = frames.data(&frame.id, &frames.open(&frame).await).await;
            let is_back = answer.status == 200;
            if is_back {
                last = shown(&answer);
            }
            is_back
        })
        .await;
        assert_eq!(last, first, "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_formula_of_another_field_does_not_stop_a_frame() {
    let frames = start().await;
    let (name, _, shows) = all_uses().remove(0);
    let frame = frames.publish(name, &prepared("Orders", &shows)).await;
    let session = frames.open(&frame).await;
    let first = frames.data(&frame.id, &session).await;
    let mut texts = PUBLISHED;
    texts[0].1 = &[("value", "total * 10"), ("other", "weight + 1")];
    change(&frames.db, texts);
    let result = first.json()["result"].clone();
    until("the page keeps its numbers", async || {
        let answer = frames.check_result(&frame.id, &session, &result).await;
        answer.status == 200 && answer.json()["is_old"] == true
    })
    .await;
    let answer = frames.data(&frame.id, &session).await;
    assert_eq!(answer.status, 200, "{}", answer.body);
    assert_eq!(shown(&answer), shown(&first));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_formula_that_changes_during_a_reading_shows_no_number() {
    let mut frames = start().await;
    let mock = Mock::start(&mut frames, |_, _| {});
    for (name, field, shows) in all_uses() {
        mock.set(|_, _| {});
        change(&frames.db, PUBLISHED);
        let frame = frames.publish(name, &prepared("Orders", &shows)).await;
        // The first answer about the schema still has the published formula.
        let db = frames.db.clone();
        mock.set(move |path, _| {
            if path == "/v1/schema" {
                change(&db, CHANGED);
            }
        });
        let reason = format!("{:#}", frames.tested(&frame.id).await.unwrap_err());
        assert!(reason.contains(&format!("the computed field '{field}'")), "{name}: {reason}");
        change(&frames.db, PUBLISHED);
        let answer = frames.data(&frame.id, &frames.open(&frame).await).await;
        assert_eq!(answer.status, 403, "{name}: {}", answer.body);
    }
}

/// Both looks at the schema show the published formulas, and all queries run with the other ones.
#[tokio::test(flavor = "multi_thread")]
async fn a_formula_that_changes_and_changes_back_changes_no_number() {
    let mut frames = start().await;
    let mock = Mock::start(&mut frames, |_, _| {});
    for (name, field, shows) in all_uses() {
        mock.set(|_, _| {});
        change(&frames.db, PUBLISHED);
        let frame = frames.publish(name, &prepared("Orders", &shows)).await;
        let first = frames.tested(&frame.id).await.unwrap();
        assert!(first.contains(&format!("computed field: {field} = ")), "{name}: {first}");
        mock.queries();
        // The program asks for `/v1/info` directly before each look at the schema.
        let db = frames.db.clone();
        mock.set(move |path, _| match path {
            "/v1/info" => change(&db, PUBLISHED),
            "/v1/schema" => change(&db, CHANGED),
            _ => {}
        });
        assert_eq!(frames.tested(&frame.id).await.unwrap(), first, "{name}");
        let snapshot = frames.db.read().unwrap();
        let now = &snapshot.catalog().collection("orders").unwrap().computed;
        assert!(now.iter().any(|own| own.expression == "0 - total"), "{name}: nothing changed");
        let queries = mock.queries();
        assert!(!queries.is_empty(), "{name}");
        for query in queries {
            assert!(query.contains("| select id, "), "{name}: {query}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn has_and_a_computed_field_cannot_be_in_one_frame() {
    let frames = start().await;
    let far = Computed { name: "far".into(), expression: "lower(city)".into() };
    frames.db.change(move |writer| writer.set_computed("customers", vec![far.clone()])).unwrap();
    let mut shows = plot("bars", Some("far"));
    shows["of"] = json!({ "query": "customers | where has(sales)" });
    let token = frames.token("has", token::Role::Write, Some("viewer"), Some(1));
    let failed = frames.try_publish("has", &prepared("Customers", &shows), token, "yes").await;
    let error = format!("{:#}", failed.err().unwrap());
    assert!(error.contains("has()"), "{error}");
}
