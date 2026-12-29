//! The page with the user agreement as a person sees it.

use super::*;
use crate::known::List;

#[test]
fn nothing_opens_before_the_person_agrees() {
    let dir = crate::test_dir::TestDir::new("app-license-page");
    let list = List::at(dir.join("databases.json"));
    for look in [Theme::Light, Theme::Dark] {
        let mut app = App::new(None);
        app.license = crate::license::ask(&list);
        let mut ui = harness(app, look);
        for size in [(900.0, 560.0), (1280.0, 820.0)] {
            ui.set_size(size.into());
            ui.run_steps(5);
            let window = Rect::from_min_size(pos2(0.0, 0.0), size.into());
            for name in ["I agree", "Quit"] {
                assert!(window.contains_rect(ui.get_by_label(name).rect()), "{name} in {size:?}");
            }
        }
        assert!(ui.query_by_label("Connect to a cloud database").is_none());
        for part in [
            "at your own risk",
            "not responsible for any damage",
            "right to sue",
            "Limitation of Liability",
        ] {
            assert!(ui.query_all_by_label_contains(part).next().is_some(), "{part}");
        }
        if let Ok(folder) = std::env::var("HONK_PICTURE") {
            picture(&mut ui, false, &Path::new(&folder).join(format!("agreement-{look:?}.png")));
        }
        if look == Theme::Dark {
            ui.get_by_label("I agree").click();
            ui.run_steps(5);
            assert!(ui.query_by_label("Connect to a cloud database").is_some());
        }
    }
    assert!(crate::license::ask(&list).is_none());
}
