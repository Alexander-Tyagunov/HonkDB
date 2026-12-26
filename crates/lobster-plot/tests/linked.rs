//! Plots with one group for each linked record.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::path::PathBuf;

use lobster_core::{Catalog, Column, Database, Field, QueryOptions, Snapshot, Type, Value};
use lobster_plot::{
    Bars, Fields, GroupKind, GroupNames, Kind, MAX_NAME, MAX_ROWS, Measure, Numbers, Order, Plot,
    Shape, Source, counted_query, first_query, link_names, query, shape, shape_of_known_groups,
    shape_of_large_groups,
};
use serde_json::json;

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Customers with these names, and as many orders for each of them. One more order has no customer.
fn shop(name: &str, customers: &[(Option<&str>, usize)]) -> (Dir, Database) {
    let dir = std::env::temp_dir().join(format!("lobster-linked-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let dir = Dir(dir);
    let db = Database::create(dir.0.join("test.lobster")).unwrap();
    let mut writer = db.write().unwrap();
    let fields = vec![Field::new("country", Type::String), Field::new("name", Type::String)];
    writer.create_collection("customers", fields).unwrap();
    let link = Field::new("customer", Type::Link("customers".into()));
    writer.create_collection("orders", vec![link, Field::new("paid", Type::Bool)]).unwrap();
    for (i, (name, orders)) in customers.iter().enumerate() {
        let customer = json!({ "country": "NL", "name": name });
        writer.insert_json("customers", customer.as_object().unwrap()).unwrap();
        for paid in 0..*orders {
            let order = json!({ "customer": i + 1, "paid": paid % 2 == 0 });
            writer.insert_json("orders", order.as_object().unwrap()).unwrap();
        }
    }
    writer.insert_json("orders", json!({ "paid": true }).as_object().unwrap()).unwrap();
    writer.commit().unwrap();
    (dir, db)
}

fn by_customer(kind: Kind) -> Plot {
    let source = Source::Collection("orders".into());
    Plot { x: Some("customer".into()), ..Plot::new(source, kind) }
}

fn draw(snapshot: &Snapshot, plot: &Plot, fields: &Fields<'_>) -> Shape {
    let options = QueryOptions { max_rows: MAX_ROWS, ..QueryOptions::default() };
    let answer = snapshot.query(&query(plot, fields, None).unwrap(), &options).unwrap();
    shape(plot, fields, None, &answer).unwrap()
}

fn draw_all(db: &Database, plot: &Plot) -> Shape {
    let snapshot = db.read().unwrap();
    let fields = Fields::of_collection(snapshot.catalog(), "orders").unwrap();
    draw(&snapshot, plot, &fields)
}

fn labels(shape: &Shape) -> Vec<&str> {
    shape.groups.iter().map(|group| group.label.as_str()).collect()
}

#[test]
fn a_group_has_the_name_of_its_record() {
    let (_dir, db) = shop("names", &[(Some("Zoe"), 3), (Some("Ann"), 2), (Some("Empty"), 1)]);
    let bars = draw_all(&db, &by_customer(Kind::Bars(Bars::Plain)));
    assert_eq!(labels(&bars), ["Ann", "Empty", "Zoe", "Empty*"]);
    assert_eq!(bars.groups[3].kind, GroupKind::Empty);
    assert_eq!(bars.title, "Number of records by customer name");
    assert_eq!(bars.table(Numbers::Exact).csv().unwrap().lines().nth(1), Some("Ann,2"));

    let largest = Plot { order: Order::Largest, limit: Some(1), ..by_customer(bars.kind) };
    assert_eq!(labels(&draw_all(&db, &largest)), ["Zoe"]);
}

#[test]
fn two_records_with_the_same_name_stay_two_groups() {
    let customers = [(Some("Ann"), 3), (Some("Ann"), 2), (Some("Ann (1)"), 1), (None, 1)];
    let (_dir, db) = shop("same", &customers);
    let bars = draw_all(&db, &by_customer(Kind::Bars(Bars::Plain)));
    let mut all = labels(&bars);
    all.sort_unstable();
    assert_eq!(all, ["Ann (1)", "Ann (1)*", "Ann (2)", "Empty", "customers 4"]);
    assert_eq!(bars.x_name, "customer name and id");
    // The first of two such groups alone needs no id.
    let one = Plot { order: Order::Largest, limit: Some(1), ..by_customer(bars.kind) };
    let one = draw_all(&db, &one);
    assert_eq!((labels(&one), one.x_name.as_str()), (vec!["Ann"], "customer name"));
}

#[test]
fn other_people_do_not_see_the_name_of_a_small_group() {
    let customers = [(Some("Zoe"), 9), (Some("Ann"), 3), (Some("Bo"), 6), (Some("Cy"), 2)];
    let (_dir, db) = shop("small", &customers);
    let snapshot = db.read().unwrap();
    let fields = Fields::of_collection(snapshot.catalog(), "orders").unwrap();
    let plot = by_customer(Kind::Bars(Bars::Plain));
    let query = counted_query(&plot, &fields, None).unwrap();
    let answer = snapshot.query(&query, &QueryOptions::default()).unwrap();
    let bars = shape_of_large_groups(&plot, &fields, None, &answer).unwrap();
    assert_eq!(labels(&bars), ["Bo", "Zoe", "Other (3 groups)"]);
    // The person who publishes a frame reads the names of these columns.
    let columns = bars.table(Numbers::Shown).columns;
    let columns: Vec<&str> = columns.iter().map(|column| column.name.as_str()).collect();
    assert_eq!(columns, ["customer name and id", "Number of records"]);
}

#[test]
fn a_page_for_everybody_has_only_the_names_that_the_owner_confirmed() {
    let customers = [(Some("Zoe"), 9), (Some("Ann"), 8), (Some("Bo"), 7), (Some("Cy"), 6)];
    let (_dir, db) = shop("known", &customers);
    let draw = |plot: &Plot, names: Option<&GroupNames>| {
        let snapshot = db.read().unwrap();
        let fields = Fields::of_collection(snapshot.catalog(), "orders").unwrap();
        let query = counted_query(plot, &fields, None).unwrap();
        let answer = snapshot.query(&query, &QueryOptions::default()).unwrap();
        match names {
            Some(names) => shape_of_known_groups(plot, &fields, None, &answer, names).unwrap(),
            None => shape_of_large_groups(plot, &fields, None, &answer).unwrap(),
        }
    };
    let keys = |shape: &Shape| {
        shape.names().map(|names| names.into_iter().map(|(key, _)| key.to_owned()).collect())
    };
    let rename = |id: u64, name: &str| {
        let mut writer = db.write().unwrap();
        let change = json!({ "name": name });
        writer.update_json("customers", id, change.as_object().unwrap()).unwrap();
        writer.commit().unwrap();
    };

    for kind in [Kind::Bars(Bars::Plain), Kind::Pie { donut: false }] {
        let plot = by_customer(kind);
        // Cy is in the others, with the order that has no customer.
        let known: GroupNames = keys(&draw(&plot, None));
        assert_eq!(known[0].iter().collect::<Vec<_>>(), ["1 Zoe", "2 Ann", "3 Bo"]);
        assert_eq!(draw(&plot, Some(&known)), draw(&plot, None));
        rename(2, "ann@example.com");
        let shape = draw(&plot, Some(&known));
        let mut names = labels(&shape);
        names.sort_unstable();
        assert_eq!(names, ["Bo", "Other (3 groups)", "Zoe"]);
        rename(2, "Ann");
    }

    // The colors have the same rule, and yes and no need no confirmation.
    let plot = Plot {
        x: Some("paid".into()),
        split: Some("customer".into()),
        measure: Measure::Count,
        ..by_customer(Kind::Bars(Bars::Stacked))
    };
    let nothing = draw(&plot, Some(&GroupNames::default()));
    assert_eq!(labels(&nothing), ["false", "true"]);
    let series = nothing.series.iter().map(|series| series.group.as_ref().unwrap().kind);
    assert_eq!(series.collect::<Vec<_>>(), [GroupKind::Other { groups: 5 }]);
}

#[test]
fn records_with_the_same_start_of_a_long_name_keep_their_ids() {
    let long = "'".repeat(1_000);
    let (one, two) = (format!("{long}1"), format!("{long}2"));
    let (_dir, db) = shop("long", &[(Some(&one), 3), (Some(&two), 2)]);
    let bars = draw_all(&db, &by_customer(Kind::Bars(Bars::Plain)));
    let names = labels(&bars);
    assert!(names[0].ends_with("'… (1)") && names[1].ends_with("'… (2)"), "{names:?}");
    assert!(names.iter().all(|name| name.chars().count() <= MAX_NAME));
}

#[test]
fn the_colors_have_names_too() {
    let (_dir, db) = shop("split", &[(Some("Zoe"), 3), (Some("Ann"), 2)]);
    let plot = Plot {
        x: Some("paid".into()),
        split: Some("customer".into()),
        ..by_customer(Kind::Bars(Bars::Stacked))
    };
    let shape = draw_all(&db, &plot);
    let names = shape.series.iter().map(|series| series.group.as_ref().unwrap().label.as_str());
    assert_eq!(names.collect::<Vec<_>>(), ["Zoe", "Ann", "Empty"]);
    assert_eq!(shape.split_name.as_deref(), Some("customer name"));
}

#[test]
fn a_person_who_cannot_read_the_linked_records_sees_ids() {
    let (_dir, db) = shop("hidden", &[(Some("Zoe"), 3), (Some("Ann"), 2)]);
    let snapshot = db.read().unwrap();
    // The catalog has only what a person can read.
    let catalog = Catalog::default();
    let customer = Column { name: "customer".into(), ty: Type::Link("customers".into()) };
    let fields = Fields::of_query(&catalog, vec![customer]);
    let source = Source::Query("orders".into());
    let plot = Plot { source, ..by_customer(Kind::Bars(Bars::Plain)) };
    assert!(!query(&plot, &fields, None).unwrap().contains("name"));
    let bars = draw(&snapshot, &plot, &fields);
    assert_eq!(labels(&bars), ["1", "2", "Empty"]);
    assert_eq!(bars.x_name, "customer");
}

#[test]
fn a_field_that_comes_later_does_not_name_the_records_of_an_earlier_plot() {
    let (_dir, db) = shop("later", &[(Some("Zoe"), 3), (Some("Ann"), 2)]);
    let snapshot = db.read().unwrap();
    let plot = by_customer(Kind::Bars(Bars::Plain));
    // Before somebody added the field `name`, the first field named a customer.
    let mut earlier = snapshot.catalog().clone();
    let customers = earlier.collections.iter_mut().find(|own| own.name == "customers").unwrap();
    assert_eq!(customers.fields.pop().unwrap().name, "name");
    let names = link_names(&plot, &Fields::of_collection(&earlier, "orders").unwrap()).unwrap();
    assert_eq!(names, [Some("customer.country".into()), None]);

    let today = || Fields::of_collection(snapshot.catalog(), "orders").unwrap();
    assert_eq!(draw(&snapshot, &plot, &today()).x_name, "customer name");
    let kept = draw(&snapshot, &plot, &today().with_names(names));
    assert_eq!(kept.x_name, "customer country and id");
    assert_eq!(labels(&kept), ["NL (1)", "NL (2)", "Empty"]);

    // A plot that showed ids still shows them.
    let ids = draw(&snapshot, &plot, &today().with_names([None, None]));
    assert_eq!((labels(&ids), ids.x_name.as_str()), (vec!["1", "2", "Empty"], "customer"));
    let gone = today().with_names([Some("customer.gone".into()), None]);
    assert!(query(&plot, &gone, None).is_err());
    let number = today().with_names([Some("customer.id".into()), None]);
    assert!(query(&plot, &number, None).is_err());
}

#[test]
fn an_answer_with_another_column_is_refused() {
    let (_dir, db) = shop("columns", &[(Some("Zoe"), 3), (Some("Ann"), 2)]);
    let snapshot = db.read().unwrap();
    let fields = Fields::of_collection(snapshot.catalog(), "orders").unwrap();
    let run = |text: &str| snapshot.query(text, &QueryOptions::default()).unwrap();
    let points = Plot { x: Some("id".into()), ..by_customer(Kind::Scatter { y: "id".into() }) };
    let steps = Plot { x: Some("id".into()), ..by_customer(Kind::Histogram) };
    for plot in [by_customer(Kind::Bars(Bars::Plain)), points, steps] {
        let first = first_query(&plot, &fields).unwrap().map(|text| run(&text));
        let answer = run(&query(&plot, &fields, first.as_ref()).unwrap());
        shape(&plot, &fields, first.as_ref(), &answer).unwrap();

        let late = Column { name: "late".into(), ty: Type::String };
        let mut wider = answer.clone();
        wider.columns.push(late.clone());
        wider.rows.iter_mut().for_each(|row| row.push(Value::Str("value".into())));
        assert!(shape(&plot, &fields, first.as_ref(), &wider).is_err(), "{:?}", plot.kind);
        let mut turned = answer.clone();
        turned.columns.reverse();
        assert!(shape(&plot, &fields, first.as_ref(), &turned).is_err(), "{:?}", plot.kind);
        if let Some(mut first) = first {
            first.columns.push(late);
            first.rows.iter_mut().for_each(|row| row.push(Value::Str("value".into())));
            assert!(shape(&plot, &fields, Some(&first), &answer).is_err(), "{:?}", plot.kind);
        }
    }
}
