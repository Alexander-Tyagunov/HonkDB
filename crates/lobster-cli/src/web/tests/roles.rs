//! WEB-17: a person whose role hides records.
//!
//! Each test asks two servers the same: one has all records, and the other one only those that the
//! person can see. The answers must be equal, so nothing tells that there is more.

use lobster_core::{Field, Role, Type};

use super::*;

const RULE: &str = "read customers where region = \"north\"; write orders where owner = me()";
/// It is in each hidden record and in the name of the hidden collection.
const HIDDEN: &str = "hidden";

fn fill(writer: &mut Writer<'_>, has_all: bool) -> lobster_core::Result<()> {
    let text = |name: &str| Field::new(name, Type::String);
    writer.create_collection("customers", vec![text("name").indexed(), text("region")])?;
    let orders = vec![
        text("title"),
        text("owner"),
        Field::new("total", Type::Int).indexed(),
        Field::new("customer", Type::Link("customers".into())),
        Field::new("follows", Type::Link("orders".into())),
    ];
    writer.create_collection("orders", orders)?;
    let mut insert = |collection: &str, record: Json| {
        writer.insert_json(collection, record.as_object().unwrap()).map(|_| ())
    };
    insert("customers", json!({ "id": 1, "name": "Ada", "region": "north" }))?;
    insert("customers", json!({ "id": 3, "name": "Eve", "region": "north" }))?;
    // The customer of the second order is hidden. Queries that read more than its id see no value.
    let second = if has_all { json!("2") } else { Json::Null };
    if has_all {
        let name = format!("{HIDDEN} customer");
        insert("customers", json!({ "id": 2, "name": name, "region": "south" }))?;
    }
    insert(
        "orders",
        json!({ "id": 1, "title": "one", "owner": "cleo", "total": 10, "customer": "1" }),
    )?;
    insert(
        "orders",
        json!({ "id": 2, "title": "two", "owner": "cleo", "total": 20, "customer": second }),
    )?;
    if has_all {
        for (id, customer) in [(3, "1"), (4, "2"), (5, "3")] {
            let title = format!("{HIDDEN} order");
            insert(
                "orders",
                json!({ "id": id, "title": title, "owner": "anna", "total": 987_654, "customer": customer }),
            )?;
        }
        writer.create_collection("hidden_plans", vec![text("name")])?;
        let plan = json!({ "name": "hidden plan" });
        writer.insert_json("hidden_plans", plan.as_object().unwrap())?;
    }
    writer.set_roles(vec![Role { name: "sales".into(), rule: RULE.into() }])
}

/// The server with all records, and the one with only the visible ones. Cleo is at both.
struct Two {
    all: (Web, Person),
    seen: (Web, Person),
}

impl Two {
    async fn start() -> Self {
        let start = async |has_all: bool| {
            let web = Web::start_of(program(), move |writer| fill(writer, has_all)).await;
            accounts::add(&web.db, "cleo", "sales", 1, PASSWORD).unwrap();
            let cleo = web.sign_in("cleo").await;
            (web, cleo)
        };
        Self { all: start(true).await, seen: start(false).await }
    }

    /// Asks both, and returns the one answer that they give.
    async fn ask(&self, path: &str, body: &Json) -> Answer {
        self.same(path, &body.to_string()).await
    }

    async fn same(&self, path: &str, body: &str) -> Answer {
        let send = async |(web, cleo): &(Web, Person)| {
            let mut answer = web.post(path, &cleo.head(), body).await;
            answer.headers.retain(|name, _| !["date", "lobster-request-id"].contains(&&name[..]));
            for values in answer.headers.values_mut().flatten() {
                *values = values.replace(&web.port.to_string(), "PORT");
            }
            if path == "/api/schema" && answer.status == 200 {
                // Each server makes this value with a secret key of its own.
                let version = answer.json()["version"].as_str().unwrap().to_owned();
                assert_eq!(version.len(), 16);
                answer.body = answer.body.replacen(&version, "VERSION", 1);
            }
            answer
        };
        let (all, seen) = (send(&self.all).await, send(&self.seen).await);
        assert_eq!((all.status, &all.body), (seen.status, &seen.body), "{path} {body}");
        assert_eq!(all.headers, seen.headers, "{path} {body}");
        // The page can write the name that the person sent, so only other texts count.
        if !body.contains(HIDDEN) {
            assert!(!all.body.contains(HIDDEN) && !all.body.contains("987654"), "{}", all.body);
        }
        all
    }

    async fn query(&self, query: &str) -> Answer {
        self.ask("/api/query", &json!({ "query": query })).await
    }
}

/// The hidden records must be there. Without this, the other tests would prove nothing.
#[tokio::test(flavor = "multi_thread")]
async fn another_person_sees_the_records_that_a_role_hides() {
    let Two { all: (web, cleo), .. } = Two::start().await;
    let anna = web.sign_in("anna").await;
    let query = json!({ "query": "orders | agg count(), sum(total)" });
    let rows = async |person| web.call(person, "/api/query", &query).await.json()["rows"].clone();
    assert_eq!(rows(&anna).await, json!([["5", "2962992"]]));
    assert_eq!(rows(&cleo).await, json!([["2", "30"]]));
}

/// WEB-17: search, links and totals.
#[tokio::test(flavor = "multi_thread")]
async fn a_search_a_link_and_a_total_show_only_the_records_of_the_role() {
    let two = Two::start().await;
    for query in [
        // What the filter, Go to and the list send.
        "customers | where name contains \"hidden\"",
        "customers | where name starts_with \"hidden\" | agg count()",
        "orders | where lower(title) contains \"hidden\"",
        "orders | where id = 4",
        "orders | sort -total | take 1 | select id, title, owner, total, follows",
        "orders | skip 2 | take 5",
        // Links, from both sides.
        "orders | sort id | select title, customer.name, customer.region",
        "orders | where customer.name = \"hidden customer\"",
        "orders | where customer.region = \"south\" | agg count()",
        "orders | where customer.name = null | select id",
        "customers | sort id | select name, with_orders = has(orders)",
        "customers | where not has(orders) | select name",
        // Totals, as the charts ask for them.
        "customers | agg count()",
        "orders | agg count(), sum(total), min(total), max(total), avg(total)",
        "orders | group customer.name | agg count(), sum(total)",
        "orders | group owner | agg n = count()",
        "orders | group customer.region | agg max(total)",
    ] {
        let answer = two.query(query).await;
        assert_eq!(answer.status, 200, "{query}: {}", answer.body);
        for work in ["plan", "scanned", "elapsed_us"] {
            assert!(answer.json().get(work).is_none(), "{query}: {}", answer.body);
        }
    }
    let links = two.query("orders | sort id | select title, customer.name").await.json();
    assert_eq!(links["rows"], json!([["one", "Ada"], ["two", null]]));
    let total = two.query("orders | agg count(), sum(total), max(total)").await.json();
    assert_eq!(total["rows"], json!([["2", "30", "20"]]));

    let schema = two.ask("/api/schema", &json!({})).await;
    assert_eq!(schema.status, 200, "{}", schema.body);
    for part in schema.json()["collections"].as_array().unwrap() {
        // A number would count the hidden records too.
        assert_eq!((&part["is_filtered"], &part["count"]), (&json!(true), &Json::Null), "{part}");
    }
    assert_eq!(two.ask("/api/describe", &json!({})).await.status, 200);
}

/// WEB-17: the link of a visible record has the id of a hidden one, because the id is a value of the
/// visible record. This is the only thing about the hidden record that an answer has.
#[tokio::test(flavor = "multi_thread")]
async fn a_link_shows_only_the_id_of_a_hidden_record() {
    let Two { all: (web, cleo), .. } = Two::start().await;
    let body = json!({ "query": "orders | where id = 2 | select customer, customer.name" });
    let answer = web.call(&cleo, "/api/query", &body).await;
    assert_eq!(answer.json()["rows"], json!([["2", null]]), "{}", answer.body);
    let body = json!({ "query": "customers | where id = 2" });
    let answer = web.call(&cleo, "/api/query", &body).await;
    assert_eq!(answer.json()["rows"], json!([]), "{}", answer.body);
}

/// WEB-17: an error must not tell a hidden record or name from one that does not exist.
#[tokio::test(flavor = "multi_thread")]
async fn an_error_does_not_tell_that_a_record_or_a_name_is_hidden() {
    let two = Two::start().await;
    for query in [
        "hidden_plans",
        "hidden_plan",
        "hidden_plans | agg count()",
        "customers | where has(hidden_plans)",
        "orders | select customer.hidden",
        "orders | where total = \"hidden\"",
        "orders as of today()",
    ] {
        let answer = two.query(query).await;
        assert!([400, 403].contains(&answer.status), "{query}: {}", answer.body);
    }
    let typed = json!({ "query": "orders | where customer = $c",
        "params": { "c": { "type": "link hidden_plans", "value": "1" } } });
    assert_eq!(two.ask("/api/query", &typed).await.status, 400);

    let seen = json!({ "title": "hidden order", "owner": "anna" });
    let record = json!({ "title": "x", "owner": "cleo" });
    // The order 4 is hidden at one server and missing at the other one.
    for change in [
        json!({ "op": "update", "collection": "orders", "id": "4", "record": record }),
        json!({ "op": "update", "collection": "orders", "id": "4", "record": record, "expected": seen }),
        json!({ "op": "delete", "collection": "orders", "id": "4" }),
        json!({ "op": "delete", "collection": "orders", "id": "4", "expected": { "total": "987654" } }),
    ] {
        for dry_run in [true, false] {
            let body = json!({ "changes": [change], "dry_run": dry_run });
            let answer = two.ask("/api/write", &body).await;
            assert_eq!(answer.status, 404, "{body}: {}", answer.body);
        }
    }
    for change in [
        json!({ "op": "insert", "collection": "hidden_plans", "record": { "name": "x" } }),
        json!({ "op": "update", "collection": "customers", "id": "2", "record": { "name": "x" } }),
        json!({ "op": "undo", "change": "1" }),
        // A link to a hidden record must not work better than one to a record that is not there.
        json!({ "op": "insert", "collection": "orders",
            "record": { "title": "x", "owner": "cleo", "customer": "2" } }),
        json!({ "op": "update", "collection": "orders", "id": "1", "record": { "customer": "2" } }),
    ] {
        let body = json!({ "changes": [change], "dry_run": true });
        let answer = two.ask("/api/write", &body).await;
        assert!([400, 403, 404, 409].contains(&answer.status), "{body}: {}", answer.body);
    }
    // The history has the old values of all records.
    for body in [json!({}), json!({ "collection": "orders", "id": 4 })] {
        assert_eq!(two.ask("/api/history", &body).await.status, 403);
    }
}

/// WEB-17: the picture, the choices, the refusals and the files of a plot.
#[tokio::test(flavor = "multi_thread")]
async fn a_plot_shows_only_the_records_and_the_names_of_the_role() {
    let two = Two::start().await;
    let plot = |x: &str, field: &str| {
        json!({ "kind": "bars", "x": x, "y": null, "bucket": null, "split": null,
            "measure": "sum", "field": field, "order": "largest", "limit": null })
    };
    let orders = json!({ "collection": "orders" });
    for (of, settings, status) in [
        (&orders, Json::Null, 200),
        (&orders, plot("owner", "total"), 200),
        (&orders, plot("customer.name", "total"), 200),
        (&orders, plot("customer.hidden", "total"), 200),
        (&json!({ "query": "orders | where total > 0" }), Json::Null, 200),
        // A hidden collection and a missing one.
        (&json!({ "collection": "hidden_plans" }), Json::Null, 422),
        (&json!({ "collection": "hidden_plan" }), Json::Null, 422),
        (&json!({ "query": "hidden_plans" }), Json::Null, 400),
    ] {
        let body = json!({ "act": "draw", "of": of, "plot": settings, "size": [800, 400] });
        let answer = two.ask("/api/plot", &body).await;
        assert_eq!(answer.status, status, "{body}: {}", answer.body);
    }
    for x in ["owner", "customer.name", "customer.region"] {
        let body = json!({ "act": "files", "of": orders, "plot": plot(x, "total") });
        let answer = two.ask("/api/plot", &body).await;
        assert_eq!(answer.status, 200, "{x}: {}", answer.body);
    }
}

/// WEB-17, WEB-21: files take the same way as a query, and suggestions come from the schema.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_has_and_changes_only_the_records_of_the_role() {
    let two = Two::start().await;
    for (query, status) in [
        ("orders | sort id | select id, title, owner, total, follows", 200),
        ("orders | sort id | select title, customer.name", 200),
        ("customers", 200),
        ("hidden_plans", 400),
    ] {
        let body = json!({ "query": query, "kind": "csv", "name": "x" });
        let answer = two.ask("/api/export", &body).await;
        assert_eq!(answer.status, status, "{query}: {}", answer.body);
    }

    let import = async |act: &str, recipe: Option<&str>, file: &str| {
        let job =
            json!({ "act": act, "name": "hidden_plans", "extension": "csv", "recipe": recipe });
        two.same("/api/import", &format!("{job}\n{file}")).await
    };
    let file = "title,owner,customer\nthree,cleo,hidden customer\nfour,cleo,Ada\n";
    let look = import("look", None, file).await;
    assert_eq!(look.status, 200, "{}", look.body);
    let into = "link customer to customers by name\ninto orders";
    let check = import("check", Some(into), file).await;
    assert!([200, 422].contains(&check.status), "{}", check.body);
    // The title belongs to a hidden order, so the row is new and does not change that order.
    let same = "title,owner\nhidden order,cleo\n";
    let check = import("check", Some("update by title\ninto orders"), same).await;
    let ways = [200, 400, 409, 422];
    assert!(ways.contains(&check.status), "{}", check.body);

    // The server refuses ids from Cleo, so a link between new rows cannot work. The preview says it,
    // and the file process stops the check and the save before a change goes to the server.
    let (web, cleo) = &two.all;
    let rows = "title,owner,follows\nfive,cleo,\nsix,cleo,five\n";
    let recipe = "link follows to orders by title\ninto orders";
    let limits = async |recipe: &str| {
        let look = web.import(cleo, "look", Some(recipe), rows).await;
        assert_eq!(look.status, 200, "{}", look.body);
        look.json()["tabs"][0]["limits"].clone()
    };
    let limit = limits(recipe).await;
    assert_eq!((&limit[0]["column"], &limit[0]["stops"]), (&json!("follows"), &json!(false)));
    for act in ["check", "save"] {
        let answer = web.import(cleo, act, Some(recipe), rows).await;
        assert_eq!(answer.status, 422, "{}", answer.body);
        assert!(answer.body.contains("links to a new record"), "{}", answer.body);
        assert!(!answer.body.contains(HIDDEN), "{}", answer.body);
    }
    assert_eq!(limits("into others").await[0]["stops"], json!(true));
    // The server itself refuses an id.
    let chosen = json!({ "op": "insert", "collection": "orders",
        "record": { "id": "9", "title": "x", "owner": "cleo" } });
    let answer = web.call(cleo, "/api/write", &json!({ "changes": [chosen] })).await;
    assert_eq!(answer.status, 403, "{}", answer.body);
    assert_eq!(web.rows(cleo, "orders | agg count()").await, json!([["2"]]));

    // Without the column, the import works.
    let recipe = "drop follows\ninto orders";
    assert_eq!(limits(recipe).await, json!([]));
    let save = web.import(cleo, "save", Some(recipe), rows).await;
    assert_eq!(save.status, 200, "{}", save.body);
    assert_eq!(web.rows(cleo, "orders | agg count()").await, json!([["4"]]));

    let anna = web.sign_in("anna").await;
    let query =
        json!({ "query": "orders | where owner = \"anna\" and total = 987654 | agg count()" });
    let count = web.call(&anna, "/api/query", &query).await.json();
    assert_eq!(count["rows"], json!([["3"]]));
}

/// WEB-17: a role never changes the structure, also when a person sends the request without
/// the page. The check of a dry run is not weaker.
#[tokio::test(flavor = "multi_thread")]
async fn a_role_cannot_change_the_structure() {
    let two = Two::start().await;
    for change in [
        json!({ "op": "create_collection", "collection": "mine",
            "fields": [{ "name": "a", "type": "string" }] }),
        json!({ "op": "add_fields", "collection": "orders", "roles_can_use": true,
            "fields": [{ "name": "a", "type": "string" }] }),
        json!({ "op": "add_fields", "collection": "hidden_plans", "roles_can_use": true,
            "fields": [{ "name": "a", "type": "string" }] }),
        json!({ "op": "set_choices", "collection": "orders", "field": "title", "choices": ["one"] }),
        json!({ "op": "set_currency", "collection": "orders", "field": "total", "currency": "EUR" }),
        json!({ "op": "create_index", "collection": "orders", "field": "title" }),
        json!({ "op": "set_rules", "collection": "orders", "field": "title", "required": true }),
    ] {
        for dry_run in [true, false] {
            let body = json!({ "changes": [change], "dry_run": dry_run });
            let answer = two.ask("/api/write", &body).await;
            assert_eq!(answer.status, 403, "{body}: {}", answer.body);
        }
    }
}
