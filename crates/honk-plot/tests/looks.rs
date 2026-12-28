//! What a person must see in a plot: incomplete dates, all digits of one number, and the rest in grey.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use honk_core::{Database, Field, QueryOptions, Type};
use honk_plot::{
    Bars, Bucket, Fields, Kind, MAX_ROWS, Mark, Measure, Numbers, Order, Paint, Plot, Shape,
    Source, Tip, first_query, page, picture, query, shape, svg,
};
use serde_json::json;

const SIZE: (f64, f64) = (960.0, 540.0);

/// Draws a plot of sales with a day, a status and a total. `later` is written between its queries.
fn draw(name: &str, sales: &[Sale<'_>], later: &[Sale<'_>], plot: &Plot) -> Result<Shape, String> {
    let dir = std::env::temp_dir().join(format!("honk-looks-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let db = Database::create(dir.join("test.honk")).unwrap();
    let mut writer = db.write().unwrap();
    let fields = vec![
        Field::new("placed", Type::Date),
        Field::new("status", Type::String),
        Field::new("total", Type::Decimal),
    ];
    writer.create_collection("sales", fields).unwrap();
    writer.commit().unwrap();
    let write = |sales: &[Sale<'_>]| {
        let mut writer = db.write().unwrap();
        for (placed, status, total) in sales {
            let sale = json!({ "placed": placed, "status": status, "total": total });
            writer.insert_json("sales", sale.as_object().unwrap()).unwrap();
        }
        writer.commit().unwrap();
    };
    let options = QueryOptions { max_rows: MAX_ROWS, ..QueryOptions::default() };
    let run = |text: &str| db.read().unwrap().query(text, &options).unwrap();
    write(sales);
    let snapshot = db.read().unwrap();
    let fields = Fields::of_collection(snapshot.catalog(), "sales").unwrap();
    let first = first_query(plot, &fields).unwrap().map(|text| run(&text));
    write(later);
    let answer = run(&query(plot, &fields, first.as_ref()).unwrap());
    let shape = shape(plot, &fields, first.as_ref(), &answer).map_err(|error| error.message);
    // Windows keeps the folder while the file is open.
    drop(snapshot);
    drop(db);
    std::fs::remove_dir_all(&dir).unwrap();
    shape
}

type Sale<'a> = (Option<&'a str>, &'a str, &'a str);

fn sales(kind: Kind) -> Plot {
    Plot::new(Source::Collection("sales".into()), kind)
}

fn by_month(kind: Kind) -> Plot {
    Plot { x: Some("placed".into()), bucket: Some(Bucket::Month), ..sales(kind) }
}

fn labels(shape: &Shape) -> Vec<&str> {
    shape.groups.iter().map(|group| group.label.as_str()).collect()
}

/// Two whole months, and one that ends early.
const MONTHS: [Sale<'_>; 4] = [
    (Some("2025-01-02"), "paid", "4"),
    (Some("2025-02-10"), "paid", "5"),
    (Some("2025-03-08"), "paid", "1"),
    (None, "open", "2"),
];
const NOTE: &str = "The data does not have all days of 2025-03";

#[test]
fn an_incomplete_month_is_marked_in_each_kind_and_each_file() {
    let kinds = [
        Kind::Bars(Bars::Plain),
        Kind::Line,
        Kind::Area,
        Kind::Progression,
        Kind::Pie { donut: false },
    ];
    for kind in kinds {
        let shape = draw("months", &MONTHS, &[], &by_month(kind.clone())).unwrap();
        assert!(labels(&shape).contains(&"2025-03 (a part)"), "{kind:?}: {:?}", labels(&shape));
        assert_eq!(labels(&shape).iter().filter(|label| label.contains("part")).count(), 1);
        let day = "2026-12-24".parse().unwrap();
        for file in [svg(&shape, 960, 540).unwrap(), page(&shape, day).unwrap()] {
            assert!(file.contains(NOTE), "{kind:?}");
        }
        for numbers in [Numbers::Shown, Numbers::Exact] {
            assert!(shape.table(numbers).csv().unwrap().contains("2025-03 (a part),"));
        }
    }
    // The mark belongs to the month, also when it is not the last bar.
    let sorted = Plot { order: Order::Smallest, ..by_month(Kind::Bars(Bars::Plain)) };
    let sorted = Plot { measure: Measure::Sum("total".into()), ..sorted };
    let shape = draw("sorted", &MONTHS, &[], &sorted).unwrap();
    assert_eq!(labels(&shape)[0], "2025-03 (a part)");
}

#[test]
fn a_line_to_an_incomplete_month_has_dashes() {
    let curves = |shape: &Shape| -> Vec<usize> {
        let marks = picture(shape, SIZE, false).marks.into_iter();
        marks
            .filter_map(|m| if let Mark::Curve(points, _) = m { Some(points.len()) } else { None })
            .collect()
    };
    let line = |parts| {
        let names = ["Jan", "Feb", "Mar", "Apr"].map(str::to_owned).to_vec();
        let series = vec![(None, vec![1.0, 2.0, 3.0, 1.0])];
        Shape::of_numbers(Kind::Line, "t", ("month", "n"), names, series).with_parts(parts)
    };
    assert_eq!(curves(&line([false, false])), [4]);
    let one = curves(&line([false, true]));
    assert!(one[0] == 3 && one.len() > 10 && one[1..].iter().all(|points| *points == 2));
    assert_eq!(curves(&line([true, true]))[0], 2);
    assert_eq!(labels(&line([true, false])), ["Jan (a part)", "Feb", "Mar", "Apr"]);
}

#[test]
fn dates_that_change_between_the_two_queries_are_an_error() {
    let later = [(Some("2025-04-01"), "paid", "1")];
    let error = draw("later", &MONTHS, &later, &by_month(Kind::Line)).unwrap_err();
    assert_eq!(error, "the two answers of the plot do not belong together");
    let none = draw("none", &[], &[], &by_month(Kind::Line)).unwrap();
    assert!(none.groups.is_empty());
}

#[test]
fn one_number_has_all_its_digits_below_the_short_one() {
    let list = [(None, "paid", "12345.678"), (None, "open", "1")];
    let texts = |shape: &Shape| -> Vec<String> {
        let marks = picture(shape, (240.0, 160.0), false).marks.into_iter();
        marks
            .filter_map(|m| if let Mark::Text { text, .. } = m { Some(text) } else { None })
            .collect()
    };
    let total = || "total".to_owned();
    let number =
        |measure| draw("number", &list, &[], &Plot { measure, ..sales(Kind::Number) }).unwrap();
    let highest = number(Measure::Max(total()));
    let shown = texts(&highest);
    assert_eq!((shown.len(), shown[1].as_str()), (2, "12,345.678"), "{shown:?}");
    assert_ne!(shown[0], shown[1]);
    let web = page(&highest, "2026-12-24".parse().unwrap()).unwrap();
    assert_eq!(web.matches("12,345.678").count(), 3, "the picture, its hint and the table");
    assert!(highest.table(Numbers::Shown).csv().unwrap().ends_with("12345.678\n"));
    // A short number is there one time.
    assert_eq!(texts(&number(Measure::Count)), ["2"]);

    let text = "The file contains the exact value of a single record: ";
    for measure in [Measure::Min(total()), Measure::Max(total())] {
        assert!(number(measure).warning().unwrap().starts_with(text));
    }
    for measure in [Measure::Count, Measure::Sum(total()), Measure::Avg(total())] {
        assert_eq!(number(measure).warning(), None);
    }
}

#[test]
fn the_rest_has_the_same_grey_in_each_kind() {
    let names = ["a", "b", "c", "d", "e", "f", "g", "h", "i"];
    let list: Vec<Sale<'_>> = ["2025-01-01", "2025-02-28"]
        .iter()
        .flat_map(|day| names.map(|name| (Some(*day), name, "2")))
        .collect();
    let bars = [Bars::Grouped, Bars::Stacked, Bars::Share].map(Kind::Bars);
    for kind in bars.into_iter().chain([Kind::Line, Kind::Area, Kind::Progression]) {
        let plot = Plot { split: Some("status".into()), ..by_month(kind.clone()) };
        let shape = draw("rest", &list, &[], &plot).unwrap();
        let picture = picture(&shape, SIZE, false);
        let has = |paint: Paint| {
            picture.marks.iter().any(|mark| match mark {
                Mark::Rect(_, own) | Mark::Curve(_, own) => *own == paint,
                _ => false,
            })
        };
        assert!(has(Paint::Quiet) && has(Paint::Series(6)) && !has(Paint::Series(7)), "{kind:?}");
        let Tip { values, .. } = shape.tip(&picture.spots[0]);
        assert_eq!(values[7].paint, Some(Paint::Quiet));
        assert_eq!(values[0].paint, Some(Paint::Series(0)));
    }
    let pie = Plot { x: Some("status".into()), ..sales(Kind::Pie { donut: true }) };
    let pie = draw("pie", &list, &[], &pie).unwrap();
    let marks = picture(&pie, SIZE, false).marks;
    assert!(marks.iter().any(|mark| matches!(mark, Mark::Slice(_, Paint::Quiet))));
}
