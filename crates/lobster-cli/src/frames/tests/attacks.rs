//! Requests that no page of a frame sends, and frames that stop while pages are open.

use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn a_reader_of_the_website_sees_the_numbers() {
    let frames = Frames::start().await;
    let frame = frames.publish("good", &prepared("Orders by region", &bars())).await;
    let page = frames.page(&frame.id).await;
    assert_eq!(page.status, 200);
    assert!(!page.body.contains("Orders by region"), "the page alone tells nothing");
    let policy = page.header("content-security-policy").unwrap();
    assert_eq!(
        policy,
        "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; \
         base-uri 'none'; form-action 'none'; frame-ancestors https://shop.example"
    );
    assert!(page.header("x-frame-options").is_none());
    let numbers = frames.numbers(&frame).await;
    for part in ["Orders by region", "north", "south", "west"] {
        assert!(numbers.contains(part), "{part}: {numbers}");
    }
    assert!(!numbers.contains(HIDDEN), "{numbers}");
}

#[tokio::test(flavor = "multi_thread")]
async fn each_answer_forbids_what_it_does_not_need() {
    let frames = Frames::start().await;
    let frame = frames.publish("heads", &prepared("Orders", &bars())).await;
    let session = frames.open(&frame).await;
    let get = |path: &str| request("GET", path, &frames.host(), "", "");
    let answers = [
        frames.page(&frame.id).await,
        frames.raw(&get("/frame.js")).await,
        frames.raw(&get("/frame.css")).await,
        frames.raw(&get("/nothing")).await,
        frames.data(&frame.id, &session).await,
        frames.data(&frame.id, "wrong").await,
    ];
    for answer in &answers {
        assert_eq!(answer.header("cache-control"), Some("no-store"));
        assert_eq!(answer.header("x-content-type-options"), Some("nosniff"));
        assert_eq!(answer.header("referrer-policy"), Some("no-referrer"));
        assert!(answer.header("permissions-policy").unwrap().contains("camera=()"));
        assert!(
            answer.header("content-security-policy").unwrap().starts_with("default-src 'none'")
        );
        for name in ["set-cookie", "access-control-allow-origin", "server"] {
            assert!(answer.header(name).is_none(), "{name}");
        }
    }
    for answer in &answers[1..] {
        let policy = answer.header("content-security-policy").unwrap();
        assert!(policy.ends_with("frame-ancestors 'none'"), "{policy}");
        assert_eq!(answer.header("x-frame-options"), Some("DENY"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_page_itself_can_ask() {
    let frames = Frames::start().await;
    let frame = frames.publish("origin", &prepared("Orders", &bars())).await;
    let session = frames.open(&frame).await;
    let host = frames.host();
    let body = json!({ "frame": frame.id.to_string(), "width": 600, "height": 400 }).to_string();
    let bearer = format!("Authorization: Bearer {session}\r\n");
    let good = format!("Origin: http://{host}\r\n");
    let send = async |path: &str, host: &str, head: &str| {
        frames.raw(&request("POST", path, host, &format!("{bearer}{head}"), &body)).await
    };
    assert_eq!(send("/data", &host, &good).await.status, 200);
    let port = frames.port;
    let heads = [
        String::new(),
        "Origin: null\r\n".to_owned(),
        "Origin: https://shop.example\r\n".to_owned(),
        "Origin: https://evil.example\r\n".to_owned(),
        format!("Origin: https://{host}\r\n"),
        format!("Origin: http://localhost:{port}\r\n"),
        format!("Origin: http://{host}.evil.example\r\n"),
        format!("{good}{good}"),
        format!("{good}Sec-Fetch-Site: cross-site\r\n"),
        format!("{good}Sec-Fetch-Site: same-site\r\n"),
    ];
    for head in heads {
        let answer = send("/data", &host, &head).await;
        assert_eq!(answer.status, 403, "{head}");
        assert!(!answer.body.contains("north"));
    }
    let hosts = [
        format!("127.0.0.1:{port}"),
        format!("localhost:{port}"),
        "frames.localhost".to_owned(),
        format!("FRAMES.localhost:{port}"),
        format!("frames.localhost.evil.example:{port}"),
    ];
    for host in hosts {
        assert_eq!(send("/data", &host, &good).await.status, 421, "{host}");
    }
    assert_eq!(send("/data?a=1", &host, &good).await.status, 404);
    let worker = format!("{good}Service-Worker: script\r\n");
    assert_eq!(send("/data", &host, &worker).await.status, 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pass_or_a_session_of_one_frame_is_nothing_for_another() {
    let frames = Frames::start().await;
    let one = frames.publish("one", &prepared("One", &bars())).await;
    let two = frames.publish("two", &prepared("Two", &bars())).await;
    let (session, pass) = (frames.open(&one).await, frames.pass(&one).await);
    assert_eq!(frames.data(&two.id, &session).await.status, 403);
    assert_eq!(frames.check(&two.id, &session).await.status, 403);
    assert_eq!(frames.swap(&two.id, &pass).await.status, 403);
    assert_eq!(frames.data(&one.id, &pass).await.status, 403);
    assert_eq!(frames.data(&one.id, &one.key).await.status, 403);
    assert_eq!(frames.data(&one.id, &session).await.status, 200);
}

/// Sends one request again and again until the server is busy.
async fn use_up(what: &str, mut send: impl AsyncFnMut() -> Answer) {
    for _ in 0..5_000 {
        if send().await.status == 503 {
            return;
        }
    }
    panic!("{what} has no limit");
}

#[tokio::test(flavor = "multi_thread")]
async fn many_requests_of_one_kind_do_not_stop_the_others() {
    let frames = Frames::start().await;
    let frame = frames.publish("limits", &prepared("Orders", &bars())).await;
    let session = frames.open(&frame).await;
    let pass = frames.pass(&frame).await;

    use_up("a wrong session", async || frames.data(&frame.id, "wrong").await).await;
    assert_eq!(frames.data(&frame.id, &session).await.status, 200);
    use_up("the page", async || frames.page(&frame.id).await).await;
    assert_eq!(frames.data(&frame.id, &session).await.status, 200);
    use_up("a wrong key", async || frames.ask_pass(&frame.id, "wrong", "").await).await;
    // The other limits are used up, or were a moment ago.
    assert_eq!(frames.swap(&frame.id, &pass).await.status, 200);
    use_up("a wrong pass", async || frames.swap(&frame.id, "wrong").await).await;
    assert_eq!(frames.data(&frame.id, &session).await.status, 200);
    assert_eq!(frames.check(&frame.id, &session).await.status, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_ends_open_pages_and_leaves_no_file() {
    let frames = Frames::start().await;
    let frame = frames.publish("stop", &prepared("Orders", &bars())).await;
    let (session, pass) = (frames.open(&frame).await, frames.pass(&frame).await);
    assert_eq!(frames.data(&frame.id, &session).await.status, 200);
    commands::stop(&frames.folder, &frame.id.to_string()).unwrap();
    for answer in [
        frames.data(&frame.id, &session).await,
        frames.check(&frame.id, &session).await,
        frames.swap(&frame.id, &pass).await,
        frames.ask_pass(&frame.id, &frame.key, "").await,
    ] {
        assert_eq!(answer.status, 403);
        assert_eq!(answer.json()["error"]["message"], "This chart is not available.");
    }
    let left = fs::read_dir(frames.dir.join("frames")).unwrap();
    let left = left.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let left: Vec<String> = left.filter(|name| name.contains(&frame.id.to_string())).collect();
    assert!(left.is_empty(), "{left:?}");

    // Nobody can learn that there was a frame.
    let (stopped, unknown) = (frames.page(&frame.id).await, frames.page(&Id::new().unwrap()).await);
    assert_eq!(stopped.status, 404);
    assert_eq!((stopped.status, stopped.body), (unknown.status, unknown.body));
    let names = |answer: &Answer| answer.headers.keys().cloned().collect::<BTreeSet<_>>();
    let (stopped, unknown) = (frames.page(&frame.id).await, frames.page(&Id::new().unwrap()).await);
    assert_eq!(names(&stopped), names(&unknown));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_works_without_the_program_and_after_a_restart() {
    let mut frames = Frames::start().await;
    let kept = frames.publish("kept", &prepared("Orders", &bars())).await;
    let frame = frames.publish("stop", &prepared("Orders", &bars())).await;
    let session = frames.open(&kept).await;
    frames.folder.stop(&frame.id).unwrap();
    frames.restart().await;
    assert_eq!(frames.page(&frame.id).await.status, 404);
    assert_eq!(frames.ask_pass(&frame.id, &frame.key, "").await.status, 403);
    // Sessions are only in the memory.
    assert_eq!(frames.data(&kept.id, &session).await.status, 403);
    frames.numbers(&kept).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_ends_all_pages_of_the_earlier_version() {
    let frames = Frames::start().await;
    let frame = frames.publish("old", &prepared("Orders", &bars())).await;
    let (session, pass) = (frames.open(&frame).await, frames.pass(&frame).await);
    assert_eq!(frames.data(&frame.id, &session).await.status, 200);
    frames.write("new", &prepared("Another title", &plot("number", None)));
    let (folder, id) = (frames.folder.clone(), frame.id.to_string());
    let downloads = frames.dir.join("downloads");
    let work = move || {
        let ask = &mut |_: &str| Ok("yes".to_owned());
        commands::change(&folder, &id, "new", Some(&downloads), Origin::default(), ask)
    };
    tokio::task::spawn_blocking(work).await.unwrap().unwrap();
    assert_eq!(frames.data(&frame.id, &session).await.status, 403);
    assert_eq!(frames.swap(&frame.id, &pass).await.status, 403);
    // The key stays.
    let numbers = frames.numbers(&frame).await;
    assert!(numbers.contains("Another title") && !numbers.contains("north"), "{numbers}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_definition_that_nobody_can_trust_shows_nothing() {
    let frames = Frames::start().await;
    let frame = frames.publish("link", &prepared("Orders", &bars())).await;
    let path = frames.file(&frame.id, "frame");
    let text = fs::read_to_string(&path).unwrap();
    let is_shown = async || {
        let session = frames.ask_pass(&frame.id, &frame.key, "").await.status == 200;
        assert_eq!(session, frames.page(&frame.id).await.status == 200);
        session
    };
    let session = frames.open(&frame).await;
    assert_eq!(frames.data(&frame.id, &session).await.status, 200);

    let moved = frames.dir.join("moved");
    fs::rename(&path, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &path).unwrap();
    assert!(!is_shown().await, "a link");
    assert_eq!(frames.data(&frame.id, &session).await.status, 403);
    fs::remove_file(&path).unwrap();
    fs::rename(&moved, &path).unwrap();
    assert!(is_shown().await);
    assert_eq!(frames.data(&frame.id, &session).await.status, 403, "the session ended");

    let set = |path: &Path, mode| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    };
    set(&path, 0o644);
    assert!(!is_shown().await, "others can read it");
    set(&path, 0o600);
    let folder = frames.dir.join("frames");
    set(&folder, 0o755);
    assert!(!is_shown().await, "others can open the folder");
    set(&folder, 0o700);
    for wrong in [
        String::new(),
        text[..text.len() / 2].to_owned(),
        text.replace(WEBSITE, "https://shop.example; script-src *"),
        text.replacen('{', "{\"new\":1,", 1),
    ] {
        fs::write(&path, &wrong).unwrap();
        assert!(!is_shown().await, "{wrong}");
    }
    fs::write(&path, &text).unwrap();
    assert!(is_shown().await);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_frame_after_its_last_day_is_like_an_unknown_one() {
    let frames = Frames::start().await;
    let frame = frames.publish("day", &prepared("Orders", &bars())).await;
    let session = frames.open(&frame).await;
    let path = frames.file(&frame.id, "frame");
    let mut text: Json = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    text["last_day"] = (lobster_core::Date::today().days() - 1).into();
    fs::write(&path, text.to_string()).unwrap();
    assert_eq!(frames.page(&frame.id).await.status, 404);
    assert_eq!(frames.data(&frame.id, &session).await.status, 403);
    assert_eq!(frames.ask_pass(&frame.id, &frame.key, "").await.status, 403);
}
