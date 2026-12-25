//! WEB-21: the limits for files of records, so that nobody can stop the others.

use lobster_core::{MAX_FILE, Role};

use super::record_files::{scan, start};
use super::*;
use crate::image::samples::png;

/// WEB-21: nobody can fill the memory with many files at one time.
#[tokio::test]
async fn each_person_has_one_file_of_a_kind_at_one_time() {
    let files = Files::new(PathBuf::new());
    for turns in [&files.previews.turns, &files.downloads.turns, &files.turns] {
        let first = turns.enter("anna").await.ok();
        assert!(first.is_some());
        assert!(turns.enter("anna").await.is_err_and(|reply| reply.status == 409));
        assert!(turns.enter("bo").await.is_ok());
        drop(first);
        assert!(turns.enter("anna").await.is_ok());
    }
    // A preview does not wait for an import of the same person.
    let _import = files.enter("anna").await.ok().unwrap();
    assert!(files.previews.turns.enter("anna").await.is_ok());
}

/// WEB-17, WEB-21: a person who can only read gets the answer without a place for a file. The upload of
/// a person who can write waits for a place, and gets none here.
#[tokio::test(flavor = "multi_thread")]
async fn a_person_who_can_only_read_takes_no_place() {
    let (web, anna) = start().await;
    let (bo, cleo) = (web.sign_in("bo").await, web.sign_in("cleo").await);
    let mut held = Vec::new();
    for name in ["w", "x", "y", "z"] {
        held.extend(web.app.files.enter(name).await.ok());
    }
    let both = async |person: &Person| {
        let import = web.import(person, "look", None, "title\na\n").await;
        let change = web.put(person, &scan(1), "a.txt", b"a").await;
        [import, change].map(|answer| (answer.status, answer.body))
    };
    let record = scan(1);
    let (import, change) = tokio::join!(
        web.import(&anna, "look", None, "title\na\n"),
        web.put(&cleo, &record, "a.txt", b"a")
    );
    assert_eq!((import.status, change.status), (503, 503));
    let rule = vec![Role { name: "sales".into(), rule: "read papers".into() }];
    web.database.change(move |writer| writer.set_roles(rule.clone())).unwrap();
    for person in [&bo, &cleo] {
        for (status, body) in both(person).await {
            assert_eq!(status, 403, "{body}");
            assert!(body.contains("can only read"), "{body}");
        }
    }
    drop(held);
    assert_eq!(web.put(&anna, &scan(1), "a.txt", b"a").await.status, 200);
}

/// WEB-21: three browsers take their pictures slowly, or never.
#[tokio::test]
async fn a_slow_browser_keeps_memory_but_no_place() {
    let soon = Duration::from_millis(50);
    let files = Files::new(PathBuf::new());
    let (previews, downloads) = (&files.previews, &files.downloads);
    let mut slow = Vec::new();
    for name in ["a", "b", "c"] {
        slow.push(previews.turns.enter(name).await.ok().unwrap());
    }
    assert!(tokio::time::timeout(soon, previews.turns.enter("d")).await.is_err());
    slow.iter_mut().for_each(Turn::free_place);
    assert!(tokio::time::timeout(soon, previews.turns.enter("d")).await.unwrap().is_ok());
    // The browser of this person still takes the first one.
    assert!(previews.turns.enter("a").await.is_err_and(|reply| reply.status == 409));
    slow.clear();
    assert!(previews.turns.enter("a").await.is_ok());

    let mut held = Vec::new();
    for _ in 0..8 {
        let place = tokio::time::timeout(soon, previews.memory.answer(16 << 20)).await;
        held.push(place.unwrap().unwrap());
    }
    assert!(tokio::time::timeout(soon, previews.memory.answer(16 << 20)).await.is_err());
    // Downloads have their own memory.
    for _ in 0..5 {
        let place = tokio::time::timeout(soon, downloads.memory.answer(MAX_FILE)).await;
        held.push(place.unwrap().unwrap());
    }
    assert!(tokio::time::timeout(soon, downloads.memory.answer(MAX_FILE)).await.is_err());
}

/// WEB-21
#[tokio::test(flavor = "multi_thread")]
async fn downloads_work_when_previews_have_no_place() {
    let (web, anna) = start().await;
    let photo = png(40, 30, &[]);
    assert_eq!(web.put(&anna, &scan(1), "a.png", &photo).await.status, 200);
    let mut taken = Vec::new();
    for name in ["x", "y", "z"] {
        taken.push(web.app.files.previews.turns.enter(name).await.ok().unwrap());
    }
    let place = scan(1);
    let preview = web.file(&anna, "picture", &place);
    let soon = Duration::from_millis(500);
    assert!(tokio::time::timeout(soon, preview).await.is_err());
    assert_eq!(web.file(&anna, "download", &place).await.status, 200);
    assert_eq!(web.rows(&anna, "papers").await.as_array().unwrap().len(), 3);
    drop(taken);
    let bo = web.sign_in("bo").await;
    assert_eq!(web.file(&bo, "picture", &place).await.status, 200);
}

/// WEB-21: the size in the record is enough to refuse a preview.
#[tokio::test(flavor = "multi_thread")]
async fn a_heavy_picture_is_only_a_download() {
    let (web, anna) = start().await;
    let most = 16 << 20;
    // Bytes after the end of a picture do not make it damaged.
    let mut photo = png(40, 30, &[]);
    photo.resize(most + 1, 0);
    assert_eq!(web.put(&anna, &scan(1), "a.png", &photo[..most]).await.status, 200);
    assert_eq!(web.put(&anna, &scan(3), "a.png", &photo).await.status, 200);
    assert_eq!(web.file(&anna, "picture", &scan(1)).await.status, 200);
    let answer = web.file(&anna, "picture", &scan(3)).await;
    assert_eq!(answer.status, 422);
    assert!(answer.body.contains("more than 16 MiB"), "{}", answer.body);
    assert_eq!(web.file(&anna, "download", &scan(3)).await.status, 200);
}

/// WEB-21: the database server starts an answer and does not end it.
#[tokio::test(flavor = "multi_thread")]
async fn a_slow_database_server_keeps_no_place() {
    let (web, anna) = start().await;
    assert_eq!(web.put(&anna, &scan(1), "a.txt", b"one").await.status, 200);
    // The open connections end, so the request needs a new one.
    tokio::time::sleep(Duration::from_millis(700)).await;
    let part = "HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nhalf";
    *web.false_answer.text.lock().unwrap() = Some(part.to_owned());
    assert_eq!(web.file(&anna, "download", &scan(1)).await.status, 503);
    *web.false_answer.text.lock().unwrap() = None;
    assert_eq!(web.file(&anna, "download", &scan(1)).await.status, 200);
}

/// WEB-21: the database server can permit less than the web server. It gets no file above its limit.
#[tokio::test(flavor = "multi_thread")]
async fn a_smaller_limit_of_the_database_server_counts() {
    let (web, anna) = start().await;
    let limits = async || web.call(&anna, "/api/limits", &json!({})).await.json();
    assert_eq!(limits().await, json!({ "file_bytes": MAX_FILE }));
    // The open connections end, so the next request needs a new one.
    tokio::time::sleep(Duration::from_millis(700)).await;
    // One text answers both questions: if the person can write, and the limit.
    let info = json!({
        "zone": "UTC",
        "caller": { "role": "write", "database_role": null },
        "collections": [],
        "limits": { "file_bytes": 2048 }
    });
    let info = info.to_string();
    let answer = format!(
        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{info}",
        info.len()
    );
    *web.false_answer.text.lock().unwrap() = Some(answer);
    assert_eq!(limits().await, json!({ "file_bytes": 2048 }));
    let before = web.false_answer.count.load(Ordering::Relaxed);
    let answer = web.put(&anna, &scan(1), "a.txt", &[0; 2049]).await;
    assert_eq!(answer.status, 413, "{}", answer.body);
    assert!(answer.body.contains("at most 2 KiB"), "{}", answer.body);
    // It asked only these two questions, so it sent no file.
    assert_eq!(web.false_answer.count.load(Ordering::Relaxed), before + 2);
    *web.false_answer.text.lock().unwrap() = None;
    assert_eq!(web.put(&anna, &scan(1), "a.txt", &[0; 2049]).await.status, 200);
}
