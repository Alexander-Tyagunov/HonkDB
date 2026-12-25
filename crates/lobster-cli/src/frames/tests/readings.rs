//! When a frame reads the database. The clock of the results moves only here, so nothing waits.

use std::future::poll_fn;
use std::pin::Pin;
use std::task::Poll;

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
