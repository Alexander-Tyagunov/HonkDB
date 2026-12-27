//! The notes of people and agents, which no frame can show.

use lobster_core::NewNote;

use super::*;

const NOTE: &str = "never on a website";

fn write_note(db: &Database) {
    db.change(|writer| {
        let note = NewNote { topic: "rule".into(), text: NOTE.into(), ..NewNote::default() };
        writer.remember(&note, true).map(drop)
    })
    .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_frame_works_beside_the_notes_and_never_shows_them() {
    let mut frames = Frames::start().await;
    let before = frames.publish("before", &prepared("Orders", &bars())).await;
    write_note(&frames.db);
    frames.restart().await;
    let after = frames.publish("after", &prepared("Orders", &bars())).await;
    for frame in [&before, &after] {
        let answer = frames.data(&frame.id, &frames.open(frame).await).await;
        assert_eq!(answer.status, 200, "{}", answer.body);
    }

    frames.set_role(&format!("{READS}; read memories"));
    let mut shows = plot("bars", Some("topic"));
    let mut query = shows.clone();
    shows["of"]["collection"] = "memories".into();
    query["of"] = json!({ "query": "memories" });
    for (name, shows) in [("collection", shows), ("query", query)] {
        let token = frames.token(name, users::Role::Read, Some("viewer"), Some(1));
        let tried = frames.try_publish(name, &prepared("Notes", &shows), token, "yes").await;
        let error = format!("{:#}", tried.err().unwrap());
        assert!(error.contains("unknown collection 'memories'"), "{name}: {error}");
        assert!(!error.contains(NOTE), "{name}: {error}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_role_that_can_save_notes_stops_its_frame() {
    let frames = Frames::start().await;
    write_note(&frames.db);
    let frame = frames.publish("orders", &prepared("Orders", &bars())).await;
    let session = frames.open(&frame).await;
    assert_eq!(frames.data(&frame.id, &session).await.status, 200);
    frames.set_role(&format!("{READS}; write memories"));
    until("the frame stops", async || {
        frames.data(&frame.id, &frames.open(&frame).await).await.status != 200
    })
    .await;
    let reason = format!("{:#}", frames.tested(&frame.id).await.unwrap_err());
    assert!(reason.contains("can save notes"), "{reason}");
}
