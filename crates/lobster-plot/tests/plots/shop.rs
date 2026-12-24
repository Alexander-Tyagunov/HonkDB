//! A small shop with sales, for the tests.

use std::path::PathBuf;

use lobster_core::{Database, Field, InputError, QueryOptions, QueryResult, Type};
use lobster_plot::{
    Amount, Fields, Kind, MAX_ROWS, Measure, Plot, Shape, Source, counted_query, first_query,
    query, shape, shape_of_large_groups,
};
use serde_json::json;

type Drawn = Result<Shape, InputError>;
type Query = fn(&Plot, &Fields<'_>, Option<&QueryResult>) -> Result<String, InputError>;
type Finish = fn(&Plot, &Fields<'_>, Option<&QueryResult>, &QueryResult) -> Drawn;

pub struct Shop {
    dir: PathBuf,
    pub db: Database,
}

impl Drop for Shop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub type Sale<'a> = (Option<&'a str>, Option<&'a str>, &'a str, Option<i64>);

/// Sales with a day, a status, a total and a number of items.
pub fn shop(name: &str, sales: &[Sale<'_>]) -> Shop {
    let dir = std::env::temp_dir().join(format!("lobster-plot-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let db = Database::create(dir.join("test.lobster")).unwrap();
    let mut writer = db.write().unwrap();
    let fields = vec![
        Field::new("placed", Type::Date),
        Field::new("status", Type::String),
        Field::new("total", Type::Decimal),
        Field::new("items", Type::Int),
        Field::new("True", Type::Int),
    ];
    writer.create_collection("sales", fields).unwrap();
    for (placed, status, total, items) in sales {
        let sale = json!({"placed": placed, "status": status, "total": total, "items": items});
        writer.insert_json("sales", sale.as_object().unwrap()).unwrap();
    }
    writer.commit().unwrap();
    Shop { dir, db }
}

pub fn sales(kind: Kind) -> Plot {
    Plot::new(Source::Collection("sales".into()), kind)
}

pub fn total() -> Measure {
    Measure::Sum("total".into())
}

impl Shop {
    pub fn draw_with(&self, plot: &Plot, max_rows: usize) -> Result<Shape, InputError> {
        self.run(plot, max_rows, query, shape)
    }

    /// The plot for other people, without the numbers of small groups.
    pub fn draw_large(&self, plot: &Plot) -> Shape {
        self.run(plot, MAX_ROWS, counted_query, shape_of_large_groups).unwrap()
    }

    fn run(&self, plot: &Plot, max_rows: usize, query: Query, shape: Finish) -> Drawn {
        let snapshot = self.db.read().unwrap();
        let options = QueryOptions { max_rows, ..QueryOptions::default() };
        let run = |text: &str| snapshot.query(text, &options).unwrap();
        let fields = match &plot.source {
            Source::Collection(name) => Fields::of_collection(snapshot.catalog(), name)?,
            Source::Query(text) => Fields::of_query(snapshot.catalog(), run(text).columns),
        };
        let first = first_query(plot, &fields)?.map(|text| run(&text));
        let answer = run(&query(plot, &fields, first.as_ref())?);
        shape(plot, &fields, first.as_ref(), &answer)
    }

    pub fn draw(&self, plot: &Plot) -> Shape {
        self.draw_with(plot, MAX_ROWS).unwrap()
    }

    pub fn error(&self, plot: &Plot) -> String {
        self.draw_with(plot, MAX_ROWS).unwrap_err().message
    }
}

pub fn labels(shape: &Shape) -> Vec<&str> {
    shape.groups.iter().map(|group| group.label.as_str()).collect()
}

/// The exact numbers of a series. A gap is `-`.
pub fn numbers(shape: &Shape, series: usize) -> Vec<String> {
    let show = |value: &Option<Amount>| {
        value.map_or("-".to_owned(), |value| value.show(&shape.value_type))
    };
    shape.series[series].values.iter().map(show).collect()
}
