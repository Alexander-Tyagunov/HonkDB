//! When a frame reads the database. The clock of the results moves only here, so nothing waits.

use std::future::poll_fn;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::Poll;

use super::added::Mock;
use super::*;

/// Lets a request go on until it waits. Returns `false` when it has its answer.
async fn waits<T>(request: &mut Pin<Box<impl Future<Output = T>>>) -> bool {
    poll_fn(|context| Poll::Ready(request.as_mut().poll(context).is_pending())).await
}

#[tokio::test(flavor = "multi_thread")]
async fn readers_do_not_make_the_pause_of_a_frame_shorter() {
    let mut frames = Frames::start().await;
    let frame = frames.publish("pause", &prepared("Orders", &bars())).await;
    let ask = async |frames: &Frames| {
        let session = frames.open(&frame).await;
        frames.data(&frame.id, &session).await.status
    };
    let go = |frames: &Frames, seconds| {
        frames.app.results.clock.go(Duration::from_secs(seconds));
    };
    frames.stop_server();
    for seconds in [5, 10, 20, 40] {
        assert_eq!(ask(&frames).await, 503);
        go(&frames, seconds);
    }
    assert_eq!(ask(&frames).await, 503);

    // The server is back, but the pause of 80 seconds is not over.
    frames.start_server();
    let before = frames.seen.lock().unwrap().len();
    for _ in 0..10 {
        assert_eq!(ask(&frames).await, 503);
    }
    assert_eq!(frames.seen.lock().unwrap().len(), before, "the server got no request");
    go(&frames, 80);
    assert_eq!(ask(&frames).await, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_publishing_ends_the_pause() {
    let mut frames = Frames::start().await;
    let frame = frames.publish("again", &prepared("Orders", &bars())).await;
    frames.stop_server();
    let session = frames.open(&frame).await;
    assert_eq!(frames.data(&frame.id, &session).await.status, 503);
    frames.start_server();
    assert_eq!(frames.data(&frame.id, &session).await.status, 503);
    frames.write("other", &prepared("Another title", &bars()));
    frames.change(&frame.id, "other").await;
    assert!(frames.numbers(&frame).await.contains("Another title"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reading_goes_on_without_its_reader() {
    let frames = Frames::start().await;
    let frame = frames.publish("leaves", &prepared("Orders", &bars())).await;
    let definition = frames.folder.live(&frame.id).unwrap().unwrap();
    let results = &frames.app.results;
    let mut request = Box::pin(results.get(&frame.id, &definition));
    waits(&mut request).await;
    drop(request);
    // The first result has the number 1.
    until("the reading stopped", async || results.allows(&frame.id, &definition, 1).is_ok()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_frames_read_at_one_time_and_the_others_wait_in_a_row() {
    let frames = Frames::start().await;
    let mut list = Vec::new();
    for name in ["stored", "first", "leaves", "last"] {
        let frame = frames.publish(name, &prepared("Orders", &bars())).await;
        let definition = frames.folder.live(&frame.id).unwrap().unwrap();
        list.push((frame, definition));
    }
    frames.numbers(&list[0].0).await;
    let results = &frames.app.results;
    let ask = |i: usize| {
        let (frame, definition) = &list[i];
        Box::pin(results.get(&frame.id, definition))
    };

    // The test takes the places of two frames that read.
    until("a place is not free", async || results.places.available_permits() == 2).await;
    let mut held = Arc::clone(&results.places).acquire_many_owned(2).await.unwrap();
    let (mut first, mut leaves, mut last) = (ask(1), ask(2), ask(3));
    for request in [&mut first, &mut leaves, &mut last] {
        assert!(waits(request).await);
    }
    // A stored result needs no place.
    assert!(ask(0).await.is_ok());

    drop(leaves);
    // The free place is for the request that waits longest.
    drop(held.split(1));
    assert!(waits(&mut last).await);
    assert!(first.await.is_ok());
    // The other place is still taken, so the place of the first one goes to the last one.
    assert!(last.await.is_ok());
    drop(held);
    assert!(ask(2).await.is_ok(), "a frame whose reader left can read later");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_reading_shows_its_result_and_does_not_run_again() {
    let mut frames = Frames::start().await;
    // Numbers of a role with a condition get old in a few seconds here.
    frames.set_role("read orders");
    let mock = Mock::start(&mut frames, |_, _| {});
    let frame = frames.publish("long", &prepared("Orders", &bars())).await;
    mock.queries();
    let (clock, is_over) = (Arc::clone(&frames.app.results.clock), AtomicBool::new(false));
    mock.set(move |path, _| {
        if path == "/v1/query" && !is_over.swap(true, Ordering::SeqCst) {
            clock.go(Duration::from_secs(90));
        }
    });
    let session = frames.open(&frame).await;
    let first = frames.data(&frame.id, &session).await;
    assert_eq!(first.status, 200, "{}", first.body);
    assert!(!mock.queries().is_empty());
    let number = first.json()["result"].clone();
    assert_eq!(frames.check_result(&frame.id, &session, &number).await.status, 200);
    let again = frames.data(&frame.id, &session).await;
    assert_eq!((again.status, &again.json()["result"]), (200, &number));
    assert!(mock.queries().is_empty(), "the stored result is good");
}
