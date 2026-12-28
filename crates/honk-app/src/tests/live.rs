//! Live views in the app: of a file on this computer, and of a database on another one.

use std::fs::{self, Permissions};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;

use super::remote::{Remote, program};
use super::*;
use crate::web_view::Programs;

impl Shop {
    /// Opens the export of a plot of the orders.
    fn publish(&mut self) {
        self.go(Action::Browse { collection: "orders".into(), filter: String::new() });
        self.ui.get_by_label("Plot").click();
        self.until("Export this chart");
        self.ui.get_by_label("Export this chart").click();
        self.until("Live view");
        self.ui.get_all_by_label("Live view").last().unwrap().click();
    }

    /// All that is on the screen, for a test that waits in vain.
    fn screen(&self) -> Vec<String> {
        let labels = self.ui.query_all_by_role(Role::Label);
        labels.filter_map(|label| label.value()).collect()
    }

    fn until(&mut self, text: &str) {
        let end = Instant::now() + Duration::from_secs(20);
        while !self.has(text) {
            assert!(Instant::now() < end, "{text}: {:?}", self.screen());
            std::thread::sleep(Duration::from_millis(5));
            self.ui.run_steps(2);
        }
        self.ui.run_steps(30);
    }

    fn press(&mut self, label: &str, next: &str) {
        self.ui.get_by_label(label).click();
        self.until(next);
    }
}

fn read(link: &str) -> String {
    let (host, name) = link.strip_prefix("http://").unwrap().split_once('/').unwrap();
    let mut stream = TcpStream::connect(host).unwrap();
    let head = format!("GET /{name} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    stream.write_all(head.as_bytes()).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    answer
}

#[test]
fn a_file_shows_a_live_view_until_its_owner_stops_it() {
    let mut shop = Shop::new("live");
    shop.ui.state_mut().programs =
        Programs { honk: program(), browser: |_| Ok(()), ..Programs::default() };
    assert!(!shop.dir.join("shop.honk.pages").exists(), "nothing starts by itself");
    shop.publish();
    shop.until("Title that readers see");
    let form = shop.ui.state_mut().workspace().share.as_mut().unwrap().view.as_mut().unwrap();
    (form.draft.is_exact, form.draft.refresh_minutes) = (true, 1);
    "Orders <now>".clone_into(&mut form.draft.title);
    shop.press("See what goes out", "Readers see these numbers");
    // Another setting needs another look.
    let form = shop.ui.state_mut().workspace().share.as_mut().unwrap().view.as_mut().unwrap();
    form.draft.days = None;
    shop.ui.run_steps(2);
    assert!(!shop.has("Readers see these numbers"));
    shop.press("See what goes out", "Readers see these numbers");
    shop.ui.get_by_label("Publish").click();
    shop.ui.run_steps(30);
    assert!(shop.has("Readers see these numbers"), "all digits each minute need a yes");
    shop.ui.get_by_label_contains("The numbers are public").click();
    shop.ui.run_steps(2);
    shop.press("Publish", "Nobody can open the links now");
    shop.settle();
    assert!(shop.has("Orders <now>") && shop.has("Every minute · numbers from "));
    assert!(!shop.has("Copy the link"));

    shop.press("Show them on this computer", "Copy the link");
    let link = {
        let mut labels = shop.ui.query_all_by_label_contains("http://127.0.0.1:");
        labels.find_map(|label| label.value().filter(|text| text.starts_with("http"))).unwrap()
    };
    let page = read(&link);
    assert!(page.starts_with("HTTP/1.1 200") && page.contains("Orders &lt;now&gt;"), "{page}");
    shop.press("Stop", "Stop this live view?");
    shop.press("Stop it", "Publish again");
    assert!(read(&link).contains("not available"));
    assert!(!shop.has("Copy the link"));
    shop.press("Stop showing them", "Nobody can open the links now");
    assert!(TcpStream::connect(link[7..].split_once('/').unwrap().0).is_err());
    shop.press("Remove", "Remove this live view?");
    shop.press("Remove it", "There are no live views yet");
}

/// A server with live views, and an app with a token for it.
fn cloud(name: &str, can_publish: bool) -> (Remote, PathBuf) {
    let folder = std::env::temp_dir().join(format!("honk-{name}-{}", std::process::id()));
    fs::create_dir(&folder).unwrap();
    fs::set_permissions(&folder, Permissions::from_mode(0o700)).unwrap();
    let address = "https://views.example.com";
    let options = ["--views", folder.to_str().unwrap(), "--views-address", address];
    let mut remote = Remote::with_options(name, &options);
    // The app does not take an admin token, so the owner permits another one.
    if can_publish {
        remote.far.finish(&["user", "publish", "db", "write"]);
    }
    remote.connect(if can_publish { "write" } else { "read" });
    (remote, folder)
}

#[test]
fn a_token_with_the_right_controls_the_live_views_of_a_server() {
    let (mut remote, folder) = cloud("app-views", true);
    let shop = &mut remote.shop;
    let pages = || fs::read_dir(&folder).unwrap().count() - 1;
    shop.publish();
    shop.until("Title that readers see");
    shop.press("See what goes out", "Readers see these numbers");
    shop.press("Publish", "Copy the link");
    shop.until("published by write");
    shop.until("numbers from ");
    assert!(shop.has("https://views.example.com/") && !shop.has("Show them on this computer"));
    assert_eq!(pages(), 1);
    shop.press("Stop", "Stop this live view?");
    shop.press("Stop it", "Publish again");
    assert_eq!(pages(), 0);
    drop(remote);
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_token_without_the_right_only_sees_the_live_views() {
    let (mut remote, folder) = cloud("app-views-read", false);
    remote.shop.press("Live views", "This token cannot publish");
    remote.shop.publish();
    remote.shop.until("This token cannot publish");
    assert!(!remote.shop.has("See what goes out"));
    drop(remote);
    fs::remove_dir_all(folder).unwrap();
}
