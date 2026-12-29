//! `honk frames test` tells the owner why a frame shows nothing. It must not tell more than the page
//! can show, and it must change nothing.

use std::collections::BTreeMap;
use std::time::SystemTime;

use super::*;
use crate::term::is_hidden;

impl Frames {
    /// Runs the command. It waits for the server, so it cannot run on the threads of this test.
    pub(super) async fn tested(&self, id: &Id) -> anyhow::Result<String> {
        let (folder, id) = (self.folder.clone(), id.to_string());
        let work = move || commands::tested(&folder, &id).map(|lines| lines.join("\n"));
        tokio::task::spawn_blocking(work).await.unwrap()
    }

    /// The reason that the command gives, as the terminal shows it.
    async fn reason(&self, id: &Id) -> String {
        format!("{:#}", self.tested(id).await.unwrap_err())
    }

    /// Each file in the folder of the frames, with its content and the time of its last change.
    pub(super) fn files(&self) -> BTreeMap<PathBuf, (Vec<u8>, SystemTime)> {
        let entries = fs::read_dir(self.folder.path()).unwrap().map(|entry| entry.unwrap().path());
        // The socket has no content.
        entries
            .map(|path| {
                let changed = fs::symlink_metadata(&path).unwrap().modified().unwrap();
                let content = fs::read(&path).unwrap_or_default();
                (path, (content, changed))
            })
            .collect()
    }

    /// Fails when a text has a secret of this frame, or its address.
    fn check_silent(&self, frame: &Published, text: &str) {
        let token = fs::read_to_string(self.file(&frame.id, "token")).unwrap_or_default();
        let hash = crate::token::hash(&frame.key);
        for secret in [frame.key.as_str(), &hash, "lfk_", "lfp_", "lfs_", "/frame/", "localhost"] {
            assert!(!text.contains(secret), "{secret} is in: {text}");
        }
        assert!(token.is_empty() || !text.contains(token.trim()), "the token is in: {text}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_test_shows_what_the_page_shows_and_no_secret() {
    let frames = Frames::start_with(&[("north", 20), ("south", 9), ("west", 3), ("east", 1)]).await;
    let frame = frames.publish("shows", &prepared("Orders", &bars())).await;
    let shown = frames.tested(&frame.id).await.unwrap();
    assert!(shown.contains("north") && shown.contains("20"), "{shown}");
    for small in ["west", "east", HIDDEN] {
        assert!(!shown.contains(small), "{small} is in: {shown}");
    }
    frames.check_silent(&frame, &shown);
}

#[tokio::test(flavor = "multi_thread")]
async fn text_from_the_data_cannot_control_the_terminal() {
    let frames = Frames::start_with(&[("\u{1b}]0;x\u{7}\u{202e}north\nsecond", 10)]).await;
    let frame = frames.publish("terminal", &prepared("Orders", &bars())).await;
    let shown = frames.tested(&frame.id).await.unwrap();
    // The plot leaves out a sign that turns the direction of a text.
    assert!(shown.contains("\\u001b]0;x\\u0007north"), "{shown}");
    assert!(!shown.contains(|c| is_hidden(c) && c != '\n'), "{shown:?}");
    assert!(!shown.lines().any(|line| line.starts_with("second")), "{shown}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_test_changes_nothing() {
    let frames = Frames::start().await;
    let frame = frames.publish("same", &prepared("Orders", &bars())).await;
    let session = frames.open(&frame).await;
    let result = frames.data(&frame.id, &session).await.json()["result"].clone();
    assert!(result.is_u64());
    let (page, files) = (frames.page(&frame.id).await.body, frames.files());

    frames.tested(&frame.id).await.unwrap();
    assert!(frames.files() == files, "a file changed");
    assert_eq!(frames.data(&frame.id, &session).await.json()["result"], result);
    assert_eq!(frames.page(&frame.id).await.body, page);
    let asked = frames.asked();
    let paths: BTreeSet<&str> = asked.iter().map(|line| line.split_once(' ').unwrap().1).collect();
    assert_eq!(paths, BTreeSet::from(["/v1/info", "/v1/query", "/v1/schema"]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_test_refuses_what_the_page_refuses() {
    let frames = Frames::start().await;
    let frame = frames.publish("refuses", &prepared("Orders", &bars())).await;
    for rule in
        ["read orders where region != \"secret\"; write orders where total = 1", "write orders"]
    {
        frames.set_role(rule);
        frames.check_silent(&frame, &frames.reason(&frame.id).await);
    }
    frames.set_role(READS);
    frames.tested(&frame.id).await.unwrap();

    // Both the command and the page read the definition again.
    let path = frames.file(&frame.id, "frame");
    let good = fs::read_to_string(&path).unwrap();
    let with = |name: &str, value: Json| {
        let mut definition: Json = serde_json::from_str(&good).unwrap();
        definition[name] = value;
        fs::write(&path, definition.to_string()).unwrap();
    };
    let last_day = serde_json::from_str::<Json>(&good).unwrap()["last_day"].as_i64().unwrap();
    let before = frames.asked().len();
    frames.seen.lock().unwrap().clear();
    with("last_day", (last_day - 2).into());
    let reason = frames.reason(&frame.id).await;
    assert!(reason.contains("last day"), "{reason}");
    assert!(before > 0 && frames.asked().is_empty(), "an ended frame needs no query");
    for (name, value) in [("last_day", json!(last_day + 1)), ("database_role", json!("owner"))] {
        with(name, value);
        let reason = frames.reason(&frame.id).await;
        assert!(reason.contains("role or the last day"), "{name}: {reason}");
        frames.check_silent(&frame, &reason);
    }

    fs::write(&path, &good).unwrap();
    users::remove(&frames.path, "refuses").unwrap();
    until("the token stays", async || frames.tested(&frame.id).await.is_err()).await;
    frames.check_silent(&frame, &frames.reason(&frame.id).await);
}

// Windows has no such rights: there, the folder of the person is private.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_test_needs_the_private_files_of_the_owner() {
    let frames = Frames::start().await;
    let frame = frames.publish("private", &prepared("Orders", &bars())).await;
    let mode = |path: &Path, mode| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    };
    for (path, private) in [
        (frames.folder.path().to_owned(), 0o700),
        (frames.file(&frame.id, "frame"), 0o600),
        (frames.file(&frame.id, "token"), 0o600),
    ] {
        mode(&path, private | 0o044);
        frames.check_silent(&frame, &frames.reason(&frame.id).await);
        mode(&path, private);
    }
    frames.tested(&frame.id).await.unwrap();
}

#[test]
fn a_test_makes_no_folder() {
    let dir = new_dir();
    let folder = dir.join("home").join("frames");
    assert!(Folder::existing(&folder).is_err());
    assert!(!dir.join("home").exists());
}

/// The program writes a log. The commands have no code for one, so a test is not in it.
#[test]
fn a_command_writes_no_log() {
    assert!(!include_str!("../commands.rs").contains("log::"));
}
