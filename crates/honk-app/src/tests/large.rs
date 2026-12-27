//! Data that would make each frame slow.

use super::*;

#[test]
fn a_long_text_and_many_collections_do_not_fill_the_window() {
    let mut shop = Shop::new("large");
    let db = shop.ui.state_mut().workspace().database().clone();
    let long = format!("start {} end", "x".repeat(50_000));
    db.change(move |w| {
        for i in 0..1000 {
            w.create_collection(&format!("many_{i}"), vec![Field::new("a", Type::String)])?;
        }
        w.insert("many_0", None, &[Value::Str(long.clone().into())])
    })
    .unwrap();
    shop.go(Action::Reload);
    let shown = |shop: &Shop| shop.ui.query_all_by_label_contains("many_").count();
    assert!((1..100).contains(&shown(&shop)), "{}", shown(&shop));

    shop.go(Action::Browse { collection: "many_0".into(), filter: String::new() });
    assert!(shop.has("start xxx") && !shop.has("xxx end"));
    shop.show("many_0", 1);
    assert!(!shop.has("xxx end"));
    shop.click("Show the complete text");
    assert!(shop.has("xxx end"));
}
