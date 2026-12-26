//! No part of a plot can be a file: not the groups, the series or the numbers.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use lobster_core::{Catalog, Column, QueryResult, Stats, Type, Value};
use lobster_plot::{
    Bars, Fields, Kind, Measure, Plot, Source, check, columns, controls, first_query, query, shape,
    suggest,
};

const HASH: &str = "5e55a1e05e55a1e05e55a1e05e55a1e05e55a1e05e55a1e05e55a1e05e55a1e0";

/// The desktop app knows a file as a file. The web app reads it from JSON.
const TYPES: [Type; 2] = [Type::File, Type::Json];

fn known(photo: Type) -> Vec<Column> {
    let types = [("photo", photo), ("region", Type::String), ("total", Type::Int)];
    types.map(|(name, ty)| Column { name: name.into(), ty }).to_vec()
}

fn plot(kind: Kind, x: Option<&str>, split: Option<&str>, measure: Measure) -> Plot {
    let own = |name: &str| name.to_owned();
    let new = Plot::new(Source::Query("sales".into()), kind);
    Plot { x: x.map(own), split: split.map(own), measure, ..new }
}

/// Each place of each kind that takes a field.
fn plots_of_a_file() -> Vec<Plot> {
    let kinds = [
        Kind::Bars(Bars::Plain),
        Kind::Bars(Bars::Grouped),
        Kind::Bars(Bars::Stacked),
        Kind::Bars(Bars::Share),
        Kind::Line,
        Kind::Area,
        Kind::Progression,
        Kind::Pie { donut: false },
        Kind::Pie { donut: true },
        Kind::Histogram,
        Kind::Heatmap,
    ];
    let mut all = Vec::new();
    for kind in kinds {
        let is_split =
            matches!(kind, Kind::Bars(Bars::Grouped | Bars::Stacked | Bars::Share) | Kind::Heatmap);
        let split = is_split.then_some("region");
        all.push(plot(kind.clone(), Some("photo"), split, Measure::Count));
        if is_split {
            all.push(plot(kind, Some("region"), Some("photo"), Measure::Count));
        }
    }
    for kind in [Kind::Line, Kind::Area] {
        all.push(plot(kind, Some("total"), Some("photo"), Measure::Count));
    }
    for (x, y) in [("photo", "total"), ("total", "photo")] {
        all.push(plot(Kind::Scatter { y: y.into() }, Some(x), None, Measure::Count));
    }
    for measure in [Measure::Sum, Measure::Avg, Measure::Min, Measure::Max] {
        all.push(plot(Kind::Number, None, None, measure("photo".into())));
        all.push(plot(Kind::Bars(Bars::Plain), Some("region"), None, measure("photo".into())));
    }
    all
}

#[test]
fn a_file_is_refused_in_each_place_of_each_kind() {
    let catalog = Catalog::default();
    // An answer that no server gives to a plot, with the complete text of a file.
    let file = format!(r#"{{"name":"scan.pdf","type":"a/b","size":1,"sha256":"{HASH}"}}"#);
    for ty in TYPES {
        let fields = Fields::of_query(&catalog, known(ty.clone()));
        let answer = QueryResult {
            columns: vec![
                Column { name: "x".into(), ty: ty.clone() },
                Column { name: "n".into(), ty: Type::Int },
            ],
            rows: vec![vec![Value::Json(file.clone().into()), Value::Int(1)]],
            stats: Stats::default(),
            versions: None,
            source: None,
        };
        for plot in plots_of_a_file() {
            let errors = [
                check(&plot, &fields).unwrap_err(),
                first_query(&plot, &fields).unwrap_err(),
                query(&plot, &fields, None).unwrap_err(),
                shape(&plot, &fields, None, &answer).unwrap_err(),
            ];
            for error in errors {
                let text = error.message;
                assert!(text.contains("'photo' is a ") && !text.contains(HASH), "{plot:?}: {text}");
            }
        }
    }
}

#[test]
fn nobody_can_select_a_file_for_a_plot() {
    let catalog = Catalog::default();
    for ty in TYPES {
        let fields = Fields::of_query(&catalog, known(ty));
        let all = columns(&fields);
        assert!(all.iter().map(|column| column.name.as_str()).eq(["region", "total"]));
        let first = suggest(Source::Query("sales".into()), &fields);
        check(&first, &fields).unwrap();
        assert!(!format!("{:?}", controls(&first, &all)).contains("photo"));
    }
    // With nothing but a file, there is still the number of records.
    let fields = Fields::of_query(&catalog, known(Type::File)[..1].to_vec());
    let only = suggest(Source::Query("sales".into()), &fields);
    assert_eq!((only.kind, only.x), (Kind::Number, None));
}
