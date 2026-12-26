//! Attacks on the pages of charts, with a real database server behind them.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use lobster_core::{Database, Field, Role, Type};
use serde_json::{Value as Json, json};
use tokio::task::{AbortHandle, JoinSet};

use super::commands::{self, Origin};
use super::definition::{Address, Charts};
use super::pages::{Pages, file_name};
use super::writer::Writer;
use crate::frames::store::Id;
use crate::token;
use crate::web::identity::SOCKET;
use crate::web::tests::dir::Dir;
use crate::web::tests::new_dir;

const READS: &str = "read orders where region != \"secret\"";
const EMPTY: &str = "This chart is not available.";
const HOUR: Duration = Duration::from_secs(3_600);

struct Shop {
    dir: Dir,
    db: Database,
    path: PathBuf,
    charts: Charts,
    writer: Arc<Writer>,
    program: AbortHandle,
    tasks: JoinSet<()>,
}

fn plot(kind: &str, x: Option<&str>, bucket: Option<&str>) -> Json {
    json!({
        "kind": "plot", "of": { "collection": "orders" }, "has_blocks": false,
        "plot": {
            "kind": kind, "x": x, "y": null, "bucket": bucket, "split": null, "measure": "count",
            "field": null, "order": "natural", "limit": null,
        },
    })
}

fn prepared(shows: &Json) -> Json {
    json!({
        "format": 1, "title": "Orders", "website": "https://shop.example", "refresh_minutes": 60,
        "is_rounded": false, "shows": shows,
    })
}

/// Waits until a page has a text, or until it has it no more.
async fn until(text: &str, is_true: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !is_true() {
        assert!(Instant::now() < end, "{text}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

impl Shop {
    async fn start() -> Self {
        let dir = new_dir();
        let path = dir.join("shop.lobster");
        let db = Database::create(&path).unwrap();
        db.change(|writer| {
            let fields = vec![Field::new("region", Type::String), Field::new("total", Type::Int)];
            writer.create_collection("orders", fields)
        })
        .unwrap();
        let mut tasks = JoinSet::new();
        let (send, ready) = tokio::sync::oneshot::channel();
        tasks.spawn(crate::serve::run_for_test(db.clone(), path.clone(), dir.join("run"), send));
        ready.await.unwrap();
        for folder in ["downloads", "pages"] {
            fs::create_dir(dir.join(folder)).unwrap();
        }
        let charts = Charts::open(&dir.join("charts")).unwrap();
        let (writer, program) = start_writer(&charts, &dir, &mut tasks);
        let shop = Self { dir, db, path, charts, writer, program, tasks };
        shop.set_role(READS);
        for (region, count) in [("north", 10), ("south", 8), ("west", 6), ("secret", 20)] {
            shop.insert(region, count);
        }
        shop
    }

    /// The writer ends and starts again, with nothing in its memory.
    fn restart(&mut self) {
        self.program.abort();
        (self.writer, self.program) = start_writer(&self.charts, &self.dir, &mut self.tasks);
    }

    fn insert(&self, region: &'static str, count: usize) {
        let add = move |writer: &mut lobster_core::Writer<'_>| {
            for total in 0..count {
                let order = json!({ "region": region, "total": total });
                writer.insert_json("orders", order.as_object().unwrap())?;
            }
            Ok(())
        };
        self.db.change(add).unwrap();
    }

    fn set_role(&self, rule: &str) {
        let roles = vec![Role { name: "viewer".into(), rule: rule.into() }];
        self.db.change(move |writer| writer.set_roles(roles.clone())).unwrap();
    }

    async fn try_add(&self, name: &str, file: &Json, answer: &'static str) -> anyhow::Result<Id> {
        let role = token::Role::Write;
        let secret = token::add(&self.path, name, role, Some("viewer"), Some(1)).unwrap();
        let token_file = self.dir.join(format!("{name}.token"));
        fs::write(&token_file, secret).unwrap();
        fs::set_permissions(&token_file, fs::Permissions::from_mode(0o600)).unwrap();
        let downloads = self.dir.join("downloads");
        fs::write(downloads.join(format!("{name}.json")), file.to_string()).unwrap();
        let from = Origin { socket: Some(self.dir.join("run")), token_file, ..Origin::default() };
        let (charts, name) = (self.charts.clone(), name.to_owned());
        // The command waits for the server, so it cannot run on the threads of this test.
        let work = move || {
            let ask = &mut |_: &str| Ok(answer.to_owned());
            commands::add(&charts, &name, Some(&downloads), from, ask)
        };
        tokio::task::spawn_blocking(work).await.unwrap()
    }

    async fn add(&self, name: &str) -> Id {
        let file = prepared(&plot("bars", Some("region"), None));
        let id = self.try_add(name, &file, "Orders").await.unwrap();
        self.has(&id, "<td>north</td>").await;
        id
    }

    async fn confirm(&self, id: &Id) {
        let (charts, id) = (self.charts.clone(), id.to_string());
        let work = move || commands::names(&charts, &id, &mut |_: &str| Ok("yes".to_owned()));
        tokio::task::spawn_blocking(work).await.unwrap().unwrap();
    }

    fn file(&self, id: &Id) -> PathBuf {
        self.dir.join("pages").join(file_name(id))
    }

    fn page(&self, id: &Id) -> String {
        fs::read_to_string(self.file(id)).unwrap_or_default()
    }

    async fn has(&self, id: &Id, text: &str) {
        until(text, || self.page(id).contains(text)).await;
    }

    /// The numbers are old now, so the writer reads again.
    async fn read_again(&self, id: &Id) {
        fs::remove_file(self.file(id)).unwrap();
        self.writer.clock.go(HOUR);
        until("there is no new page", || self.file(id).exists()).await;
    }
}

fn start_writer(charts: &Charts, dir: &Dir, tasks: &mut JoinSet<()>) -> (Arc<Writer>, AbortHandle) {
    let writer = Arc::new(Writer::new(charts.clone(), &dir.join("pages")).unwrap());
    let own = Arc::clone(&writer);
    (writer, tasks.spawn(async move { own.run().await }))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_name_goes_out_only_after_the_owner_confirmed_it() {
    let shop = Shop::start().await;
    let id = shop.add("names").await;
    let page = shop.page(&id);
    assert!(page.contains("Numbers from ") && !page.contains("secret"), "{page}");
    for hidden in ["viewer", "orders where", "names", "lob_", "lobster.sock"] {
        assert!(!page.contains(hidden), "{hidden}");
    }

    // One person with many orders, and a text that somebody wants to have on the page.
    let texts = ["ann@example.com", "<script>alert(1)</script>"];
    for text in texts {
        shop.insert(text, 50);
    }
    shop.read_again(&id).await;
    let page = shop.page(&id);
    assert!(page.contains("Other (2 groups)") && page.contains("<td>north</td>"), "{page}");
    assert!(!page.contains("ann@") && !page.contains("alert"), "{page}");

    shop.confirm(&id).await;
    shop.has(&id, "ann@example.com").await;
    let page = shop.page(&id);
    assert!(page.contains("&lt;script&gt;") && !page.contains("<script"), "{page}");
}

#[tokio::test(flavor = "multi_thread")]
async fn only_groups_of_names_and_of_time_can_be_on_a_page() {
    let shop = Shop::start().await;
    let mut query = plot("bars", Some("region"), None);
    query["of"] = json!({ "query": "orders | where total > 1" });
    let mut lowest = plot("bars", Some("region"), None);
    (lowest["plot"]["measure"], lowest["plot"]["field"]) = ("min".into(), "total".into());
    let mut points = plot("points", Some("total"), None);
    points["plot"]["y"] = "id".into();
    let records = json!({
        "kind": "records", "collection": "orders", "axes": ["total", "total", "id"],
        "color": null, "layout": "space",
    });
    let refused = [
        ("query", query),
        ("lowest", lowest),
        ("points", points),
        ("records", records),
        ("steps", plot("histogram", Some("total"), None)),
        ("line", plot("line", Some("total"), None)),
    ];
    for (name, shows) in refused {
        let error = shop.try_add(name, &prepared(&shows), "Orders").await.err().unwrap();
        assert!(error.to_string().starts_with("a chart for a page"), "{name}: {error:#}");
    }
    let bars = prepared(&plot("bars", Some("region"), None));
    let mut often = bars.clone();
    often["refresh_minutes"] = 15.into();
    assert!(shop.try_add("often", &often, "Orders").await.is_err());
    assert!(shop.try_add("yes", &bars, "yes").await.is_err(), "only the title is a yes");
    assert!(shop.charts.all().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_right_empties_the_page_at_once() {
    let shop = Shop::start().await;
    let id = shop.add("rights").await;
    shop.set_role("read orders where region != \"secret\"; write orders where total = 1");
    shop.has(&id, EMPTY).await;
    assert!(!shop.page(&id).contains("north"));
    shop.set_role(READS);
    shop.writer.clock.go(HOUR);
    shop.has(&id, "<td>north</td>").await;

    // A record that the role cannot read any more goes away before the next hour.
    shop.set_role("read orders where region != \"secret\" and region != \"north\"");
    until("the region stays", || !shop.page(&id).contains("north")).await;
    shop.has(&id, "<td>south</td>").await;
    token::remove(&shop.path, "rights").unwrap();
    shop.has(&id, EMPTY).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn silence_leaves_the_numbers_for_one_hour() {
    let mut shop = Shop::start().await;
    let id = shop.add("silence").await;
    fs::rename(shop.dir.join("run").join(SOCKET), shop.dir.join("away")).unwrap();
    shop.writer.clock.go(HOUR / 2);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(shop.page(&id).contains("<td>north</td>"));
    shop.writer.clock.go(HOUR / 2);
    shop.has(&id, EMPTY).await;

    fs::rename(shop.dir.join("away"), shop.dir.join("run").join(SOCKET)).unwrap();
    shop.writer.clock.go(HOUR);
    shop.has(&id, "<td>north</td>").await;
    // A new start does not know how old the numbers of the page are.
    fs::rename(shop.dir.join("run").join(SOCKET), shop.dir.join("away")).unwrap();
    shop.restart();
    shop.has(&id, EMPTY).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_last_day_and_a_wrong_definition_empty_the_page() {
    let shop = Shop::start().await;
    let id = shop.add("day").await;
    let path = shop.dir.join("charts").join(format!("{id}.chart"));
    let text = fs::read_to_string(&path).unwrap();
    let mut chart: Json = serde_json::from_str(&text).unwrap();
    chart["last_day"] = 1.into();
    for wrong in [chart.to_string(), "{}".to_owned()] {
        fs::write(&path, wrong).unwrap();
        shop.has(&id, EMPTY).await;
        fs::write(&path, &text).unwrap();
        shop.has(&id, "<td>north</td>").await;
    }
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    shop.has(&id, EMPTY).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_goes_away_with_its_chart_and_never_comes_back() {
    let mut shop = Shop::start().await;
    let (id, other) = (shop.add("first").await, shop.add("second").await);
    let chart = shop.charts.find(&id).unwrap().unwrap();
    let foreign = shop.dir.join("pages").join("index.html");
    fs::write(&foreign, "mine").unwrap();
    commands::remove(&shop.charts, &id.to_string()).unwrap();
    until("the page stays", || !shop.file(&id).exists()).await;
    assert!(shop.file(&other).exists() && foreign.exists());

    // A reading that started before the end cannot write its page.
    let pages = Pages::open(&shop.dir.join("pages"), shop.charts.clone()).unwrap();
    assert!(!pages.write(&id, Some(&chart), "late").unwrap());
    assert!(!pages.write(&id, None, "late").unwrap());
    assert!(!shop.file(&id).exists());

    // The writer was down when the owner removed the chart.
    shop.program.abort();
    until("the writer does not end", || shop.program.is_finished()).await;
    commands::remove(&shop.charts, &other.to_string()).unwrap();
    shop.restart();
    until("the page stays", || !shop.file(&other).exists()).await;
    assert!(foreign.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn no_old_numbers_stay_when_a_page_cannot_be_written() {
    let shop = Shop::start().await;
    let (id, other) = (shop.add("broken").await, shop.add("works").await);
    assert_eq!(fs::metadata(shop.file(&id)).unwrap().permissions().mode() & 0o777, 0o644);
    // Nothing can take the place of this folder, so each write of the page fails.
    let blocked = shop.dir.join("pages").join(format!("{id}.html.new"));
    fs::create_dir(&blocked).unwrap();
    shop.writer.clock.go(HOUR);
    token::remove(&shop.path, "broken").unwrap();
    until("the old numbers stay", || !shop.file(&id).exists()).await;
    commands::remove(&shop.charts, &other.to_string()).unwrap();
    until("the page of another chart stays", || !shop.file(&other).exists()).await;
    fs::remove_dir(&blocked).unwrap();
    shop.has(&id, EMPTY).await;

    let pages = Pages::open(&shop.dir.join("pages"), shop.charts.clone()).unwrap();
    let _lock = pages.lock().unwrap();
    assert!(pages.lock().is_err(), "two writers would delete the pages of each other");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_never_goes_to_the_place_of_a_link() {
    let shop = Shop::start().await;
    let id = shop.add("link").await;
    let target = shop.dir.join("target");
    fs::write(&target, "mine").unwrap();
    for name in [file_name(&id), format!("{id}.html.new")] {
        let path = shop.dir.join("pages").join(name);
        let _ = fs::remove_file(&path);
        symlink(&target, &path).unwrap();
        shop.writer.clock.go(HOUR);
        until("the link stays", || {
            fs::symlink_metadata(shop.file(&id)).is_ok_and(|data| data.is_file())
                && !path.is_symlink()
        })
        .await;
        assert_eq!(fs::read_to_string(&target).unwrap(), "mine");
    }

    let open = |path: PathBuf| Pages::open(&path, shop.charts.clone()).err().unwrap().to_string();
    assert!(open(shop.dir.join("charts")).contains("must not be in each other"));
    let shared = shop.dir.join("shared");
    fs::create_dir(&shared).unwrap();
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o777)).unwrap();
    assert!(open(shared).contains("other users have rights"));
}

#[test]
fn the_address_of_another_computer_needs_its_certificate() {
    let origin = |args: &[&str]| {
        use clap::Parser;
        #[derive(Parser)]
        struct Args {
            #[command(flatten)]
            from: Origin,
        }
        Args::try_parse_from([&["add", "--token-file", "t"], args].concat()).map(|args| args.from)
    };
    assert!(origin(&["--server", "10.0.0.7:7600"]).is_err());
    assert!(origin(&["--server", "db.example:7600", "--server-cert", "c"]).is_err());
    assert!(origin(&[]).is_err());
    assert!(origin(&["--server", "10.0.0.7:7600", "--server-cert", "c"]).is_ok());
    let wrong = json!({ "server": { "address": "10.0.0.7:7600" } });
    assert!(serde_json::from_value::<Address>(wrong).is_err());
}
