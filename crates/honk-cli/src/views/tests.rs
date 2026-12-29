//! Attacks on the port for readers.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::fs;
#[cfg(unix)]
use std::fs::{File, Permissions};
use std::io;
#[cfg(unix)]
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::{PermissionsExt, symlink};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use honk_views::{Id, Label, Shelf};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::port::Port;
use crate::test_dir::TestDir;

const PAGE: &str = "<p>north 10</p>";
const EMPTY: &str = "This chart is not available.";

struct Stand {
    dir: TestDir,
    shelf: Shelf,
    at: std::net::SocketAddr,
    id: Id,
}

impl Stand {
    async fn open(name: &str) -> Self {
        let dir = TestDir::new(name);
        let folder = dir.join("pages");
        fs::create_dir(&folder).unwrap();
        #[cfg(unix)]
        fs::set_permissions(&folder, Permissions::from_mode(0o750)).unwrap();
        let shelf = Shelf::open(&folder).unwrap();
        let id = Id::new().unwrap();
        shelf.write(&id, &label(60), PAGE).unwrap();
        shelf.say_alive().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = listener.local_addr().unwrap();
        let port = Arc::new(Port::new(Shelf::open(&folder).unwrap(), None, 256).unwrap());
        tokio::spawn(async move { port.run(listener).await });
        Self { dir, shelf, at, id }
    }

    async fn send(&self, request: &str) -> String {
        self.try_send(request).await.unwrap()
    }

    /// An error when there is no connection.
    async fn try_send(&self, request: &str) -> io::Result<String> {
        let mut stream = TcpStream::connect(self.at).await?;
        // On macOS, the port can end the connection while a long request is still on its way.
        let _ = stream.write_all(request.as_bytes()).await;
        let mut answer = Vec::new();
        // The port can end the connection before it read all of a long request.
        let _ = stream.read_to_end(&mut answer).await;
        Ok(String::from_utf8(answer).unwrap())
    }

    async fn get(&self, path: &str) -> String {
        self.send(&get(path)).await
    }

    async fn page(&self) -> String {
        self.get(&format!("/{}", self.id)).await
    }
}

fn get(path: &str) -> String {
    format!("GET {path} HTTP/1.1\r\nHost: a\r\n\r\n")
}

/// A label for the next seconds.
fn label(seconds: i64) -> Label {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs();
    Label::new(Some("https://shop.example".into()), now.checked_add_signed(seconds).unwrap())
}

/// Without the time, which changes.
fn without_date(answer: &str) -> String {
    answer.lines().filter(|line| !line.starts_with("date:")).collect::<Vec<_>>().join("\n")
}

#[tokio::test]
async fn the_port_shows_a_page_under_its_rules_and_all_else_is_one_answer() {
    let stand = Stand::open("views-port").await;
    let answer = stand.page().await;
    assert!(answer.starts_with("HTTP/1.1 200") && answer.ends_with(PAGE), "{answer}");
    for rule in [
        "default-src 'none'",
        "form-action 'none'",
        "frame-ancestors https://shop.example;",
        "sandbox allow-scripts",
        "cache-control: no-store",
        "nosniff",
    ] {
        assert!(answer.contains(rule), "{rule}: {answer}");
    }

    let id = &stand.id;
    let missing = without_date(&stand.get(&format!("/{}", Id::new().unwrap())).await);
    assert!(missing.starts_with("HTTP/1.1 404") && missing.contains(EMPTY), "{missing}");
    fs::write(stand.dir.join("secret.view"), "secret").unwrap();
    let paths = [
        "/".to_owned(),
        "/alive".to_owned(),
        "/pages".to_owned(),
        "/v1/info".to_owned(),
        "/v1/query".to_owned(),
        "/../secret.view".to_owned(),
        "/%2e%2e/secret".to_owned(),
        format!("/{id}/"),
        format!("/{id}.view"),
        format!("/{id}?query=orders"),
        format!("//{id}"),
        format!("/{}", id.to_string().to_uppercase()),
    ];
    for path in paths {
        assert_eq!(without_date(&stand.get(&path).await), missing, "{path}");
    }
    let post = format!("POST /{id} HTTP/1.1\r\nHost: a\r\nContent-Length: 9\r\n\r\n");
    assert_eq!(without_date(&stand.send(&post).await), missing);
    let head = stand.send(&format!("HEAD /{id} HTTP/1.1\r\nHost: a\r\n\r\n")).await;
    assert!(head.starts_with("HTTP/1.1 200") && !head.contains(PAGE), "{head}");
    let long = format!("GET /{id} HTTP/1.1\r\nHost: a\r\nX: {}\r\n\r\n", "a".repeat(1 << 20));
    assert!(!stand.send(&long).await.contains(PAGE));
    assert!(
        stand.page().await.ends_with(PAGE),
        "the port goes on after a request that is too long"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_page_that_nobody_may_see_is_gone() {
    let stand = Stand::open("views-gone").await;
    let (shelf, id) = (&stand.shelf, &stand.id);
    let file = stand.dir.join(format!("pages/{id}.view"));
    let shows = async || stand.page().await.contains(PAGE);
    assert!(shows().await);

    shelf.write(id, &label(-1), PAGE).unwrap();
    assert!(!shows().await, "its time is over");
    let forged = Label::new(Some("https://a.example; script-src *".into()), label(60).until);
    shelf.write(id, &forged, PAGE).unwrap();
    assert!(!shows().await, "its website is a rule of its own");
    fs::write(&file, PAGE).unwrap();
    assert!(!shows().await, "it has no label");

    shelf.write(id, &label(60), PAGE).unwrap();
    let other = stand.dir.join("other");
    fs::rename(&file, &other).unwrap();
    symlink(&other, &file).unwrap();
    assert!(!shows().await, "it is a link");
    fs::remove_file(&file).unwrap();
    fs::rename(&other, &file).unwrap();
    assert!(shows().await);

    let alive = File::options().write(true).open(stand.dir.join("pages/alive")).unwrap();
    for hours in [-2_i64, 2] {
        let far = Duration::from_secs(hours.unsigned_abs() * 3_600);
        let now = SystemTime::now();
        alive.set_modified(if hours < 0 { now - far } else { now + far }).unwrap();
        assert!(!shows().await, "the last sign is {hours} hours away");
        assert!(!stand.get("/healthz").await.contains("ok"));
    }
    shelf.say_alive().unwrap();
    assert!(shows().await && stand.get("/healthz").await.ends_with("ok\n"));

    let mut half = File::create(stand.dir.join(format!("pages/{id}.view.new"))).unwrap();
    half.write_all(b"half").unwrap();
    shelf.sweep(|own| own != id).unwrap();
    assert!(!shows().await);
    assert_eq!(fs::read_dir(stand.dir.join("pages")).unwrap().count(), 1, "only the sign is left");
}

#[tokio::test]
async fn slow_clients_lose_their_places() {
    let stand = Stand::open("views-slow").await;
    let mut slow = Vec::new();
    for _ in 0..300 {
        let mut stream = TcpStream::connect(stand.at).await.unwrap();
        let _ = stream.write_all(b"GET /").await;
        slow.push(stream);
    }
    let end = Instant::now() + Duration::from_secs(20);
    while !stand.page().await.contains(PAGE) {
        assert!(Instant::now() < end, "the slow clients keep all places");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn all_readers_together_get_a_part_of_the_line() {
    let stand = Stand::open("views-traffic").await;
    let page = "a".repeat(200 << 10);
    stand.shelf.write(&stand.id, &label(60), &page).unwrap();
    let start = Instant::now();
    let stand = Arc::new(stand);
    let mut all = tokio::task::JoinSet::new();
    for _ in 0..12 {
        let stand = Arc::clone(&stand);
        all.spawn(async move { stand.page().await });
    }
    let answers = all.join_all().await;
    let shown = answers.iter().filter(|answer| answer.contains(&page)).count();
    let busy = answers.iter().filter(|answer| answer.starts_with("HTTP/1.1 503")).count();
    assert!(shown + busy == 12 && busy > 0, "{shown} pages and {busy} times busy");
    // 256 KiB in each second, and the first page needs no wait.
    let least = Duration::from_millis(200 * 1000 / 256) * u32::try_from(shown - 1).unwrap();
    assert!(start.elapsed() >= least, "{shown} pages in {:?}", start.elapsed());
}

/// As behind a proxy, all come from this computer.
#[tokio::test]
async fn requests_with_wrong_names_leave_places_and_traffic_for_the_readers() {
    let stand = Arc::new(Stand::open("views-missing").await);
    let start = Instant::now();
    let end = start + Duration::from_secs(3);
    let mut strangers = tokio::task::JoinSet::new();
    for _ in 0..320 {
        let stand = Arc::clone(&stand);
        strangers.spawn(async move {
            let mut count = [0; 2];
            while Instant::now() < end {
                // macOS keeps at most 128 waiting connections for a port, and refuses the others.
                let answer = stand.try_send(&get("/x")).await.unwrap_or_default();
                count[0] += usize::from(answer.starts_with("HTTP/1.1 404"));
                count[1] += usize::from(answer.starts_with("HTTP/1.1 503"));
            }
            count
        });
    }
    let mut shown = 0;
    for _ in 0..8 {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let page = stand.try_send(&get(&format!("/{}", stand.id))).await.unwrap_or_default();
        shown += usize::from(page.ends_with(PAGE));
    }
    let counts = strangers.join_all().await;
    let [missing, busy] = [0, 1].map(|i| counts.iter().map(|count| count[i]).sum::<usize>());
    assert!(shown >= 6, "{shown} of 8 pages");
    // A quarter of 256 KiB in each second, two seconds of it at the start, and one more answer.
    let bytes = (missing - 1) * honk_plot::empty_live_page(60).unwrap().len();
    let most = (start.elapsed().as_secs_f64() + 2.0) * f64::from(64 << 10);
    assert!(busy > 0 && bytes as f64 <= most, "{missing} answers, {busy} times busy");
}

#[cfg(unix)]
#[test]
fn a_folder_that_others_can_change_is_refused() {
    let dir = TestDir::new("views-folder");
    let folder = dir.join("pages");
    fs::create_dir(&folder).unwrap();
    fs::set_permissions(&folder, Permissions::from_mode(0o777)).unwrap();
    assert!(Shelf::open(&folder).is_err());
}
