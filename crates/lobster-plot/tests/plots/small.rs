//! Plots for other people: no number of a group stands for fewer than five records.

use lobster_plot::{
    Bars, Bucket, GroupKind, Kind, Mark, Measure, Order, Plot, Seen, Shape, Source, live_page,
    page, picture,
};

use crate::shop::{Sale, Shop, labels, numbers, sales, shop, total};

/// `count` sales on one day, each with the total 1.
fn some(day: &'static str, status: &'static str, count: usize) -> Vec<Sale<'static>> {
    vec![(Some(day), Some(status), "1", Some(1)); count]
}

fn shop_of(name: &str, parts: &[(&'static str, &'static str, usize)]) -> Shop {
    let all: Vec<Sale<'_>> = parts.iter().flat_map(|(day, name, n)| some(day, name, *n)).collect();
    shop(name, &all)
}

const DAY: &str = "2025-01-02";

fn by_status(kind: Kind, measure: Measure) -> Plot {
    Plot { x: Some("status".into()), measure, ..sales(kind) }
}

fn by_month(kind: Kind, measure: Measure) -> Plot {
    Plot { x: Some("placed".into()), bucket: Some(Bucket::Month), measure, ..sales(kind) }
}

#[test]
fn small_groups_are_together_in_other() {
    let shop =
        shop_of("small-other", &[(DAY, "a", 9), (DAY, "b", 3), (DAY, "c", 7), (DAY, "d", 2)]);
    for (kind, measure) in [
        (Kind::Bars(Bars::Plain), Measure::Count),
        (Kind::Bars(Bars::Plain), total()),
        (Kind::Pie { donut: false }, Measure::Count),
    ] {
        let shape = shop.draw_large(&by_status(kind, measure));
        assert_eq!(numbers(&shape, 0), ["9", "7", "5"]);
        assert_eq!(shape.groups[2].kind, GroupKind::Other { groups: 2 });
        assert!(!labels(&shape).iter().any(|label| ["b", "d"].contains(label)));
    }
    // The same plot for the owner has them.
    assert_eq!(labels(&shop.draw(&by_status(Kind::Bars(Bars::Plain), Measure::Count))).len(), 4);
    // An average has no rest.
    let average =
        shop.draw_large(&by_status(Kind::Bars(Bars::Plain), Measure::Avg("total".into())));
    assert_eq!(labels(&average), ["a", "c"]);
}

#[test]
fn an_answer_has_no_more_digits_than_the_picture() {
    let list = [(Some(DAY), Some("a"), "12345.678", None); 5];
    let mut shape =
        shop("small-digits", &list).draw_large(&by_status(Kind::Bars(Bars::Plain), total()));
    assert_eq!(numbers(&shape, 0), ["61728.39"]);
    shape.keep_shown_digits();
    assert_eq!(numbers(&shape, 0), ["61700"]);
    shape.round(false);
    assert_eq!(numbers(&shape, 0), ["62000"]);
}

/// The reader knows that `other` is one group when only one name is not there.
#[test]
fn other_never_has_one_member() {
    let shop = shop_of("small-one", &[(DAY, "a", 9), (DAY, "b", 4), (DAY, "c", 7)]);
    for kind in [Kind::Bars(Bars::Plain), Kind::Pie { donut: true }] {
        let shape = shop.draw_large(&by_status(kind, Measure::Count));
        assert_eq!(numbers(&shape, 0), ["9", "11"]);
        assert_eq!(shape.groups[1].kind, GroupKind::Other { groups: 2 });
    }
    let shop = shop_of("small-all", &[(DAY, "a", 2), (DAY, "b", 1)]);
    for kind in [Kind::Bars(Bars::Plain), Kind::Pie { donut: true }] {
        assert!(shop.draw_large(&by_status(kind, Measure::Count)).groups.is_empty());
    }
}

#[test]
fn one_number_follows_the_rule_too() {
    let four = shop_of("small-four", &[(DAY, "a", 4)]);
    let five = shop_of("small-five", &[(DAY, "a", 5)]);
    for measure in [Measure::Count, total(), Measure::Max("total".into())] {
        let number = Plot { measure: measure.clone(), ..sales(Kind::Number) };
        assert_eq!(numbers(&four.draw_large(&number), 0), ["-"]);
        assert_ne!(numbers(&five.draw_large(&number), 0), ["-"]);
        let one_group = by_status(Kind::Bars(Bars::Plain), measure);
        assert!(four.draw_large(&one_group).groups.is_empty());
        assert_eq!(labels(&five.draw_large(&one_group)), ["a"]);
    }
}

/// Ten records of which one has a value: the sum is this value.
#[test]
fn a_record_without_the_value_does_not_count() {
    let mut all = vec![(Some(DAY), Some("a"), "1", None); 9];
    all.push((Some(DAY), Some("a"), "1", Some(77)));
    let shop = shop("small-values", &all);
    let sum = Plot { measure: Measure::Sum("items".into()), ..sales(Kind::Number) };
    assert_eq!(numbers(&shop.draw(&sum), 0), ["77"]);
    assert_eq!(numbers(&shop.draw_large(&sum), 0), ["-"]);
}

#[test]
fn a_small_month_is_a_gap_like_a_month_without_records() {
    let months = [("2025-01-02", 2), ("2025-02-02", 6), ("2025-03-02", 4), ("2025-05-02", 8)];
    let shop = shop_of("small-months", &months.map(|(day, count)| (day, "a", count)));
    let line = shop.draw_large(&by_month(Kind::Line, Measure::Count));
    // The first month would tell that there are records before the others.
    assert_eq!(labels(&line), ["2025-02", "2025-03", "2025-04", "2025-05 (a part)"]);
    assert_eq!(numbers(&line, 0), ["6", "-", "-", "8"]);
    // A running total with the small months in it would tell their number.
    let running = shop.draw_large(&by_month(Kind::Progression, total()));
    assert_eq!(numbers(&running, 0), ["6", "6", "6", "14"]);
}

#[test]
fn each_cell_of_a_split_plot_follows_the_rule() {
    let parts = [
        ("2025-01-02", "a", 6),
        ("2025-01-02", "b", 1),
        ("2025-02-02", "a", 5),
        ("2025-02-02", "b", 8),
    ];
    let shop = shop_of("small-cells", &parts);
    for kind in [Kind::Bars(Bars::Stacked), Kind::Bars(Bars::Grouped), Kind::Heatmap, Kind::Line] {
        let plot = Plot { split: Some("status".into()), ..by_month(kind, Measure::Count) };
        let shape = shop.draw_large(&plot);
        let of = |name: &str| {
            let is_it = |g: &lobster_plot::Group| g.label == name;
            let at =
                shape.series.iter().position(|series| series.group.as_ref().is_some_and(is_it));
            numbers(&shape, at.unwrap())
        };
        assert_eq!(
            (of("a"), of("b")),
            (vec!["6".into(), "5".into()], vec!["-".into(), "8".into()])
        );
    }
}

#[test]
fn a_histogram_does_not_tell_the_lowest_and_the_highest_record() {
    let sale = |items| (Some(DAY), Some("a"), "1", Some(items));
    let mut all = vec![sale(0), sale(1000)];
    all.extend((0..40).map(|i| sale(480 + i)));
    let shop = shop("small-steps", &all);
    let plot = Plot { x: Some("items".into()), ..sales(Kind::Histogram) };
    let (whole, large) = (shop.draw(&plot), shop.draw_large(&plot));
    assert!(large.groups.len() < whole.groups.len());
    let ends = [numbers(&large, 0).first().cloned(), numbers(&large, 0).last().cloned()];
    assert!(ends.iter().flatten().all(|end| end != "-"), "{ends:?}");
    for label in labels(&large) {
        assert!(labels(&whole).contains(&label), "{label}");
        assert!(!label.starts_with("0 to") && !label.ends_with("to 1000"), "{label}");
    }
}

#[test]
fn few_records_without_a_group_are_not_in_the_notes() {
    let with_empty = |count| {
        let mut all = some(DAY, "a", 9);
        all.extend(vec![(None, None, "1", None); count]);
        all
    };
    let (few, many) = (shop("small-few", &with_empty(4)), shop("small-many", &with_empty(5)));
    let histogram = Plot { x: Some("items".into()), ..sales(Kind::Histogram) };
    for plot in [by_month(Kind::Line, Measure::Count), histogram] {
        assert!(few.draw_large(&plot).without_x.iter().all(Option::is_none), "{plot:?}");
        assert!(many.draw_large(&plot).without_x.iter().any(Option::is_some), "{plot:?}");
    }
}

/// The owner selects a limit, and the reader must not find a small group in the number of groups.
#[test]
fn the_number_of_groups_does_not_count_hidden_ones() {
    let shop = shop_of("small-of", &[(DAY, "a", 9), (DAY, "b", 6), (DAY, "c", 1)]);
    let average = by_status(Kind::Bars(Bars::Plain), Measure::Avg("total".into()));
    let shape = shop.draw_large(&Plot { limit: Some(1), order: Order::Largest, ..average });
    assert_eq!((shape.shown, shape.of), (1, 2));
}

#[test]
fn a_plot_of_a_query_follows_the_rule_too() {
    let shop = shop_of("small-query", &[(DAY, "a", 9), (DAY, "b", 3), (DAY, "c", 2)]);
    let mut plot = by_status(Kind::Bars(Bars::Plain), Measure::Count);
    plot.source = Source::Query("sales | select status, total".into());
    assert_eq!(numbers(&shop.draw_large(&plot), 0), ["9", "5"]);
}

#[test]
fn rounded_numbers_hide_one_more_record() {
    let shapes = [101, 102].map(|count| {
        let shop = shop_of(&format!("small-round-{count}"), &[(DAY, "a", count)]);
        let mut shape = shop.draw_large(&by_status(Kind::Bars(Bars::Plain), Measure::Count));
        shape.round(true);
        numbers(&shape, 0)
    });
    assert_eq!(shapes, [["100"], ["100"]]);
}

#[test]
fn the_mark_of_an_incomplete_month_goes_away_with_its_small_group() {
    let days = [("2025-01-20", "a", 2), ("2025-02-03", "a", 6), ("2025-03-05", "a", 7)];
    let shop = shop_of("small-parts", &days);
    let plot = by_month(Kind::Bars(Bars::Plain), Measure::Count);
    assert_eq!(labels(&shop.draw(&plot)), ["2025-01 (a part)", "2025-02", "2025-03 (a part)"]);
    assert_eq!(labels(&shop.draw_large(&plot)), ["2025-02", "2025-03 (a part)"]);
}

#[test]
fn one_number_for_other_people_has_only_its_short_form() {
    let list = [(Some(DAY), Some("a"), "12345.678", None); 5];
    let shop = shop("small-number", &list);
    let mut shape = shop.draw_large(&Plot { measure: total(), ..sales(Kind::Number) });
    let texts = |shape: &Shape| {
        let marks = picture(shape, (400.0, 300.0), false).marks;
        marks.iter().filter(|mark| matches!(mark, Mark::Text { .. })).count()
    };
    assert_eq!(texts(&shape), 2);
    shape.keep_shown_digits();
    assert_eq!(texts(&shape), 1);
}

/// 18,600 next to 1,956 looks exact.
#[test]
fn each_page_says_when_its_numbers_are_rounded() {
    let day = "2026-12-26".parse().unwrap();
    let pages = |shape: &Shape| [page(shape, day), live_page(shape, "", 60)].map(Result::unwrap);
    let shape = |name: &str, each: &str| {
        let shop = shop(name, &[(Some(DAY), Some("a"), each, None); 5]);
        shop.draw_large(&by_status(Kind::Bars(Bars::Plain), total()))
    };
    // The page does not tell which long numbers are exact: 18,600 gets the sentence too.
    for (name, each, is_long) in
        [("said-1", "1999.9", false), ("said-2", "3729.2", true), ("said-3", "3720", true)]
    {
        for page in pages(&shape(name, each)) {
            assert_eq!(page.contains("Numbers from 10,000 are rounded"), is_long, "{each}: {page}");
        }
    }
    let shop = shop("said-4", &[(Some(DAY), Some("a"), "12345.6", None); 5]);
    let mut line = shop.draw_large(&Plot { x: Some("total".into()), ..sales(Kind::Line) });
    line.keep_shown_digits();
    line.round(true);
    // The amounts along the line keep three digits: 12,300.
    let both = "The numbers of records are rounded to two digits and to a multiple of 5. \
                Other numbers from 10,000 are rounded to three digits.";
    for page in pages(&line) {
        assert!(page.contains(both) && page.contains("12,300"), "{page}");
    }
}

/// The sentence must not tell anything about a number that is not there.
#[test]
fn the_sentence_depends_only_on_numbers_that_a_reader_sees() {
    let shape = |name: &str, split: Option<&str>, undated: &'static str| {
        let sales_of = |status| {
            let dated = [(Some(DAY), Some(status), "7", None); 5];
            [dated, [(None, Some(status), undated, None); 5]].concat()
        };
        let plot = Plot { split: split.map(Into::into), ..by_month(Kind::Line, total()) };
        let mut shape = shop(name, &["a", "b"].map(sales_of).concat()).draw_large(&plot);
        shape.keep_shown_digits();
        shape
    };
    let says = |shape: &Shape| {
        [Seen::Table, Seen::Picture, Seen::Blocks].map(|seen| shape.rounding(seen).is_some())
    };
    let [short, long] = [("seen-1", "10"), ("seen-2", "3729.2")]
        .map(|(name, undated)| shape(name, Some("status"), undated));
    let marks = |shape: &Shape| format!("{:?}", picture(shape, (400.0, 300.0), false).marks);
    assert_eq!(marks(&short), marks(&long));
    assert_eq!((says(&short), says(&long)), ([false; 3], [true, false, false]));
    // One series has its number in the picture.
    assert_eq!(says(&shape("seen-3", None, "3729.2")), [true, true, false]);
}
