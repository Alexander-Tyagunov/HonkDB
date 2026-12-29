//! Keys, passes and sessions at a wrong time or a wrong place.

use super::super::clock::Moment;
use super::super::definition::{Access, Definition, KEY_START, PASS_START, SESSION_START, hash_of};
use super::super::kept::Kept;
use super::super::passes::{
    MOST_PASSES, MOST_SESSIONS, PASS_TIME, Passes, QUIET_TIME, SESSION_TIME, Swap, Use,
};
use super::super::prepared::Prepared;
use super::super::{Command, Place, run_after};
use super::*;
use crate::web::user::check_users;

fn definition() -> Definition {
    let text = prepared("Orders", &bars()).to_string();
    let access =
        Access { socket: "/tmp/none".into(), database_role: "viewer".into(), last_day: 100_000 };
    Definition::new(Prepared::read(text.as_bytes()).unwrap(), Kept::default(), access)
}

fn session(passes: &Passes, id: &Id, definition: &Definition, now: Moment) -> String {
    let pass = passes.issue(id, definition, now).unwrap().unwrap();
    match passes.swap(id, definition, &pass, now).unwrap() {
        Swap::Session(session) => session.to_string(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_pass_works_one_time_and_for_five_minutes() {
    let (passes, own, now) = (Passes::default(), definition(), Moment::now());
    let id = Id::new().unwrap();
    let pass = passes.issue(&id, &own, now).unwrap().unwrap();
    let late = now.after(PASS_TIME);
    assert_eq!(passes.swap(&id, &own, &pass, late).unwrap(), Swap::Refused);

    let pass = passes.issue(&id, &own, now).unwrap().unwrap();
    let in_time = now.after(PASS_TIME - Duration::from_secs(1));
    assert!(matches!(passes.swap(&id, &own, &pass, in_time).unwrap(), Swap::Session(_)));
    assert_eq!(passes.swap(&id, &own, &pass, in_time).unwrap(), Swap::Refused);
}

#[test]
fn a_session_ends_after_an_hour_also_when_somebody_uses_it() {
    let (passes, own, now) = (Passes::default(), definition(), Moment::now());
    let id = Id::new().unwrap();
    let session = session(&passes, &id, &own, now);
    for minute in 1..60 {
        let then = now.after(Duration::from_secs(minute * 60));
        assert_eq!(passes.check(&id, &own, &session, then), Use::Good);
    }
    assert_eq!(passes.check(&id, &own, &session, now.after(SESSION_TIME)), Use::Refused);
    assert_eq!(passes.check(&id, &own, &session, now), Use::Refused, "it is gone");
}

#[test]
fn a_closed_page_gives_its_place_back() {
    let (passes, own, now) = (Passes::default(), definition(), Moment::now());
    let id = Id::new().unwrap();
    // Each load of the page of the website makes a new session, and nobody uses the earlier ones.
    let closed: Vec<String> =
        (0..MOST_SESSIONS).map(|_| session(&passes, &id, &own, now)).collect();
    let later = now.after(QUIET_TIME - Duration::from_secs(1));
    let pass = passes.issue(&id, &own, later).unwrap().unwrap();
    assert_eq!(passes.check(&id, &own, &closed[0], later), Use::Good, "this page is still open");
    assert_eq!(passes.swap(&id, &own, &pass, later).unwrap(), Swap::Full);

    let after = now.after(QUIET_TIME);
    assert!(matches!(passes.swap(&id, &own, &pass, after).unwrap(), Swap::Session(_)));
    assert_eq!(passes.check(&id, &own, &closed[1], after), Use::Refused);
    assert_eq!(passes.check(&id, &own, &closed[0], after), Use::Good);
    passes.sweep(after.after(QUIET_TIME));
    assert!(!passes.has_session(&closed[0]));
}

#[test]
fn a_secret_of_one_kind_or_frame_is_nothing_for_another() {
    let (passes, own, now) = (Passes::default(), definition(), Moment::now());
    let (id, other) = (Id::new().unwrap(), Id::new().unwrap());
    let good = session(&passes, &id, &own, now);
    assert_eq!(passes.check(&other, &own, &good, now), Use::Refused);
    assert_eq!(passes.check(&id, &own, &good, now), Use::Good);
    let pass = passes.issue(&id, &own, now).unwrap().unwrap();
    assert_eq!(passes.check(&id, &own, &pass, now), Use::Refused);
    assert_eq!(passes.swap(&id, &own, &good, now).unwrap(), Swap::Refused);
    assert_eq!(passes.swap(&other, &own, &pass, now).unwrap(), Swap::Refused);
    // A pass that somebody showed at a wrong place is lost.
    assert_eq!(passes.swap(&id, &own, &pass, now).unwrap(), Swap::Refused);

    let digits = "0".repeat(64);
    assert!(hash_of(KEY_START, &format!("{KEY_START}{digits}")).is_some());
    for wrong in [
        format!("{PASS_START}{digits}"),
        format!("{SESSION_START}{digits}"),
        format!("{KEY_START}{digits}0"),
        format!("{KEY_START}{}", "A".repeat(64)),
        format!(" {KEY_START}{digits}"),
        String::new(),
    ] {
        assert!(hash_of(KEY_START, &wrong).is_none(), "{wrong}");
    }
}

#[test]
fn a_new_version_ends_all_and_a_new_key_ends_only_the_passes() {
    let (passes, own, now) = (Passes::default(), definition(), Moment::now());
    let id = Id::new().unwrap();
    let first = session(&passes, &id, &own, now);
    let pass = passes.issue(&id, &own, now).unwrap().unwrap();
    let mut new_key = own.clone();
    new_key.key_sha256 = "new".into();
    assert_eq!(passes.swap(&id, &new_key, &pass, now).unwrap(), Swap::Refused);
    assert_eq!(passes.check(&id, &new_key, &first, now), Use::Good);

    let pass = passes.issue(&id, &own, now).unwrap().unwrap();
    let mut changed = own.clone();
    changed.version += 1;
    assert_eq!(passes.swap(&id, &changed, &pass, now).unwrap(), Swap::Refused);
    assert_eq!(passes.check(&id, &changed, &first, now), Use::Refused);
}

#[test]
fn one_frame_cannot_take_the_places_of_another() {
    let (passes, own, now) = (Passes::default(), definition(), Moment::now());
    let (id, other) = (Id::new().unwrap(), Id::new().unwrap());
    for _ in 0..MOST_SESSIONS {
        session(&passes, &id, &own, now);
    }
    let pass = passes.issue(&id, &own, now).unwrap().unwrap();
    assert_eq!(passes.swap(&id, &own, &pass, now).unwrap(), Swap::Full);
    for _ in 1..MOST_PASSES {
        assert!(passes.issue(&id, &own, now).unwrap().is_some());
    }
    assert!(passes.issue(&id, &own, now).unwrap().is_none());
    session(&passes, &other, &own, now);

    passes.end(&id);
    assert_eq!(passes.frames(), [other]);
    passes.sweep(now.after(SESSION_TIME));
    assert!(passes.frames().is_empty());
}

#[test]
fn a_session_has_a_limit_for_its_requests() {
    let (passes, own, now) = (Passes::default(), definition(), Moment::now());
    let id = Id::new().unwrap();
    let session = session(&passes, &id, &own, now);
    let uses: Vec<Use> = (0..20).map(|_| passes.check(&id, &own, &session, now)).collect();
    assert!(uses.contains(&Use::Good));
    assert!(matches!(uses.last(), Some(Use::Wait(_))));
}

#[tokio::test(flavor = "multi_thread")]
async fn of_many_requests_with_one_pass_only_one_gets_a_session() {
    let frames = Arc::new(Frames::start().await);
    let frame = frames.publish("one", &prepared("Orders", &bars())).await;
    let pass = frames.pass(&frame).await;
    let mut tasks = JoinSet::new();
    for _ in 0..16 {
        let (frames, id, pass) = (Arc::clone(&frames), frame.id.clone(), pass.clone());
        tasks.spawn(async move { frames.swap(&id, &pass).await.status });
    }
    let all = tasks.join_all().await;
    assert_eq!(all.iter().filter(|status| **status == 200).count(), 1, "{all:?}");
    assert!(all.iter().all(|status| [200, 403].contains(status)), "{all:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_key_works_only_from_a_server() {
    let frames = Frames::start().await;
    let frame = frames.publish("key", &prepared("Orders", &bars())).await;
    let heads = [
        "Origin: https://shop.example\r\n".to_owned(),
        "Origin: null\r\n".to_owned(),
        format!("Origin: http://{}\r\n", frames.host()),
        "Sec-Fetch-Site: cross-site\r\n".to_owned(),
        "Sec-Fetch-Site: none\r\n".to_owned(),
    ];
    for head in heads {
        let answer = frames.ask_pass(&frame.id, &frame.key, &head).await;
        assert_eq!(answer.status, 403, "{head}");
        assert!(answer.body.contains("the server of the website"), "{}", answer.body);
        assert!(answer.header("access-control-allow-origin").is_none());
    }
    let other = frames.publish("other", &prepared("Orders", &bars())).await;
    for wrong in [other.key.as_str(), "", "lfk_", &frame.key[..60]] {
        let answer = frames.ask_pass(&frame.id, wrong, "").await;
        assert_eq!(answer.status, 403);
        assert!(!answer.body.contains("lfp_"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_is_only_good_at_the_private_socket() {
    let frames = Frames::start().await;
    let frame = frames.publish("door", &prepared("Orders", &bars())).await;
    let body = json!({ "frame": frame.id.to_string() }).to_string();
    let head = format!("Authorization: Bearer {}\r\n", frame.key);
    let page = format!("Origin: http://{}\r\n{head}", frames.host());
    for head in [&head, &page] {
        let answer = frames.raw(&request("POST", "/pass", &frames.host(), head, &body)).await;
        assert_eq!(answer.status, 404);
        assert!(!answer.body.contains("lfp_"));
    }

    #[cfg(unix)]
    let path = frames.folder.path().join(SOCKET);
    #[cfg(unix)]
    assert_eq!(fs::symlink_metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    let good = frames.raw_socket(&request("POST", "/pass", SOCKET, &head, &body)).await;
    assert_eq!(good.status, 200, "{}", good.body);
    assert_eq!(good.header("cache-control"), Some("no-store"));
    for (method, path, host, status) in [
        ("POST", "/pass", frames.host(), 421),
        ("POST", "/pass?a=1", SOCKET.to_owned(), 404),
        ("GET", "/pass", SOCKET.to_owned(), 404),
        ("POST", "/data", SOCKET.to_owned(), 404),
        ("POST", "/session", SOCKET.to_owned(), 404),
        ("GET", "/frame.js", SOCKET.to_owned(), 404),
    ] {
        let answer = frames.raw_socket(&request(method, path, &host, &head, &body)).await;
        assert_eq!(answer.status, status, "{method} {path} {host}");
    }
}

#[test]
fn root_hears_it_before_the_program_opens_anything() {
    let dir = new_dir();
    let folder = dir.join("frames");
    let place = || Place { folder: Some(folder.clone()) };
    let (id, name) = (|| "1".repeat(32), || "chart".to_owned());
    let commands = [
        Command::Start { port: 7710, place: place() },
        Command::Publish { name: name(), from: Origin::default(), place: place() },
        Command::List { place: place() },
        Command::Test { id: id(), place: place() },
        Command::Change { id: id(), name: name(), from: Origin::default(), place: place() },
        Command::Stop { id: id(), place: place() },
        Command::ReplaceKey { id: id(), place: place() },
    ];
    // The real, the effective and the saved user.
    for (i, command) in commands.into_iter().enumerate() {
        let mut users = [501; 3];
        users[i % 3] = 0;
        let error = run_after(|| check_users(&users), command).unwrap_err();
        assert_eq!(error.to_string(), "Don't run this command as root. Start it as a normal user.");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    }
    run_after(|| check_users(&[501; 3]), Command::List { place: place() }).unwrap();
    assert!(folder.is_dir(), "a normal user gets to the folder");
}

#[tokio::test(flavor = "multi_thread")]
async fn only_one_program_uses_a_folder_that_others_cannot_open() {
    let frames = Frames::start().await;
    assert!(Socket::new(frames.folder.path()).await.is_err(), "a program runs already");
    #[cfg(unix)]
    {
        let open = frames.dir.join("open");
        fs::create_dir(&open).unwrap();
        fs::set_permissions(&open, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(Socket::new(&open).await.is_err(), "others can open the folder");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_key_ends_the_old_one_at_once() {
    let frames = Frames::start().await;
    let frame = frames.publish("key", &prepared("Orders", &bars())).await;
    let (session, pass) = (frames.open(&frame).await, frames.pass(&frame).await);
    let ask = &mut |_: &str| Ok("no".to_owned());
    commands::replace_key(&frames.folder, &frame.id.to_string(), ask).unwrap();
    assert_eq!(frames.ask_pass(&frame.id, &frame.key, "").await.status, 403);
    assert_eq!(frames.swap(&frame.id, &pass).await.status, 403);
    assert_eq!(frames.data(&frame.id, &session).await.status, 200, "the owner said no");

    let frame = Published { key: frames.key(&frame.id), ..frame };
    frames.open(&frame).await;
    let ask = &mut |_: &str| Ok("yes".to_owned());
    commands::replace_key(&frames.folder, &frame.id.to_string(), ask).unwrap();
    assert_eq!(frames.data(&frame.id, &session).await.status, 403);
}
