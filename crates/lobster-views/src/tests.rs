//! The rules for what readers can see, with the two threads of a maker that runs.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};

use lobster_core::{Computed, Database, Field, Type, Value};
use lobster_plot::settings::KINDS;
use lobster_plot::{Bars, Kind, Measure, Plot, Source};

use crate::test_dir::TestDir;
use crate::{
    Draft, Id, Listed, Maker, Options, Preview, Publish, Running, Settings, Shelf, State, Views,
};

/// A shop with 7 orders in Rome, 6 in Oslo, 4 in Kiel and 2 in Bonn.
struct Shop {
    db: Database,
    maker: Arc<Maker>,
    has_token: Arc<AtomicBool>,
    dir: TestDir,
    _running: Running,
}

fn add(db: &Database, city: &str, count: usize) {
    let city = city.to_owned();
    db.change(move |writer| {
        for _ in 0..count {
            writer.insert(
                "orders",
                None,
                &[Value::Str(city.as_str().into()), Value::Int(1_234)],
            )?;
        }
        Ok(())
    })
    .unwrap();
}

impl Shop {
    fn new(name: &str) -> Self {
        let dir = TestDir::new(name);
        let path = dir.join("shop.lobster");
        let db = Database::create(&path).unwrap();
        db.change(|writer| {
            let fields = vec![Field::new("city", Type::String), Field::new("total", Type::Int)];
            writer.create_collection("orders", fields)?;
            let twice = Computed { name: "twice".into(), expression: "total * 2".into() };
            writer.set_computed("orders", vec![twice])
        })
        .unwrap();
        for (city, count) in [("Rome", 7), ("Oslo", 6), ("Bonn", 2), ("Kiel", 4)] {
            add(&db, city, count);
        }
        let has_token = Arc::new(AtomicBool::new(true));
        let can = Arc::clone(&has_token);
        let options = Options {
            memory: 64 << 20,
            can_publish: Box::new(move |name| Ok(name == "site" && can.load(Ordering::Relaxed))),
            log: Box::new(|_| {}),
        };
        let shelf = Shelf::make(&dir.join("pages")).unwrap();
        let maker = Arc::new(Maker::new(db.clone(), Views::of(&path), shelf, options).unwrap());
        let running = maker.start().unwrap();
        Self { db, maker, has_token, dir, _running: running }
    }

    fn publish(&self, draft: &Draft) -> Id {
        let Preview { confirmed, .. } = self.maker.preview(draft.clone()).unwrap();
        let publish = Publish { id: None, draft: draft.clone(), confirmed, is_public: false };
        let id = self.maker.publish(publish, Some("site".into())).unwrap();
        self.wait(|own| own.state == State::Shown);
        id
    }

    /// The page as the port reads it.
    fn page(&self, id: &Id) -> Option<String> {
        let shelf = Shelf::open(&self.dir.join("pages")).unwrap();
        shelf.read(id).ok().map(|(_, page)| String::from_utf8(page).unwrap())
    }

    /// Waits until the only view has reached a state.
    fn wait(&self, is_good: impl Fn(&Listed) -> bool) -> Listed {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let own = self.maker.list().unwrap().remove(0);
            if is_good(&own) {
                return own;
            }
            assert!(Instant::now() < end, "{own:?}");
            sleep(Duration::from_millis(10));
        }
    }
}

fn draft(measure: Measure) -> Draft {
    let source = Source::Collection("orders".into());
    let plot =
        Plot { x: Some("city".into()), measure, ..Plot::new(source, Kind::Bars(Bars::Plain)) };
    Draft {
        title: "Orders <by> city".into(),
        collection: "orders".into(),
        plot: Settings::of(&plot),
        website: Some("https://Shop.example".into()),
        refresh_minutes: 60,
        is_exact: false,
        days: Some(1),
    }
}

#[test]
fn a_page_has_only_large_groups_with_names_that_the_owner_saw() {
    let shop = Shop::new("views-names");
    let preview = shop.maker.preview(draft(Measure::Count)).unwrap();
    assert_eq!(preview.names, ["Oslo", "Rome"]);
    assert!(!format!("{preview:?}").contains("Bonn"));
    let id = shop.publish(&draft(Measure::Count));
    let page = shop.page(&id).unwrap();
    assert!(page.contains("Orders &lt;by&gt; city") && page.contains("Rome"), "{page}");

    // Somebody who can add records cannot put a text on the page.
    add(&shop.db, "Buy at evil.example", 9);
    // Another schema makes a new reading at once.
    shop.db
        .change(|writer| {
            writer.create_collection("other", vec![Field::new("a", Type::Int)]).map(drop)
        })
        .unwrap();
    shop.wait(|own| own.new_names == 1);
    let page = shop.page(&id).unwrap();
    assert!(page.contains("Rome") && !page.contains("evil"), "{page}");

    // The owner looks at the new name and permits it. The address stays the same.
    let Preview { confirmed, .. } = shop.maker.preview(draft(Measure::Count)).unwrap();
    let draft = draft(Measure::Count);
    let publish = Publish { id: Some(id.clone()), draft, confirmed, is_public: false };
    assert_eq!(shop.maker.publish(publish, None).unwrap(), id);
    shop.wait(|own| own.state == State::Shown);
    assert!(shop.page(&id).unwrap().contains("evil"));
}

#[test]
fn a_page_is_gone_as_soon_as_its_owner_stops_it() {
    let shop = Shop::new("views-stop");
    let id = shop.publish(&draft(Measure::Count));
    shop.maker.stop(&id).unwrap();
    assert!(shop.page(&id).is_none());
    assert_eq!(shop.wait(|_| true).state, State::Stopped);
    // No reading that was on its way brings it back.
    sleep(Duration::from_millis(100));
    assert!(shop.page(&id).is_none());
    shop.maker.remove(&id).unwrap();
    assert!(shop.maker.list().unwrap().is_empty());
    let Preview { confirmed, .. } = shop.maker.preview(draft(Measure::Count)).unwrap();
    let publish =
        Publish { id: Some(id), draft: draft(Measure::Count), confirmed, is_public: false };
    assert!(shop.maker.publish(publish, None).is_err(), "a removed view does not come back");
}

#[test]
fn a_view_ends_with_its_token() {
    let shop = Shop::new("views-token");
    let id = shop.publish(&draft(Measure::Count));
    shop.has_token.store(false, Ordering::Relaxed);
    let own = shop.wait(|own| own.state == State::Stopped);
    assert!(own.message.unwrap().contains("token"));
    shop.has_token.store(true, Ordering::Relaxed);
    sleep(Duration::from_millis(100));
    assert!(shop.page(&id).is_none(), "another token with this name does not bring it back");
}

#[test]
fn a_page_is_empty_when_its_formula_is_another_one() {
    let shop = Shop::new("views-formula");
    let id = shop.publish(&draft(Measure::Sum("twice".into())));
    shop.db
        .change(|writer| {
            let twice = Computed { name: "twice".into(), expression: "total * 3".into() };
            writer.set_computed("orders", vec![twice])
        })
        .unwrap();
    shop.wait(|own| own.state == State::Failed);
    assert!(shop.page(&id).is_none());
}

#[test]
fn short_times_need_two_digits_or_a_second_yes() {
    let shop = Shop::new("views-digits");
    let mut own = Draft { refresh_minutes: 1, ..draft(Measure::Sum("total".into())) };
    let rounded = shop.maker.preview(own.clone()).unwrap();
    assert!(rounded.warning.is_none());
    // The orders in Rome are 7 times 1234.
    assert_eq!(rounded.rows[1], ["Rome", "8600"]);
    own.is_exact = true;
    let exact = shop.maker.preview(own.clone()).unwrap();
    assert!(exact.warning.is_some());
    let mut publish =
        Publish { id: None, draft: own, confirmed: exact.confirmed, is_public: false };
    assert!(shop.maker.publish(publish.clone(), None).is_err());
    publish.is_public = true;
    shop.maker.publish(publish, None).unwrap();
}

#[test]
fn a_view_has_no_single_records_and_no_other_times() {
    let shop = Shop::new("views-refused");
    let good = draft(Measure::Count);
    let points = KINDS.iter().find(|(name, _)| *name == "histogram").unwrap().1.clone();
    let source = Source::Collection("orders".into());
    let points = Plot { x: Some("total".into()), ..Plot::new(source, points) };
    for wrong in [
        draft(Measure::Max("total".into())),
        Draft { plot: Settings::of(&points), ..good.clone() },
        Draft { refresh_minutes: 0, ..good.clone() },
        Draft { days: Some(0), ..good.clone() },
        Draft { title: " ".into(), ..good.clone() },
        Draft { title: "a\u{202e}b".into(), ..good.clone() },
        Draft { website: Some("https://a.example; script-src *".into()), ..good.clone() },
        Draft { collection: "customers".into(), ..good },
    ] {
        assert!(shop.maker.preview(wrong.clone()).is_err(), "{wrong:?}");
    }
}
