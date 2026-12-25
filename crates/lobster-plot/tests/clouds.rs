//! The web page of the 3D view of single records.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use lobster_core::{Column, Type, Value, Zone};
use lobster_plot::cloud::{Axis, COLORS, Data, Layout, Picture, check_columns, query};
use lobster_plot::{MAX_FILE, MAX_NAME, cloud_data, cloud_embed_code, cloud_page};

const HOSTILE: &str = "</script><img src=x onerror=alert(1)>";

fn axes() -> [Axis; 3] {
    ["placed", "total", "weight"].map(|path| Axis { path: path.into(), is_date: path == "placed" })
}

fn read(groups: &[&'static str]) -> Data {
    let row = |(i, group): (usize, &&'static str)| {
        let i = i as i64;
        vec![
            Value::Int(900_100 + i),
            Value::Date(lobster_core::Date::from_days(20_000 + i).unwrap()),
            if i == 1 { Value::Null } else { Value::Float(12_345.678) },
            Value::Int(i),
            Value::Str((*group).into()),
        ]
    };
    let rows: Vec<_> = groups.iter().enumerate().map(row).collect();
    Data::read(&rows, &axes(), Zone::UTC, |value: &Value<'_>| value.to_string())
}

fn page_of(data: &Data, layout: Layout) -> String {
    let picture = Picture::new(HOSTILE.into(), data, &axes(), (layout, Some("status"), None));
    cloud_page(&picture, "2026-12-24".parse().unwrap()).unwrap()
}

#[test]
fn a_page_has_rounded_values_one_script_and_no_id() {
    let data = read(&["paid", "open", HOSTILE, "paid"]);
    assert_eq!((data.values.len(), data.skipped), (3, 1));
    for layout in [Layout::Space, Layout::Stacks, Layout::Flat, Layout::Ring] {
        let page = page_of(&data, layout);
        assert_eq!(page.matches("<script").count(), 2, "{layout:?}");
        assert_eq!(page.matches("</script>").count(), 2, "{layout:?}");
        assert!(!page.contains("<img") && !page.contains("NaN"), "{layout:?}");
        assert!(!page.contains("9001") && !page.contains("12345"), "{layout:?}");
        let (_, block) = page.split_once("id=\"data\">").unwrap();
        let (block, _) = block.split_once("</script>").unwrap();
        let block: serde_json::Value = serde_json::from_str(block).unwrap();
        assert_eq!(block["title"], HOSTILE);
        assert_eq!(block["places"].as_array().unwrap().len(), 9);
        assert_eq!(block["walls"].as_array().unwrap().len(), 4);
        assert_eq!(
            block["note"],
            "3 records, one point each. 1 have an empty value and are not here"
        );
    }
    let picture = Picture::new(HOSTILE.into(), &data, &axes(), (Layout::Space, None, None));
    let code = cloud_embed_code(&picture);
    assert!(code.contains("sandbox=\"allow-scripts\"") && !code.contains("<img"), "{code}");
}

#[test]
fn small_groups_become_one_group_without_names() {
    let data = read(&["a", "x", "a", "b", "b", "c", "c", "first", "second"]);
    assert_eq!(data.names.len(), COLORS + 1);
    let page = page_of(&data, Layout::Stacks);
    assert!(page.contains("2 others"));
    assert!(!page.contains("\"first\",") && !page.contains("second"));
}

#[test]
fn a_view_without_records_has_no_page() {
    let picture = Picture::new("Sales".into(), &read(&[]), &axes(), (Layout::Space, None, None));
    assert!(cloud_page(&picture, "2026-12-24".parse().unwrap()).is_err());
}

#[test]
fn a_view_with_a_number_near_the_end_of_the_range_has_no_page() {
    let mut data = read(&["paid", "open", "paid"]);
    data.values[0][1] = -1e308;
    let page = |layout| {
        let picture = Picture::new("Sales".into(), &data, &axes(), (layout, None, None));
        cloud_page(&picture, "2026-12-24".parse().unwrap())
    };
    let error = page(Layout::Space).unwrap_err();
    assert!(error.message.contains("too large") && error.hint.is_some(), "{error}");
    // This layout does not have the number.
    assert!(page(Layout::Stacks).is_ok());
}

#[test]
fn the_records_of_a_frame_have_the_limit_of_an_answer() {
    let of = |count: usize, value: f64| {
        let mut data = read(&["paid"]);
        (data.values, data.groups) = (vec![[1.0, value, 2.0]; count], vec![0; count]);
        cloud_data(&Picture::new("Sales".into(), &data, &axes(), (Layout::Space, None, None)))
    };
    assert!(of(100_000, 12_345.678).unwrap().len() < MAX_FILE);
    // Each of these numbers has 301 digits.
    let error = of(30_000, 1e300).unwrap_err();
    assert!(error.message.contains("too large"), "{error}");
    assert!(of(1, 1e308).is_err());
}

#[test]
fn long_names_of_groups_are_cut_and_stay_different() {
    let long: &'static str = "'".repeat(1_000).leak();
    let other: &'static str = format!("{long}2").leak();
    let data = read(&[long, other, "pa\u{200f}id"]);
    assert!(data.names.iter().all(|name| name.chars().count() <= MAX_NAME));
    assert!(data.names[0] != data.names[1] && data.names.contains(&"paid".to_owned()));
}

#[test]
fn the_query_reads_only_the_axes_and_the_color() {
    let text = query("sales", &axes(), Some("status"));
    assert_eq!(text, "sales | select r = id, x = placed, y = total, z = weight, c = status");
}

#[test]
fn an_answer_with_another_column_is_not_for_this_view() {
    let columns = |names: &[&str]| -> Vec<Column> {
        names.iter().map(|name| Column { name: (*name).into(), ty: Type::Int }).collect()
    };
    let (plain, colored) = (["r", "x", "y", "z"], ["r", "x", "y", "z", "c"]);
    assert!(check_columns(&columns(&plain), None).is_ok());
    assert!(check_columns(&columns(&colored), Some("status")).is_ok());
    assert!(check_columns(&columns(&colored), None).is_err());
    assert!(check_columns(&columns(&plain), Some("status")).is_err());
    assert!(check_columns(&columns(&["r", "x", "y", "z", "late"]), Some("status")).is_err());
    assert!(check_columns(&columns(&["r", "y", "x", "z"]), None).is_err());
}
