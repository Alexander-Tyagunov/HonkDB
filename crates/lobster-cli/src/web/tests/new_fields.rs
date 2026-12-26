//! WEB-17: new fields in a collection that has records and roles.

use lobster_core::Role;

use super::*;
use crate::web::api::schema_changes;

/// Cleo has a role that can use `items`, and there is one record.
async fn start() -> (Web, Person) {
    let web = Web::start_of(program(), |writer| {
        let record = json!({ "name": "one" });
        writer.insert_json("items", record.as_object().unwrap())?;
        writer.set_roles(vec![Role { name: "sales".into(), rule: "read items".into() }])
    })
    .await;
    accounts::add(&web.db, "cleo", "sales", 1, PASSWORD).unwrap();
    let anna = web.sign_in("anna").await;
    (web, anna)
}

impl Web {
    async fn add_field(&self, person: &Person, is_dry: bool, agreed: Option<bool>) -> Answer {
        let mut change = json!({ "op": "add_fields", "collection": "items",
            "fields": [{ "name": "country", "type": "string" }], "fill": { "country": "DE" } });
        if let Some(agreed) = agreed {
            change["roles_can_use"] = agreed.into();
        }
        let body = json!({ "changes": [change], "dry_run": is_dry });
        self.call(person, "/api/write", &body).await
    }

    async fn field_names(&self, person: &Person) -> Vec<String> {
        let schema = self.call(person, "/api/schema", &json!({})).await.json();
        let all = schema["collections"].as_array().unwrap();
        let items = all.iter().find(|one| one["name"] == "items").unwrap();
        let fields = items["fields"].as_array().unwrap();
        fields.iter().map(|field| field["name"].as_str().unwrap().to_owned()).collect()
    }
}

/// The web server never says yes in the place of a person.
#[tokio::test(flavor = "multi_thread")]
async fn a_field_that_a_role_can_use_needs_a_yes() {
    let (web, anna) = start().await;
    let old = web.field_names(&anna).await;

    let look = web.add_field(&anna, true, None).await;
    assert_eq!(look.status, 200, "{}", look.body);
    let added = look.json()["added_fields"][0].clone();
    assert_eq!((&added["filled"], &added["visible_to_roles"]), (&json!(1), &json!(true)));
    assert!(!look.body.contains("sales"), "only the owner sees the names: {}", look.body);
    assert_eq!(web.field_names(&anna).await, old);

    for agreed in [None, Some(false)] {
        let save = web.add_field(&anna, false, agreed).await;
        assert_eq!(save.status, 409, "{}", save.body);
        assert_eq!(save.json()["error"]["code"], "roles_can_use");
        assert_eq!(web.field_names(&anna).await, old);
    }

    let save = web.add_field(&anna, false, Some(true)).await;
    assert_eq!(save.status, 200, "{}", save.body);
    assert_eq!(web.rows(&anna, "items | select name, country").await, json!([["one", "DE"]]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_who_can_only_read_and_a_role_add_no_field() {
    let (web, anna) = start().await;
    let old = web.field_names(&anna).await;
    for name in ["bo", "cleo"] {
        let person = web.sign_in(name).await;
        for is_dry in [true, false] {
            let answer = web.add_field(&person, is_dry, Some(true)).await;
            assert_eq!(answer.status, 403, "{name}: {}", answer.body);
        }
    }
    assert_eq!(web.field_names(&anna).await, old);
}

/// An older server has no list. A newer one can have changes that this web server does not let through.
#[test]
fn a_page_offers_only_changes_that_both_servers_know() {
    for (info, expected) in [
        (json!({ "version": "1" }), vec![]),
        (json!({ "schema_changes": null }), vec![]),
        (json!({ "schema_changes": [1, "drop_all", "add_fields"] }), vec!["add_fields"]),
    ] {
        assert_eq!(schema_changes(&info), expected, "{info}");
    }
}

/// The database server tells more in this answer, such as its version and the token.
#[tokio::test(flavor = "multi_thread")]
async fn the_page_gets_only_the_names_of_the_new_changes() {
    let (web, anna) = start().await;
    let answer = web.call(&anna, "/api/schema-changes", &json!({})).await;
    assert_eq!(answer.status, 200, "{}", answer.body);
    let names = ["add_fields", "rename_field", "rename_collection"];
    assert_eq!(answer.json(), json!({ "schema_changes": names }));
    assert_eq!(web.post("/api/schema-changes", "", "{}").await.status, 401);
}
