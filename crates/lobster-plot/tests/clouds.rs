//! The web page of the 3D view of single records.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use lobster_core::{Value, Zone};
use lobster_plot::cloud::{Axis, COLORS, Data, Layout, Picture, query};
use lobster_plot::{cloud_embed_code, cloud_page};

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
    assert!(cloud_page(&picture, "2026-12-24".parse().unwrap()).is_none());
}

#[test]
fn the_query_reads_only_the_axes_and_the_color() {
    let text = query("sales", &axes(), Some("status"));
    assert_eq!(text, "sales | select r = id, x = placed, y = total, z = weight, c = status");
}
