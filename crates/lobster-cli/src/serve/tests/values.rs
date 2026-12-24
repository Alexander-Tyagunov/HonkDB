//! Each type of a value has one form in all answers.

use std::time::{Duration, Instant};

use serde_json::{Value as Json, json};

use super::Server;
use crate::token::Role;

/// The fields, their types, and a value as it is in an answer.
fn all_types() -> Vec<(&'static str, &'static str, Json)> {
    vec![
        ("text", "string", json!("007")),
        ("whole", "int", json!("9223372036854775807")),
        ("part", "float", json!(0.5)),
        ("exact", "decimal", json!("12345678901234567890.123456789")),
        ("euro", "money EUR", json!("24.50")),
        ("yen", "money JPY", json!("1200")),
        ("yes", "bool", json!(true)),
        ("day", "date", json!("2027-01-31")),
        ("time", "timestamp", json!("2027-01-31T09:00:00Z")),
        ("other", "link things", json!("1")),
        ("state", "choice [open, paid]", json!("paid")),
    ]
}

async fn send(server: &Server, route: &str, body: &Json) -> (u16, Json) {
    let path = format!("/v1/{route}");
    let (status, answer) = server.send(Role::Write, "POST", &path, &body.to_string()).await;
    (status, serde_json::from_str(&answer).unwrap())
}

async fn write(server: &Server, change: Json, dry_run: bool) -> (u16, Json) {
    send(server, "write", &json!({ "changes": [change], "dry_run": dry_run })).await
}

/// A server with one record that has all types, in a collection with defaults too.
async fn server() -> (Server, Json) {
    let server = Server::start().await;
    let field = |name: &str, kind: &str| json!({ "name": name, "type": kind });
    let fields: Vec<_> = all_types().iter().map(|(name, kind, _)| field(name, kind)).collect();
    let mut with_default = Vec::new();
    for (name, kind, value) in all_types() {
        let mut field = field(name, kind);
        if !kind.starts_with("link") {
            field["default"] = value;
        }
        with_default.push(field);
    }
    let changes = json!([
        { "op": "keep_history", "days": 90 },
        { "op": "create_collection", "collection": "things", "fields": fields,
          "computed": [{ "name": "twice", "expression": "euro * 2" }] },
        { "op": "create_collection", "collection": "ready", "fields": with_default }
    ]);
    let body = json!({ "changes": changes }).to_string();
    let (status, answer) = server.send(Role::Admin, "POST", "/v1/write", &body).await;
    assert_eq!(status, 200, "{answer}");
    let record: Json =
        all_types().into_iter().map(|(name, _, value)| (name.to_owned(), value)).collect();
    (server, record)
}

/// The type in an answer. A choice has no list.
fn short(kind: &str) -> &str {
    if kind.starts_with("choice") { "choice" } else { kind }
}

#[tokio::test(flavor = "multi_thread")]
async fn each_type_has_the_same_form_in_all_answers() {
    let (server, record) = server().await;
    let insert = json!({ "op": "insert", "collection": "things", "record": record });
    let mut full = record.clone();
    full["twice"] = json!("49");
    let mut types: Json = all_types()
        .iter()
        .map(|(name, kind, _)| ((*name).to_owned(), json!(short(kind))))
        .collect();
    types["twice"] = json!("decimal");

    let (status, answer) = write(&server, insert.clone(), true).await;
    assert_eq!(status, 200, "{answer}");
    let wanted = json!([{ "collection": "things", "id": "1", "before": null, "after": full }]);
    assert_eq!((&answer["records"], &answer["types"]["things"]), (&wanted, &types));
    assert_eq!(answer["more"], json!(0));

    let (_, answer) = write(&server, insert, false).await;
    assert_eq!(answer["inserted_ids"], json!(["1"]));
    let change = answer["change"].clone();
    assert!(change.is_u64(), "{answer}");

    let (_, answer) = send(&server, "query", &json!({ "query": "things" })).await;
    let columns = answer["columns"].as_array().unwrap().iter();
    let row =
        columns.zip(answer["rows"][0].as_array().unwrap()).zip(answer["types"].as_array().unwrap());
    let mut count = 0;
    for ((name, value), kind) in row {
        let name = name.as_str().unwrap();
        let (value_wanted, kind_wanted) = if name == "id" {
            (json!("1"), json!("int"))
        } else {
            (full[name].clone(), types[name].clone())
        };
        assert_eq!((value, kind), (&value_wanted, &kind_wanted), "{name}");
        count += 1;
    }
    assert_eq!(count, all_types().len() + 2);
    let text = "things | agg count(), sum(euro), avg(whole)";
    let (_, answer) = send(&server, "query", &json!({ "query": text })).await;
    assert_eq!(answer["rows"][0].as_array().unwrap()[..2], [json!("1"), json!("24.50")]);

    // The history of a record, and of a change. An id can be a text or a number.
    for id in [json!("1"), json!(1)] {
        let (status, answer) =
            send(&server, "history", &json!({ "collection": "things", "id": id })).await;
        assert_eq!(status, 200, "{answer}");
        let mut stored = types.clone();
        stored.as_object_mut().unwrap().remove("twice");
        assert_eq!(answer["changes"][0]["after"], record);
        assert_eq!(answer["types"]["things"], stored);
    }
    let (_, answer) = send(&server, "history", &json!({ "change": change })).await;
    assert_eq!(answer["states"][0]["id"], json!("1"));
    assert_eq!(answer["states"][0]["after"], record);
    assert_eq!(answer["types"]["things"]["euro"], json!("money EUR"));

    // The defaults.
    let insert = json!({ "op": "insert", "collection": "ready", "record": { "other": "1" } });
    let (status, answer) = write(&server, insert, false).await;
    assert_eq!(status, 200, "{answer}");
    let mut defaults = record.clone();
    defaults.as_object_mut().unwrap().remove("other");
    let wanted = json!([{ "collection": "ready", "id": "1", "record": defaults }]);
    assert_eq!(answer["defaults"], wanted);
    assert_eq!(answer["types"]["ready"]["yen"], json!("money JPY"));
    server.stop().await;
}

/// The field `part` of all records in `things`, as the text in the answer.
async fn parts(server: &Server) -> Vec<String> {
    let query = json!({ "query": "things | sort id | select part", "max_rows": 10_000 });
    let query = query.to_string();
    let (status, answer) = server.send(Role::Write, "POST", "/v1/query", &query).await;
    assert_eq!(status, 200, "{answer}");
    let (_, rows) = answer.split_once(r#""rows":[["#).unwrap();
    let (rows, _) = rows.split_once("]]").unwrap();
    rows.split("],[").map(str::to_owned).collect()
}

fn bits(text: &str) -> u64 {
    text.parse::<f64>().unwrap().to_bits()
}

/// Writes each value to its record again, on the condition that the record still has it.
async fn write_again(server: &Server, texts: &[String]) {
    let update = |(i, text): (usize, &String)| {
        format!(
            r#"{{"op":"update","collection":"things","id":"{}","expected":{{"part":{text}}},"record":{{"part":{text}}}}}"#,
            i + 1
        )
    };
    let changes: Vec<_> = texts.iter().enumerate().map(update).collect();
    let body = format!(r#"{{"changes":[{}]}}"#, changes.join(","));
    let (status, answer) = server.send(Role::Write, "POST", "/v1/write", &body).await;
    assert_eq!(status, 200, "{answer:.500}");
}

/// Most of these are very large or very small. The start is fixed, so each run has the same ones.
#[tokio::test(flavor = "multi_thread")]
async fn random_floats_come_back_and_are_the_expected_values() {
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let random = std::iter::repeat_with(move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        f64::from_bits(state)
    });
    let values: Vec<f64> = random.filter(|v| v.is_finite()).take(5000).collect();
    let (server, _) = server().await;
    let line = |v: &f64| {
        format!(r#"{{"op":"insert","collection":"things","record":{{"part":{v:e}}}}}"#) + "\n"
    };
    let body = "{}\n".to_owned() + &values.iter().map(line).collect::<String>();
    let (status, answer) = server.send(Role::Write, "POST", "/v1/load", &body).await;
    assert_eq!(status, 200, "{answer:.500}");
    let texts = parts(&server).await;
    assert_eq!(texts.len(), values.len());
    for (v, text) in values.iter().zip(&texts) {
        assert_eq!(v.to_bits(), bits(text), "{v:e} came back as {text}");
    }
    write_again(&server, &texts).await;
    assert_eq!(parts(&server).await, texts);

    let list: Vec<_> =
        texts[..500].iter().map(|t| format!(r#"{{"type":"float","value":{t}}}"#)).collect();
    let query = "things | where part in $all | agg count()";
    let body = format!(r#"{{"query":"{query}","params":{{"all":[{}]}}}}"#, list.join(","));
    let (_, answer) = server.send(Role::Write, "POST", "/v1/query", &body).await;
    assert!(answer.contains(r#""rows":[["500"]]"#), "{answer:.500}");
    server.stop().await;
}

/// Without its feature `float_roundtrip`, `serde_json` can change the last digit of a float. The test
/// reads the texts itself, because the library would make the same error two times.
#[tokio::test(flavor = "multi_thread")]
async fn a_float_comes_back_with_the_same_bits() {
    const TEXTS: [&str; 14] = [
        "0.9452706955539223",
        "0.19688968915087834",
        "1.7e308",
        "0.38120423768821243",
        "968.7302436888135",
        "952.2914367995107",
        "0.30000000000000004",
        "-0.9452706955539223",
        "1.7976931348623157e308",
        "2.2250738585072014e-308",
        "5e-324",
        "-0.0",
        "1.50",
        // More digits than a float has. The nearest float is the right one.
        "0.94527069555392230000000000000000001",
    ];
    let (server, _) = server().await;
    let insert = |text: &str| {
        format!(r#"{{"op":"insert","collection":"things","record":{{"part":{text}}}}}"#)
    };
    let changes = TEXTS.map(insert).join(",");
    let body = format!(r#"{{"changes":[{changes}]}}"#);
    let (status, answer) = server.send(Role::Write, "POST", "/v1/write", &body).await;
    assert_eq!(status, 200, "{answer}");
    let texts = parts(&server).await;
    assert_eq!(texts.len(), TEXTS.len());
    for (sent, got) in TEXTS.into_iter().zip(&texts) {
        assert_eq!(bits(sent), bits(got), "{sent} came back as {got}");
    }
    // The server writes the largest float with 309 digits, and must accept that too.
    assert!(texts.iter().any(|text| text.len() == 309));
    write_again(&server, &texts).await;
    assert_eq!(parts(&server).await, texts);
    server.stop().await;
}

/// The longest list of choices, with the longest names.
#[tokio::test(flavor = "multi_thread")]
async fn a_value_that_is_not_in_a_list_gets_a_quick_answer() {
    let server = Server::start().await;
    let names: Vec<_> = (0..1000).map(|i| format!("{}{i:04}", "a".repeat(96))).collect();
    let fields =
        json!([{ "name": "state", "type": format!("choice [{}]", names.join(", ")) }]);
    let new = json!({ "op": "create_collection", "collection": "long", "fields": fields });
    let body = json!({ "changes": [new] }).to_string();
    let (status, answer) = server.send(Role::Admin, "POST", "/v1/write", &body).await;
    assert_eq!(status, 200, "{answer:.500}");
    // One is very long, one is similar to no name, and one is similar to all of them.
    for value in ["a".repeat(1 << 20), "b".repeat(100), "a".repeat(96) + "zzzz"] {
        let start = Instant::now();
        let param = json!({ "query": "long | where state = $v", "params": { "v": value } });
        let (status, answer) = send(&server, "query", &param).await;
        assert_eq!((status, &answer["error"]["code"]), (400, &json!("invalid_value")));
        assert!(answer["error"]["message"].as_str().unwrap().len() < 1000);
        let insert = json!({ "op": "insert", "collection": "long", "record": { "state": value } });
        let (status, answer) = write(&server, insert, true).await;
        assert_eq!((status, &answer["error"]["code"]), (400, &json!("invalid_value")));
        assert!(answer["error"]["message"].as_str().unwrap().len() < 1000);
        // It is much less than this. The bound is for a busy computer and a debug build.
        assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());
    }
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_can_use_the_values_of_an_answer_and_no_rounded_number() {
    let (server, record) = server().await;
    let insert = json!({ "op": "insert", "collection": "things", "record": record });
    assert_eq!(write(&server, insert.clone(), false).await.0, 200);
    assert_eq!(write(&server, insert, false).await.0, 200);
    for field in ["exact", "euro"] {
        for dry_run in [true, false] {
            let record = json!({ field: 24.5 });
            for change in [
                json!({ "op": "insert", "collection": "things", "record": record }),
                json!({ "op": "update", "collection": "things", "id": "1", "record": record }),
                json!({ "op": "set_rules", "collection": "things", "field": field, "default": 24.5 }),
                json!({ "op": "create_collection", "collection": "new",
                        "fields": [{ "name": "a", "type": "decimal", "default": 24.5 }] }),
            ] {
                let (status, answer) = write(&server, change, dry_run).await;
                assert_eq!((status, &answer["error"]["code"]), (400, &json!("invalid_value")));
                assert!(!answer.to_string().contains("24.5"), "{answer}");
            }
        }
    }
    // An id has one text.
    for id in
        [json!("01"), json!("+1"), json!(" 1"), json!("1.0"), json!(1.5), json!(-1), json!("")]
    {
        for change in [
            json!({ "op": "delete", "collection": "things", "id": id }),
            json!({ "op": "insert", "collection": "things", "record": { "id": id } }),
        ] {
            let (status, answer) = write(&server, change, false).await;
            assert_eq!(status, 400, "{id}: {answer}");
        }
        let body = json!({ "collection": "things", "id": id });
        assert_eq!(send(&server, "history", &body).await.0, 400, "{id}");
    }
    let changes = json!({ "changes": [
        { "op": "update", "collection": "things", "id": "2", "record": { "whole": 5, "other": 1 } },
        { "op": "delete", "collection": "things", "id": "2" },
        { "op": "insert", "collection": "things", "record": { "id": "9007199254740993" } }
    ] });
    let (status, answer) = send(&server, "write", &changes).await;
    assert_eq!((status, &answer["inserted_ids"]), (200, &json!(["9007199254740993"])), "{answer}");
    server.stop().await;
}
