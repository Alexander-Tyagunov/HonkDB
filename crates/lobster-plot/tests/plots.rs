//! Plots of a small shop, from the settings to the finished numbers and files.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::collections::HashSet;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use lobster_core::{Column, Database, Field, InputError, QueryOptions, Type, Value};
use lobster_plot::{
    Area, Bars, Bucket, Fields, GroupKind, Kind, MAX_FILE, MAX_NAME, MAX_ROWS, Mark, Measure,
    Numbers, Order, Paint, Plot, Shape, Source, check, embed_code, file_name, first_query, page,
    picture, query, shape, solid_embed_code, solid_page, suggest, svg,
};
use serde_json::json;

struct Shop {
    dir: PathBuf,
    db: Database,
}

impl Drop for Shop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

type Sale<'a> = (Option<&'a str>, Option<&'a str>, &'a str, Option<i64>);

/// Sales with a day, a status, a total and a number of items.
fn shop(name: &str, sales: &[Sale<'_>]) -> Shop {
    let dir = std::env::temp_dir().join(format!("lobster-plot-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let db = Database::create(dir.join("test.lobster")).unwrap();
    let mut writer = db.write().unwrap();
    let fields = vec![
        Field::new("placed", Type::Date),
        Field::new("status", Type::String),
        Field::new("total", Type::Decimal),
        Field::new("items", Type::Int),
    ];
    writer.create_collection("sales", fields).unwrap();
    for (placed, status, total, items) in sales {
        let sale = json!({"placed": placed, "status": status, "total": total, "items": items});
        writer.insert_json("sales", sale.as_object().unwrap()).unwrap();
    }
    writer.commit().unwrap();
    Shop { dir, db }
}

fn sales(kind: Kind) -> Plot {
    Plot::new(Source::Collection("sales".into()), kind)
}

fn total() -> Measure {
    Measure::Sum("total".into())
}

impl Shop {
    fn draw_with(&self, plot: &Plot, max_rows: usize) -> Result<Shape, InputError> {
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

    fn draw(&self, plot: &Plot) -> Shape {
        self.draw_with(plot, MAX_ROWS).unwrap()
    }

    fn error(&self, plot: &Plot) -> String {
        self.draw_with(plot, MAX_ROWS).unwrap_err().message
    }
}

fn labels(shape: &Shape) -> Vec<&str> {
    shape.groups.iter().map(|group| group.label.as_str()).collect()
}

/// The exact numbers of a series. A gap is `-`.
fn numbers(shape: &Shape, series: usize) -> Vec<String> {
    let show = |value: &Option<lobster_plot::Amount>| {
        value.map_or("-".to_owned(), |value| value.show(&shape.value_type))
    };
    shape.series[series].values.iter().map(show).collect()
}

const THREE_MONTHS: [Sale<'_>; 5] = [
    (Some("2025-01-02"), Some("paid"), "0.1", Some(0)),
    (Some("2025-01-30"), Some("open"), "0.2", Some(4)),
    (Some("2025-03-01"), Some("paid"), "5", Some(5)),
    (Some("2025-03-02"), Some("paid"), "6", Some(100)),
    (None, Some("paid"), "7", None),
];

#[test]
fn dates_have_no_hidden_gaps_and_sums_are_exact() {
    let shop = shop("dates", &THREE_MONTHS);
    let by_month = |kind, measure| Plot {
        x: Some("placed".into()),
        bucket: Some(Bucket::Month),
        measure,
        ..sales(kind)
    };
    let bars = shop.draw(&by_month(Kind::Bars(Bars::Plain), total()));
    assert_eq!(labels(&bars), ["2025-01", "2025-02", "2025-03 (a part)", "Empty"]);
    assert_eq!(numbers(&bars, 0), ["0.3", "0", "11", "7"]);

    let line = shop.draw(&by_month(Kind::Line, Measure::Avg("total".into())));
    assert_eq!(numbers(&line, 0), ["0.15", "-", "5.5"]);
    assert_eq!(line.without_x[0].unwrap().show(&line.value_type), "7");

    let running = shop.draw(&by_month(Kind::Progression, total()));
    assert_eq!(numbers(&running, 0), ["0.3", "0.3", "11.3"]);

    let weeks = Plot { bucket: Some(Bucket::Week), ..by_month(Kind::Line, Measure::Count) };
    let weeks = shop.draw(&weeks);
    assert_eq!((labels(&weeks)[0], labels(&weeks)[8]), ("2025-W01 (a part)", "2025-W09"));
    assert_eq!(numbers(&weeks, 0), ["1", "0", "0", "0", "1", "0", "0", "0", "2"]);
}

/// Two days in one month, each with one record of another status, and with 1e308 as each number.
fn draw_large(shop: &Shop, plot: &Plot) -> Result<Shape, InputError> {
    let snapshot = shop.db.read().unwrap();
    let run = |text: &str| snapshot.query(text, &QueryOptions::default()).unwrap();
    let fields = Fields::of_collection(snapshot.catalog(), "sales").unwrap();
    let first = first_query(plot, &fields).unwrap().map(|text| run(&text));
    let mut answer = run(&query(plot, &fields, first.as_ref()).unwrap());
    for row in &mut answer.rows {
        *row.last_mut().unwrap() = Value::Float(1e308);
    }
    shape(plot, &fields, first.as_ref(), &answer)
}

#[test]
fn numbers_with_an_infinite_sum_are_too_large_to_draw() {
    let shop = shop(
        "large",
        &[
            (Some("2025-01-02"), Some("paid"), "1", None),
            (Some("2025-01-03"), Some("open"), "1", None),
        ],
    );
    let of = |kind, x: &str, bucket, split: Option<&str>| Plot {
        x: Some(x.into()),
        bucket,
        split: split.map(Into::into),
        measure: total(),
        ..sales(kind)
    };
    let by_month = |kind| of(kind, "placed", Some(Bucket::Month), Some("status"));
    for plot in [
        by_month(Kind::Bars(Bars::Stacked)),
        by_month(Kind::Bars(Bars::Share)),
        by_month(Kind::Area),
        of(Kind::Pie { donut: false }, "status", None, None),
        of(Kind::Progression, "placed", Some(Bucket::Day), None),
    ] {
        let error = draw_large(&shop, &plot).unwrap_err();
        assert_eq!(error.message, "the numbers are too large to draw", "{:?}", plot.kind);
    }
    // Without a sum, each number has its place.
    let shape = draw_large(&shop, &by_month(Kind::Bars(Bars::Grouped))).unwrap();
    let marks = picture(&shape, (960.0, 540.0), false).marks;
    let is_good = |area: &Area| {
        area.right > area.left && area.bottom > area.top && (0.0..=960.0).contains(&area.left)
    };
    let bars = marks.iter().filter(|mark| matches!(mark, Mark::Rect(area, _) if is_good(area)));
    // Two bars, and two colors of the names.
    assert_eq!(bars.count(), 4);
}

#[test]
fn a_range_of_dates_that_does_not_fit_is_an_error() {
    let ends = [(Some("0202-01-01"), None, "1", None), (Some("2025-01-01"), None, "1", None)];
    let shop = shop("range", &ends);
    let x = Some("placed".into());
    let plot = Plot { x, bucket: Some(Bucket::Day), ..sales(Kind::Line) };
    let error = shop.error(&plot);
    assert!(error.starts_with("from 0202-01-01 to 2025-01-01 there are "), "{error}");
}

#[test]
fn the_rest_of_a_pie_is_not_a_real_group_with_its_name() {
    let list = [("a", "10"), ("b", "9"), ("c", "8"), ("d", "7"), ("Other", "6"), ("e", "3")];
    let mut list: Vec<Sale<'_>> = list.map(|(name, n)| (None, Some(name), n, None)).to_vec();
    list.extend([(None, Some("Other (3 groups)"), "2.5", None), (None, None, "0.5", None)]);
    let shop = shop("pie", &list);
    let pie = Kind::Pie { donut: false };
    let plot = Plot { x: Some("status".into()), measure: total(), ..sales(pie) };
    let pie = shop.draw(&plot);
    assert_eq!(labels(&pie), ["a", "b", "c", "d", "Other", "Other (3 groups)"]);
    assert_eq!(pie.groups[4].kind, GroupKind::Value);
    assert_eq!(pie.groups[5].kind, GroupKind::Other { groups: 3 });
    assert_eq!(numbers(&pie, 0), ["10", "9", "8", "7", "6", "6"]);
}

#[test]
fn a_picture_has_whole_records_a_quiet_rest_and_an_honest_title() {
    let shop = shop("looks", &THREE_MONTHS);
    let texts = |shape: &Shape| -> Vec<String> {
        let marks = picture(shape, (800.0, 500.0), true).marks.into_iter();
        marks
            .filter_map(|m| if let Mark::Text { text, .. } = m { Some(text) } else { None })
            .collect()
    };
    let by_status = |kind| Plot { x: Some("status".into()), ..sales(kind) };
    let map = Plot { split: Some("items".into()), ..by_status(Kind::Heatmap) };
    for plot in [by_status(Kind::Bars(Bars::Plain)), map] {
        let texts = texts(&shop.draw(&plot));
        assert!(texts.iter().all(|text| !text.contains('.')), "{texts:?}");
    }
    let pie = Plot { x: Some("items".into()), limit: Some(3), ..sales(Kind::Pie { donut: false }) };
    let marks = picture(&shop.draw(&pie), (800.0, 500.0), true).marks;
    let quiet = marks.iter().filter(|mark| matches!(mark, Mark::Slice(_, Paint::Quiet)));
    assert_eq!(quiet.count(), 1);
    let sum = Plot {
        x: Some("placed".into()),
        bucket: Some(Bucket::Month),
        measure: total(),
        ..sales(Kind::Progression)
    };
    assert_eq!(shop.draw(&sum).title, "Running sum of total by placed");
}

#[test]
fn more_than_eight_series_have_a_rest_only_for_a_sum() {
    let names = ["a", "b", "c", "d", "e", "f", "g", "h", "i"];
    let list: Vec<Sale<'_>> =
        names.iter().map(|name| (Some("2025-01-01"), Some(*name), "2", Some(1))).collect();
    let shop = shop("series", &list);
    let plot = |measure| Plot {
        x: Some("items".into()),
        split: Some("status".into()),
        measure,
        ..sales(Kind::Bars(Bars::Grouped))
    };
    let shape = shop.draw(&plot(total()));
    assert_eq!(shape.series.len(), 8);
    assert_eq!(shape.series[7].group.as_ref().unwrap().kind, GroupKind::Other { groups: 2 });
    assert_eq!(numbers(&shape, 7), ["4"]);
    let average = plot(Measure::Avg("total".into()));
    assert_eq!(shop.error(&average), "there are 9 series, and 8 fit");
}

#[test]
fn a_wrong_or_partial_plot_is_an_error() {
    let list = [(None, Some("a"), "-1", Some(1)), (None, Some("b"), "3", Some(2))];
    let shop = shop("refuse", &list);
    let by_status = |kind| Plot { x: Some("status".into()), measure: total(), ..sales(kind) };
    let pie = by_status(Kind::Pie { donut: true });
    assert_eq!(shop.error(&pie), "a pie cannot show negative numbers");
    let average = Plot { measure: Measure::Avg("total".into()), ..pie };
    assert_eq!(shop.error(&average), "a pie needs numbers that make a total");
    let line = by_status(Kind::Line);
    assert_eq!(shop.error(&line), "a line needs a date or a number, and 'status' is text");
    let bars = by_status(Kind::Bars(Bars::Plain));
    assert_eq!(numbers(&shop.draw(&bars), 0), ["-1", "3"]);
    let cut = shop.draw_with(&bars, 1).unwrap_err().message;
    assert_eq!(cut, "there are too many groups for a complete plot");
}

#[test]
fn only_names_of_the_schema_go_into_a_query() {
    let shop = shop("names", &THREE_MONTHS);
    let snapshot = shop.db.read().unwrap();
    // A file from an earlier version can have a field with the name `True`.
    let mut columns =
        Fields::of_collection(snapshot.catalog(), "sales").unwrap().columns().to_vec();
    columns.push(Column { name: "True".into(), ty: Type::Int });
    let fields = Fields::of_query(snapshot.catalog(), columns);
    for name in ["status | take 1", "count()", "status, total", "$x", "", "status.x", "True"] {
        let plot = Plot { x: Some(name.into()), ..sales(Kind::Bars(Bars::Plain)) };
        assert!(check(&plot, &fields).is_err(), "{name}");
    }
    let source = Source::Collection("sales | take 1".into());
    assert!(check(&Plot::new(source, Kind::Number), &fields).is_err());
}

#[test]
fn a_comment_in_a_query_does_not_hide_the_plot() {
    let shop = shop("source", &THREE_MONTHS);
    let text = "sales | where total > 0.1 # not all ;\n ; # the end";
    let plot = Plot {
        x: Some("status".into()),
        ..Plot::new(Source::Query(text.into()), Kind::Bars(Bars::Plain))
    };
    let shape = shop.draw(&plot);
    assert_eq!(labels(&shape), ["open", "paid"]);
    assert_eq!(numbers(&shape, 0), ["1", "3"]);
}

#[test]
fn a_histogram_counts_each_number_one_time() {
    let shop = shop("histogram", &THREE_MONTHS);
    let shape = shop.draw(&Plot { x: Some("items".into()), ..sales(Kind::Histogram) });
    assert_eq!((labels(&shape)[0], labels(&shape)[10]), ("0 to 10", "100 to 110"));
    assert_eq!(numbers(&shape, 0), ["3", "0", "0", "0", "0", "0", "0", "0", "0", "0", "1"]);
    assert_eq!(shape.without_x[0].unwrap().to_f64(), 1.0);
}

#[test]
fn a_scatter_plot_tells_how_many_points_it_has() {
    let shop = shop("scatter", &THREE_MONTHS);
    let kind = Kind::Scatter { y: "total".into() };
    let mut shape = shop.draw(&Plot { x: Some("items".into()), limit: Some(3), ..sales(kind) });
    assert_eq!((shape.points.len(), shape.shown, shape.of), (3, 3, 4));
    assert!(svg(&shape, 600, 400).unwrap().contains("Shows 3 of 4 points"));
    // Many points have no edges, because these would cover the points below.
    let edges = |shape: &Shape| {
        let marks = picture(shape, (600.0, 400.0), false).marks;
        marks.iter().filter(|mark| matches!(mark, Mark::Dot(..))).count()
    };
    assert_eq!(edges(&shape), 3);
    shape.points = shape.points.repeat(100);
    assert_eq!(edges(&shape), 0);
}

#[test]
fn the_order_of_points_does_not_tell_the_order_of_the_records() {
    let points = [("12345", 2), ("12341", 3), ("7", 9), ("12349", 1)];
    let points = points.map(|(total, items)| (None, None, total, Some(items)));
    let shop = shop("points-order", &points);
    let kind = Kind::Scatter { y: "items".into() };
    let shape = shop.draw(&Plot { x: Some("total".into()), ..sales(kind) });
    let exact = csv(&shape, Numbers::Exact);
    let lines: Vec<&str> = exact.lines().skip(1).collect();
    assert_eq!(lines, ["7,9", "12341,3", "12345,2", "12349,1"]);
    // Rounded, the last three have the same total.
    let shown = shape.table(Numbers::Shown).rows;
    let items: Vec<f64> = shown.iter().map(|row| row[1].as_f64().unwrap()).collect();
    assert_eq!(items, [9.0, 1.0, 2.0, 3.0], "{shown:?}");
}

#[test]
fn a_file_with_values_of_single_records_has_a_warning() {
    let shop = shop("warning", &THREE_MONTHS);
    let by = |kind, x: &str, measure| Plot { x: Some(x.into()), measure, ..sales(kind) };
    let warning = |plot: &Plot| shop.draw(plot).warning();
    let points = by(Kind::Scatter { y: "total".into() }, "items", Measure::Count);
    let text = "The file contains the values of 4 single records: items, total.";
    assert_eq!(warning(&points).as_deref(), Some(text));
    let total = || "total".to_owned();
    for measure in [Measure::Min(total()), Measure::Max(total())] {
        let bars = by(Kind::Bars(Bars::Plain), "status", measure);
        assert!(warning(&bars).unwrap().contains("each number of "));
    }
    for measure in [Measure::Count, Measure::Sum(total()), Measure::Avg(total())] {
        assert_eq!(warning(&by(Kind::Bars(Bars::Plain), "status", measure)), None);
    }
}

/// A file in memory.
#[derive(Clone, Default)]
struct Memory(Arc<Mutex<Vec<u8>>>);

impl Write for Memory {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn csv(shape: &Shape, numbers: Numbers) -> String {
    let memory = Memory::default();
    shape.table(numbers).write_csv(memory.clone(), MAX_FILE).unwrap();
    let bytes = memory.0.lock().unwrap().clone();
    String::from_utf8(bytes).unwrap()
}

#[test]
fn a_text_with_the_start_of_a_formula_is_safe_and_a_number_stays_a_number() {
    let list = [(None, Some("+46 70 123"), "1", Some(-7)), (None, Some("-5"), "-2", Some(3))];
    let shop = shop("start", &list);
    let by = |x: &str| {
        let kind = Kind::Bars(Bars::Plain);
        shop.draw(&Plot { x: Some(x.into()), measure: total(), ..sales(kind) })
    };
    let texts = csv(&by("status"), Numbers::Exact);
    assert_eq!(texts, "status,Sum of total\n'+46 70 123,1\n'-5,-2\n");
    assert_eq!(csv(&by("items"), Numbers::Exact), "items,Sum of total\n-7,1\n3,-2\n");

    // Spaces and invisible signs before a sign and the wide forms of a sign change nothing.
    let starts =
        [" =1", "\u{a0}@a", "  -5", "＝1", "＋1", "－1", " ＠a", "\u{200b}=1", "\u{feff}-5"];
    let harmless = [" a", "a=1", "1-2", "'=2"];
    let names =
        starts.iter().chain(&harmless).chain(&["\tb"]).map(|name| (*name).to_owned()).collect();
    let kind = Kind::Bars(Bars::Plain);
    let values = vec![(None, vec![1.0; starts.len() + harmless.len() + 1])];
    let texts = csv(&Shape::of_numbers(kind, "t", ("x", "n"), names, values), Numbers::Shown);
    for start in starts {
        // A name does not keep these two signs, but the sign after them still counts.
        let start = start.trim_start_matches(['\u{200b}', '\u{feff}']);
        assert!(texts.contains(&format!("\n'{start},1\n")), "{start}: {texts}");
    }
    // A tab also needs quotes around the text.
    assert!(texts.contains("\n\"'\tb\",1\n"), "{texts}");
    for name in harmless {
        assert!(texts.contains(&format!("\n{name},1\n")), "{name}: {texts}");
    }
}

/// The same quotes as in an export of records.
#[test]
fn a_text_with_a_semicolon_or_a_tab_has_quotes() {
    let names = ["a;=1+1", "a\t=1+1", "-5;b", "a,\"b\"", "plain"].map(str::to_owned).to_vec();
    let values = vec![(None, vec![1.0; names.len()])];
    let shape = Shape::of_numbers(Kind::Bars(Bars::Plain), "t", ("x;y", "n;m"), names, values);
    let lines = ["\"a;=1+1\",1", "\"a\t=1+1\",1", "\"'-5;b\",1", "\"a,\"\"b\"\"\",1", "plain,1"];
    let file = format!("\"x;y\",\"n;m\"\n{}\n", lines.join("\n"));
    assert_eq!(csv(&shape, Numbers::Shown), file);
}

#[test]
fn a_file_has_no_formula_no_markup_and_only_the_digits_of_the_picture() {
    let list = [
        (None, Some("</text><script>&\"'"), "12345.678", None),
        (None, Some("=1+1"), "-2.5", None),
    ];
    let shop = shop("files", &list);
    let x = Some("status".into());
    let plot = Plot { x, measure: total(), ..sales(Kind::Bars(Bars::Plain)) };
    let shape = shop.draw(&plot);
    let name = "\"</text><script>&\"\"'\"";
    let file = |number| format!("status,Sum of total\n{name},{number}\n'=1+1,-2.5\n");
    assert_eq!(csv(&shape, Numbers::Shown), file("12300"));
    assert_eq!(csv(&shape, Numbers::Exact), file("12345.678"));
    assert!(Numbers::Exact.note().is_some());

    let picture = svg(&shape, 900, 400).unwrap();
    assert!(picture.contains("&lt;/text&gt;&lt;script&gt;&amp;&quot;&#39;"), "{picture}");
    for wrong in ["<script", "href", "foreignObject", "12345", "style"] {
        assert!(!picture.contains(wrong), "{wrong}");
    }

    let web = page(&shape, "2026-12-24".parse().unwrap()).unwrap();
    let policy = "<head>\n<meta charset=\"utf-8\">\n<meta http-equiv=\"Content-Security-Policy\" \
                  content=\"default-src 'none'; style-src 'sha256-";
    assert!(web.contains(policy), "{web}");
    assert!(web.contains("&quot;&#39;\nSum of total: 12,300</title>"), "{web}");
    assert!(web.contains("<td class=\"n\">12,300</td>") && web.contains("2026-12-24"));
    // No script, no address and no digits that the picture does not show.
    for wrong in ["<script", "href", "src=", "http:", "https:", "url(", "style=", "12345", "12,345"]
    {
        assert!(!web.contains(wrong), "{wrong}");
    }
}

#[test]
fn the_code_for_a_frame_gives_no_rights_and_stays_in_its_attribute() {
    let list = [(None, None, "1", None)];
    let mut shape = shop("frame", &list).draw(&sales(Kind::Number));
    shape.title = "\"><script>".into();
    let code = embed_code(&shape);
    assert!(code.contains("title=\"&quot;&gt;&lt;script&gt;\" sandbox=\"\""), "{code}");
}

#[test]
fn a_page_that_turns_has_rounded_numbers_and_one_script() {
    let title = "</script><script>alert(1)</script>";
    let table = |values: Vec<f64>| {
        let series =
            vec![(Some("<b>paid".to_owned()), values), (Some(String::new()), vec![2.5, 0.0])];
        let months = vec!["May".to_owned(), "June".to_owned()];
        Shape::of_numbers(Kind::Heatmap, title, ("month", "Sum of total"), months, series)
    };
    let day = "2026-12-24".parse().unwrap();
    let shape = table(vec![12_345.678, 1.0]);
    let web = solid_page(&shape, day).unwrap();
    let policy = "<head>\n<meta charset=\"utf-8\">\n<meta http-equiv=\"Content-Security-Policy\" \
                  content=\"default-src 'none'; script-src 'sha256-";
    assert!(web.contains(policy) && web.contains("2026-12-24"));
    let (_, data) = web.split_once("id=\"data\">").unwrap();
    let (data, _) = data.split_once("</script>").unwrap();
    assert!(!data.contains('<'), "{data}");
    let data: serde_json::Value = serde_json::from_str(data).unwrap();
    assert_eq!(data["title"], title);
    assert_eq!(data["names"], json!(["<b>paid", ""]));
    assert_eq!(data["values"], json!([[12_300, 1], [2.5, 0]]));
    // The block of data and the script of the page.
    assert_eq!(web.matches("<script").count(), 2);
    for wrong in ["12345", "12,345", "http:", "https:", "unsafe-inline", "src=", "<b>"] {
        assert!(!web.contains(wrong), "{wrong}");
    }
    assert!(solid_embed_code(&shape).contains("sandbox=\"allow-scripts\""));
    // A block cannot show these numbers.
    for values in [vec![-1.0, 2.0], vec![f64::NAN, 2.0], vec![1.0]] {
        assert!(solid_page(&table(values), day).is_err());
    }
    // The size of the view would be infinite.
    let error = solid_page(&table(vec![1e308, 2.0]), day).unwrap_err();
    assert!(error.message.contains("too large") && error.hint.is_some(), "{error}");
}

/// A table of the largest size, with names of 1,000 signs that differ only in their last ones.
fn largest(sign: &str) -> Shape {
    let name = |i: usize| format!("{}{i}", sign.repeat(1_000));
    let series = (0..8).map(|i| (Some(name(i)), vec![1.0; 1_200])).collect();
    let groups = (0..1_200).map(name).collect();
    Shape::of_numbers(Kind::Heatmap, name(0), (&name(1), &name(2)), groups, series)
}

#[test]
fn long_names_are_cut_and_stay_different() {
    let shape = largest("é");
    let names = labels(&shape);
    assert!(names.iter().all(|name| name.chars().count() <= MAX_NAME && name.contains('…')));
    assert_eq!(names.iter().collect::<HashSet<_>>().len(), 1_200);
    let series = shape.series.iter().map(|series| &series.group.as_ref().unwrap().label);
    assert_eq!(series.collect::<HashSet<_>>().len(), 8);
    for name in [&shape.title, &shape.x_name, &shape.value_name] {
        assert_eq!(name.chars().count(), MAX_NAME);
    }
    let table = csv(&shape, Numbers::Exact);
    assert!(table.lines().count() == 9_601 && !table.contains(&"é".repeat(MAX_NAME)));
}

#[test]
fn a_file_never_has_more_bytes_than_its_limit() {
    let day = "2026-12-24".parse().unwrap();
    for sign in ["a", "'", "<", "日"] {
        let shape = largest(sign);
        let solid = solid_page(&shape, day);
        assert!(solid.is_ok(), "each name is there one time");
        let table = shape.table(Numbers::Exact).csv();
        for file in [svg(&shape, 960, 540), page(&shape, day), solid, table] {
            match file {
                Ok(text) => assert!(text.len() <= MAX_FILE, "{sign}"),
                Err(error) => assert!(error.message.contains("too large"), "{error}"),
            }
        }
    }
    // Each apostrophe has five signs in a page.
    assert!(page(&largest("'"), day).is_err());
    let usual = (0..1_200).map(|i| format!("Customer {i}")).collect();
    let series = (0..8).map(|i| (Some(format!("Region {i}")), vec![1_234.5; 1_200])).collect();
    let names = ("customer", "Sum of total");
    let usual = Shape::of_numbers(Kind::Heatmap, "Usual", names, usual, series);
    assert!(page(&usual, day).is_ok());
}

#[test]
fn a_file_has_no_signs_that_turn_a_text() {
    let turns = ['\u{61c}', '\u{200e}', '\u{200f}', '\u{202e}', '\u{2066}'];
    let names = turns.iter().map(|sign| format!("pa{sign}id")).collect();
    let values = vec![(None, vec![1.0; turns.len()])];
    let kind = Kind::Bars(Bars::Plain);
    let shape = Shape::of_numbers(kind, "a\u{200e}b", ("x\u{200f}", "n\u{61c}"), names, values);
    assert_eq!(labels(&shape), ["paid (1)", "paid (2)", "paid (3)", "paid (4)", "paid (5)"]);
    let day = "2026-12-24".parse().unwrap();
    let files = [svg(&shape, 960, 540), page(&shape, day), shape.table(Numbers::Exact).csv()];
    for file in files {
        assert!(!file.unwrap().contains(turns));
    }
}

#[test]
fn a_file_name_has_no_path() {
    for (title, name) in [
        ("Sum of total by placed", "Sum of total by placed.svg"),
        ("../../etc/passwd\0\n", "etc passwd.svg"),
        ("NUL", "plot NUL.svg"),
        ("...", "plot.svg"),
    ] {
        assert_eq!(file_name(title, "svg"), name);
    }
}

#[test]
fn each_kind_has_a_query_that_runs_and_a_picture() {
    let full = shop("kinds", &THREE_MONTHS);
    let empty = shop("no-records", &[]);
    let of_time = |kind| Plot {
        x: Some("placed".into()),
        bucket: Some(Bucket::Quarter),
        split: Some("status".into()),
        ..sales(kind)
    };
    let of_status = |kind| Plot { x: Some("status".into()), ..sales(kind) };
    let of_items = |kind| Plot { x: Some("items".into()), ..sales(kind) };
    let plots = [
        sales(Kind::Number),
        Plot { order: Order::Largest, limit: Some(1), ..of_status(Kind::Bars(Bars::Plain)) },
        of_time(Kind::Bars(Bars::Grouped)),
        of_time(Kind::Bars(Bars::Stacked)),
        of_time(Kind::Bars(Bars::Share)),
        of_time(Kind::Line),
        of_time(Kind::Area),
        of_time(Kind::Progression),
        of_time(Kind::Heatmap),
        of_status(Kind::Pie { donut: true }),
        of_items(Kind::Line),
        of_items(Kind::Scatter { y: "total".into() }),
        of_items(Kind::Histogram),
    ];
    for plot in plots {
        for shop in [&full, &empty] {
            let shape = shop.draw(&plot);
            let picture = svg(&shape, 640, 400).unwrap();
            assert!(picture.ends_with("</svg>\n"), "{plot:?}");
            let web = page(&shape, "2026-12-24".parse().unwrap()).unwrap();
            for text in [picture, web] {
                assert!(!text.contains("NaN") && !text.contains("inf"), "{plot:?}: {text}");
            }
        }
    }
    let snapshot = full.db.read().unwrap();
    let fields = Fields::of_collection(snapshot.catalog(), "sales").unwrap();
    let first = suggest(Source::Collection("sales".into()), &fields);
    assert_eq!(first.x.as_deref(), Some("placed"));
    assert_eq!(check(&first, &fields), Ok(()));
}
