//! Keys, passes and sessions at a wrong time or a wrong place.

use super::super::clock::Moment;
use super::super::definition::{Access, Definition, KEY_START, PASS_START, SESSION_START, hash_of};
use super::super::passes::{
    MOST_PASSES, MOST_SESSIONS, PASS_TIME, Passes, SESSION_TIME, Swap, Use,
};
use super::super::prepared::Prepared;
use super::*;

fn definition() -> Definition {
    let text = prepared("Orders", &bars()).to_string();
    let access =
        Access { socket: "/tmp/none".into(), database_role: "viewer".into(), last_day: 100_000 };
    Definition::new(Prepared::read(text.as_bytes()).unwrap(), access)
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
    let new_key = Definition { key_sha256: "new".into(), ..own.clone() };
    assert_eq!(passes.swap(&id, &new_key, &pass, now).unwrap(), Swap::Refused);
    assert_eq!(passes.check(&id, &new_key, &first, now), Use::Good);

    let pass = passes.issue(&id, &own, now).unwrap().unwrap();
    let changed = Definition { version: own.version + 1, ..own.clone() };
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
    assert!(!passes.has_sessions(&id));
    assert!(passes.has_sessions(&other));
    passes.sweep(now.after(SESSION_TIME));
    assert!(passes.frames().is_empty());
}

#[test]
fn a_session_has_a_limit_for_its_requests() {
    let (passes, own, now) = (Passes::default(), definition(), Moment::now());
    let id = Id::new().unwrap();
    let session = session(&passes, &id, &own, now);
    let uses: Vec<Use> = (0..20).map(|_| passes.check(&id, &own, &session, now)).collect();
    assert!(uses.iter().any(|used| *used == Use::Good));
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
