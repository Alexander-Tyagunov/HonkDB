//! Two people change the file of one record at the same moment.

use lobster_core::{Computed, File, Value};

use super::record_files::{scan, start, value};
use super::*;

/// WEB-24: another person is faster than the save, after the web server compared the file.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_changes_directly_before_the_save_stays() {
    let (web, anna) = start().await;
    // The owner gives the paper 1 this file, or none.
    let set = |file: Option<(&'static str, &'static [u8])>| {
        let db = web.database.clone();
        move || {
            db.change(move |writer| {
                let f = writer.catalog().collection("papers")?.field("scan")?;
                let file = match file {
                    Some((name, content)) => {
                        let file = File::new(name, None, content.to_vec())?;
                        Value::File(Box::new(file))
                    }
                    None => Value::Null,
                };
                writer.update("papers", 1, &[(f, file)])
            })
            .unwrap();
        }
    };
    let before = |work: Box<dyn FnOnce() + Send>| *web.before_write.lock().unwrap() = Some(work);
    let one = Some(("a.txt", &b"one"[..]));
    // The second one has the same name, type and size.
    let others = [Some(("b.txt", &b"four"[..])), Some(("a.txt", &b"two"[..])), None];
    let cases = others.map(|other| (one, other)).into_iter().chain([(None, one)]);
    for (old, other) in cases {
        for name in [json!("new.txt"), Json::Null] {
            set(old)();
            let seen = web.scan_of(&anna, 1).await;
            before(Box::new(set(other)));
            let job = json!({ "place": scan(1), "name": name, "seen": seen });
            let answer = web.change_file(&anna, &job, b"").await;
            assert!(web.before_write.lock().unwrap().is_none(), "the change came before the save");
            assert_eq!(answer.status, 409, "{job}: {}", answer.body);
            let now = other.map_or(Json::Null, |(name, text)| value(name, "text/plain", text));
            assert_eq!(web.scan_of(&anna, 1).await, now, "{job}");
            // The words are those of a change that came earlier.
            let early = web.change_file(&anna, &job, b"").await;
            assert_eq!((early.status, &early.body), (409, &answer.body), "{job}");
        }
    }

    // A change of another field does not stop the change of a file.
    for (old, name) in [(None, json!("new.txt")), (one, json!("new.txt")), (one, Json::Null)] {
        set(old)();
        let seen = web.scan_of(&anna, 1).await;
        let db = web.database.clone();
        before(Box::new(move || {
            db.change(|writer| {
                let f = writer.catalog().collection("papers")?.field("title")?;
                writer.update("papers", 1, &[(f, Value::Str("other".into()))])
            })
            .unwrap();
        }));
        let job = json!({ "place": scan(1), "name": name, "seen": seen });
        assert_eq!(web.change_file(&anna, &job, b"").await.status, 200, "{job}");
        assert!(web.before_write.lock().unwrap().is_none(), "{job}");
        assert_eq!(web.scan_of(&anna, 1).await["name"], name);
    }
}

/// WEB-24: a computed field can show a file, and nobody can write it.
#[tokio::test(flavor = "multi_thread")]
async fn a_computed_file_changes_only_with_its_source() {
    let (web, anna) = start().await;
    web.database
        .change(|writer| {
            let copy = Computed { name: "copy".into(), expression: "scan".into() };
            writer.set_computed("papers", vec![copy])
        })
        .unwrap();
    assert_eq!(web.put(&anna, &scan(1), "a.txt", b"one").await.status, 200);
    let now = value("a.txt", "text/plain", b"one");
    let rows = web.rows(&anna, "papers | where id = 1 | select scan, copy").await;
    assert_eq!(rows, json!([[now, now]]));
    let mut copy = scan(1);
    copy["field"] = json!("copy");
    for seen in [&now, &Json::Null] {
        for name in [json!("new.txt"), Json::Null] {
            let job = json!({ "place": copy, "name": name, "seen": seen });
            let answer = web.change_file(&anna, &job, b"").await;
            assert_eq!(answer.status, 404, "{job}: {}", answer.body);
        }
    }
    assert_eq!(web.scan_of(&anna, 1).await, now);
    // The database server compares only stored fields, so the page must leave the others out.
    for (name, status) in [("copy", 400), ("scan", 200)] {
        let expected = Json::from_iter([(name, now["sha256"].clone())]);
        let delete =
            json!({ "op": "delete", "collection": "papers", "id": "1", "expected": expected });
        let answer = web.call(&anna, "/api/write", &json!({ "changes": [delete] })).await;
        assert_eq!(answer.status, status, "{name}: {}", answer.body);
    }
}
