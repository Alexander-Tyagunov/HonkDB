//! The rules for what readers can see, with the two threads of a maker that runs.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::ensure;
use lobster_core::{Computed, Database, Field, Type, Value, Writer};
use lobster_plot::settings::KINDS;
use lobster_plot::{Bars, Kind, Measure, Order, Plot, Source};

use crate::test_dir::TestDir;
use crate::{
    Draft, Id, Listed, Maker, Options, Preview, Publish, Running, Settings, Shelf, State, Views,
};

/// A shop with 7 orders in Rome, 6 in Oslo, 4 in Kiel and 2 in Bonn.
struct Shop {
    db: Database,
    maker: Arc<Maker>,
    has_token: Arc<AtomicBool>,
    /// Nobody can read the tokens.
    is_broken: Arc<AtomicBool>,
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
        let is_broken = Arc::new(AtomicBool::new(false));
        let (can, broken) = (Arc::clone(&has_token), Arc::clone(&is_broken));
        let options = Options {
            memory: 64 << 20,
            can_publish: Box::new(move |name| {
                ensure!(!broken.load(Ordering::Relaxed), "the file of the tokens is damaged");
                Ok(name == "site" && can.load(Ordering::Relaxed))
            }),
            log: Box::new(|_| {}),
        };
        let shelf = Shelf::make(&dir.join("pages")).unwrap();
        let maker = Arc::new(Maker::new(db.clone(), Views::of(&path), shelf, options).unwrap());
        let running = maker.start().unwrap();
        Self { db, maker, has_token, is_broken, dir, _running: running }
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
fn an_owner_confirms_only_the_names_that_a_limit_leaves() {
    let shop = Shop::new("views-limit");
    let add_sale = |city: &str, seller: &str, count: usize| {
        let values = [city.to_owned(), seller.to_owned()];
        let add = move |writer: &mut Writer<'_>| {
            let values = values.each_ref().map(|text| Value::Str(text.as_str().into()));
            (0..count).try_for_each(|_| writer.insert("sales", None, &values).map(drop))
        };
        shop.db.change(add).unwrap();
    };
    let texts = ["city", "seller"].map(|name| Field::new(name, Type::String)).to_vec();
    shop.db
        .change(move |writer| writer.create_collection("sales", texts.clone()).map(drop))
        .unwrap();
    for i in 0..12 {
        // Two of the cities and of the sellers are small.
        let count = if i < 2 { 3 } else { 20 + i };
        add_sale(&format!("L{i:02}"), &format!("S{i:02}"), count);
    }
    let own = |split: Option<&str>, limit| {
        let source = Source::Collection("sales".into());
        let kind = Kind::Bars(if split.is_some() { Bars::Stacked } else { Bars::Plain });
        let (x, split) = (Some("city".into()), split.map(Into::into));
        let plot = Plot { x, split, order: Order::Largest, limit, ..Plot::new(source, kind) };
        Draft { collection: "sales".into(), plot: Settings::of(&plot), ..draft(Measure::Count) }
    };
    for split in [None, Some("seller")] {
        for limit in [None, Some(3), Some(5)] {
            let Preview { names, confirmed, .. } = shop.maker.preview(own(split, limit)).unwrap();
            let shown: BTreeSet<_> = names.iter().map(String::as_str).collect();
            // The name of a city is its key too.
            let permitted: BTreeSet<_> =
                confirmed.groups.iter().flatten().map(String::as_str).collect();
            assert_eq!(shown, permitted, "{split:?} {limit:?}");
        }
    }

    let id = shop.publish(&own(None, Some(5)));
    assert_eq!(shop.wait(|_| true).new_names, 0, "a limit hides the other names, they are not new");
    let page = shop.page(&id).unwrap();
    assert!(page.contains("L11") && page.contains("L08") && !page.contains("L07"), "{page}");
    // The largest city goes away. The records of L11 are the last ones.
    let last = 6 + (22..=31).sum::<u64>();
    shop.db
        .change(move |writer| {
            (last - 30..=last).try_for_each(|id| writer.delete("sales", id))?;
            // Another schema makes a new reading at once.
            writer.create_collection("other", vec![Field::new("a", Type::Int)]).map(drop)
        })
        .unwrap();
    shop.wait(|own| own.new_names == 1);
    let page = shop.page(&id).unwrap();
    assert!(page.contains("L10") && !page.contains("L11") && !page.contains("L07"), "{page}");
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
fn no_page_is_there_while_nobody_can_read_the_tokens() {
    let shop = Shop::new("views-broken");
    let id = shop.publish(&draft(Measure::Count));
    shop.is_broken.store(true, Ordering::Relaxed);
    shop.wait(|own| own.state == State::Waiting && shop.page(&own.id).is_none());
    let end = Instant::now() + Duration::from_millis(500);
    while Instant::now() < end {
        assert!(shop.page(&id).is_none(), "a reading put the page back");
        sleep(Duration::from_millis(1));
    }
    shop.is_broken.store(false, Ordering::Relaxed);
    shop.wait(|own| own.state == State::Shown);
    assert!(shop.page(&id).is_some());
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
