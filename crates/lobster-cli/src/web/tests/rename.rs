//! WEB-17: another name for a field or a collection, and automatic numbers for a field.

use lobster_core::Role;

use super::*;

/// One record, and a role with a rule that has the name of its field.
async fn start() -> (Web, Person) {
    let web = Web::start_of(program(), |writer| {
        let record = json!({ "name": "one" });
        writer.insert_json("items", record.as_object().unwrap())?;
        let rule = "read items where name = \"one\"".into();
        writer.set_roles(vec![Role { name: "sales".into(), rule }])
    })
    .await;
    accounts::add(&web.db, "cleo", "sales", 1, PASSWORD).unwrap();
    let anna = web.sign_in("anna").await;
    (web, anna)
}

impl Web {
    async fn change(&self, person: &Person, change: &Json, is_dry: bool) -> Answer {
        let body = json!({ "changes": [change], "dry_run": is_dry });
        self.call(person, "/api/write", &body).await
    }
}

/// The rule of a role decides who sees what, so only the owner changes its text.
#[tokio::test(flavor = "multi_thread")]
async fn a_name_in_the_rule_of_a_role_is_for_the_owner() {
    let (web, anna) = start().await;
    for change in [
        json!({ "op": "rename_field", "collection": "items", "field": "name", "to": "title" }),
        json!({ "op": "rename_collection", "collection": "items", "to": "things" }),
    ] {
        for is_dry in [true, false] {
            let answer = web.change(&anna, &change, is_dry).await;
            assert_eq!(answer.status, 403, "{}", answer.body);
            assert_eq!(answer.json()["error"]["code"], "owner_only");
            assert!(!answer.body.contains("sales"), "only the owner sees it: {}", answer.body);
        }
    }
    assert_eq!(web.rows(&anna, "items | select name").await, json!([["one"]]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_name_and_an_old_one() {
    let (web, anna) = start().await;
    let create = json!({ "op": "create_collection", "collection": "bills",
        "fields": [{ "name": "total", "type": "int" }, { "name": "item", "type": "link items" }] });
    assert_eq!(web.change(&anna, &create, false).await.status, 200);

    let rename =
        json!({ "op": "rename_field", "collection": "bills", "field": "total", "to": "sum" });
    let look = web.change(&anna, &rename, true).await;
    assert_eq!(look.status, 200, "{}", look.body);
    assert_eq!(look.json()["renamed"][0]["to"], "sum");
    assert_eq!(web.rows(&anna, "bills | select total").await, json!([]));
    assert_eq!(web.change(&anna, &rename, false).await.status, 200);
    assert_eq!(web.rows(&anna, "bills | select sum").await, json!([]));

    let mut again =
        json!({ "op": "rename_field", "collection": "bills", "field": "item", "to": "total" });
    let answer = web.change(&anna, &again, false).await;
    assert_eq!(answer.status, 409, "{}", answer.body);
    assert_eq!(answer.json()["error"]["code"], "name_retired");
    // Only the owner can use an old name again, so this program does not even ask the server.
    for names in [json!(["total"]), json!([]), Json::Null] {
        again["reuse_names"] = names;
        let answer = web.change(&anna, &again, false).await;
        assert_eq!(answer.status, 403, "{}", answer.body);
        assert!(answer.body.contains("Use the lobster command"), "{}", answer.body);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_who_can_only_read_and_a_role_rename_nothing() {
    let (web, anna) = start().await;
    for name in ["bo", "cleo"] {
        let person = web.sign_in(name).await;
        for change in [
            json!({ "op": "rename_field", "collection": "items", "field": "name", "to": "title" }),
            json!({ "op": "rename_collection", "collection": "items", "to": "things" }),
            json!({ "op": "set_numbers", "collection": "items", "field": "name", "auto": "A-{0}" }),
        ] {
            for is_dry in [true, false] {
                let answer = web.change(&person, &change, is_dry).await;
                assert_eq!(answer.status, 403, "{name}: {}", answer.body);
            }
        }
    }
    assert_eq!(web.rows(&anna, "items | select name").await, json!([["one"]]));
}

/// A record with a number cannot be deleted. A stolen session must not end that.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_starts_numbers_and_cannot_stop_them() {
    let (web, anna) = start().await;
    let numbers =
        json!({ "op": "set_numbers", "collection": "items", "field": "name", "auto": "A-{0}" });
    let answer = web.change(&anna, &numbers, false).await;
    assert_eq!(answer.status, 200, "{}", answer.body);
    let insert = json!({ "op": "insert", "collection": "items", "record": {} });
    assert_eq!(web.change(&anna, &insert, false).await.status, 200);
    let names = json!([["one"], ["A-1"]]);
    assert_eq!(web.rows(&anna, "items | sort id | select name").await, names);

    let mut stop = json!({ "op": "set_numbers", "collection": "items", "field": "name" });
    for auto in [None, Some(Json::Null), Some(json!(1)), Some(json!([]))] {
        if let Some(auto) = auto {
            stop["auto"] = auto;
        }
        for is_dry in [true, false] {
            let answer = web.change(&anna, &stop, is_dry).await;
            assert_eq!(answer.status, 403, "{}", answer.body);
            assert!(answer.body.contains("Use the lobster command"), "{}", answer.body);
        }
    }
    let delete = json!({ "op": "delete", "collection": "items", "id": 2 });
    assert_ne!(web.change(&anna, &delete, false).await.status, 200);
}
