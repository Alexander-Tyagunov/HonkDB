//! The file in a field of a record: who gets it, in which form, and who may change it.

use lobster_core::{Field, MAX_FILE, Role, Type};

use super::*;
use crate::image::samples::{canvas, gif, jpeg, lossy, png, webp};

const HTML: &[u8] = b"<html><script>alert(1)</script>";

fn role(rule: &str) -> Vec<Role> {
    vec![Role { name: "sales".into(), rule: rule.into() }]
}

/// Cleo can write only open papers. The paper 2 is hidden, and so is the collection `plans`.
pub(super) async fn start() -> (Web, Person) {
    let web = Web::start_of(program(), |writer| {
        for name in ["papers", "plans"] {
            let fields = ["scan", "photo"].map(|name| Field::new(name, Type::File));
            let title = Field::new("title", Type::String);
            writer.create_collection(name, [vec![title], fields.into()].concat())?;
            for (id, title) in [(1, "open"), (2, "closed"), (3, "open")] {
                let record = json!({ "id": id, "title": title });
                writer.insert_json(name, record.as_object().unwrap())?;
            }
        }
        writer.set_roles(role("write papers where title = \"open\""))
    })
    .await;
    accounts::add(&web.db, "cleo", "sales", 1, PASSWORD).unwrap();
    let anna = web.sign_in("anna").await;
    (web, anna)
}

fn place(collection: &str, id: u64, field: &str) -> Json {
    json!({ "collection": collection, "id": id.to_string(), "field": field })
}

pub(super) fn scan(id: u64) -> Json {
    place("papers", id, "scan")
}

/// What the page shows for a file.
pub(super) fn value(name: &str, kind: &str, content: &[u8]) -> Json {
    let hash = lobster_core::File::new("a", None, content).unwrap().sha256_text();
    json!({ "name": name, "type": kind, "size": content.len(), "sha256": hash })
}

impl Web {
    /// Sends the first line of a change and the content, as the page does.
    pub(super) async fn change_file(&self, person: &Person, job: &Json, content: &[u8]) -> Answer {
        let body = [format!("{job}\n").as_bytes(), content].concat();
        let head = format!("Origin: {}\r\n{}", self.origin(), person.head());
        let whole = request("POST", "/api/file-change", &self.host(), &head, "");
        let length = format!("Content-Length: {}\r\n", body.len());
        let whole = whole.replace("Content-Length: 0\r\n", &length);
        self.raw([whole.as_bytes(), &body].concat()).await
    }

    /// Adds a file where none is.
    pub(super) async fn put(
        &self,
        person: &Person,
        place: &Json,
        name: &str,
        content: &[u8],
    ) -> Answer {
        let job = json!({ "place": place, "name": name, "seen": null });
        self.change_file(person, &job, content).await
    }

    pub(super) async fn file(&self, person: &Person, form: &str, place: &Json) -> Answer {
        self.call(person, "/api/file", &json!({ "as": form, "place": place })).await
    }

    pub(super) async fn scan_of(&self, person: &Person, id: u64) -> Json {
        self.rows(person, &format!("papers | where id = {id} | select scan")).await[0][0].clone()
    }
}

/// WEB-15, WEB-22
#[tokio::test(flavor = "multi_thread")]
async fn a_file_goes_in_out_and_away() {
    let (web, anna) = start().await;
    let (first, second) = (png(40, 30, &[]), jpeg(40, 30, b""));
    let answer = web.put(&anna, &scan(1), "photo ä.png", &first).await;
    assert_eq!((answer.status, &answer.json()["saved"]), (200, &json!(true)), "{}", answer.body);
    let seen = web.scan_of(&anna, 1).await;
    assert_eq!(seen, value("photo ä.png", "image/png", &first));
    let bo = web.sign_in("bo").await;
    for (form, kind) in [("picture", "image/png"), ("download", "application/octet-stream")] {
        let answer = web.file(&bo, form, &scan(1)).await;
        assert_eq!(answer.status, 200, "{}", answer.body);
        assert_eq!(answer.body, String::from_utf8_lossy(&first));
        for (name, expected) in [
            ("content-type", kind),
            ("content-disposition", "attachment"),
            ("x-content-type-options", "nosniff"),
            ("cache-control", "no-store"),
        ] {
            assert_eq!(answer.header(name), Some(expected), "{form} {name}");
        }
    }
    let job = json!({ "place": scan(1), "name": "b.jpg", "seen": seen });
    assert_eq!(web.change_file(&anna, &job, &second).await.status, 200);
    let seen = web.scan_of(&anna, 1).await;
    assert_eq!(seen, value("b.jpg", "image/jpeg", &second));
    let job = json!({ "place": scan(1), "name": null, "seen": seen });
    assert_eq!(web.change_file(&anna, &job, b"").await.status, 200);
    assert_eq!(web.scan_of(&anna, 1).await, Json::Null);
    // An empty file is a file too.
    assert_eq!(web.put(&anna, &scan(1), "empty.txt", b"").await.status, 200);
    assert_eq!(web.scan_of(&anna, 1).await["size"], 0);
}

/// WEB-15: the first bytes decide, and never the name.
#[tokio::test(flavor = "multi_thread")]
async fn only_a_still_picture_of_a_known_kind_has_a_preview() {
    let (web, anna) = start().await;
    let still = png(40, 30, &[]);
    let both = [&still[..], HTML].concat();
    let small = webp(&[(b"VP8 ", &lossy(40, 30))]);
    let long = png(40, 30, &[(b"tEXt", &[b'a'; 1 << 18])]);
    let moving = png(40, 30, &[(b"acTL", &[0; 8])]);
    let moving_webp = webp(&[(b"VP8X", &canvas(2, 40, 30)), (b"ANIM", &[0; 6])]);
    let svg = b"<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>";
    let mut seen = Json::Null;
    let cases: [(&str, &[u8], Option<&str>); 23] = [
        ("a.html", &still[..], Some("image/png")),
        ("both.html", &both, Some("image/png")),
        ("long.png", &long, Some("image/png")),
        ("a.svg", &jpeg(40, 30, b""), Some("image/jpeg")),
        ("a", &gif(40, 30, 1), Some("image/gif")),
        ("a.pdf", &small, Some("image/webp")),
        ("photo.png", HTML, None),
        ("vector.png", svg, None),
        ("paper.png", b"%PDF-1.7", None),
        ("photo.jpg", b"\0\0\0\x18ftypheic\0\0\0\0", None),
        ("html first.png", &[HTML, &still].concat(), None),
        ("empty.png", b"", None),
        ("cut.png", &still[..20], None),
        ("moving.gif", &gif(40, 30, 2), None),
        ("many.gif", &gif(4, 3, 50_000), None),
        ("moving.png", &moving, None),
        ("moving.webp", &moving_webp, None),
        ("zero.png", &png(0, 30, &[]), None),
        ("huge.png", &png(u32::MAX, u32::MAX, &[]), None),
        ("wide.png", &png(16_385, 1, &[]), None),
        ("high.png", &png(1, 50_000_000, &[]), None),
        ("large.png", &png(8000, 6251, &[]), None),
        ("largest.png", &png(8000, 6250, &[]), Some("image/png")),
    ];
    for (name, content, kind) in cases {
        let job = json!({ "place": scan(1), "name": name, "seen": seen });
        let answer = web.change_file(&anna, &job, content).await;
        assert_eq!(answer.status, 200, "{name}: {}", answer.body);
        seen = web.scan_of(&anna, 1).await;
        let picture = web.file(&anna, "picture", &scan(1)).await;
        match kind {
            Some(kind) => {
                assert_eq!(picture.status, 200, "{name}: {}", picture.body);
                assert_eq!(picture.header("content-type"), Some(kind), "{name}");
            }
            None => {
                assert_eq!(picture.status, 422, "{name}");
                let hint = picture.json()["error"]["hint"].clone();
                assert_eq!(hint, "You can download the file.", "{name}");
                assert!(!picture.body.contains(name), "{}", picture.body);
            }
        }
        let download = web.file(&anna, "download", &scan(1)).await;
        assert_eq!(download.status, 200, "{name}");
        assert_eq!(download.header("content-type"), Some("application/octet-stream"), "{name}");
        assert_eq!(download.header("content-length"), Some(&content.len().to_string()[..]));
    }
}

/// WEB-17
#[tokio::test(flavor = "multi_thread")]
async fn a_hidden_file_and_a_missing_one_give_the_same_answer() {
    let (web, anna) = start().await;
    let photo = png(40, 30, &[]);
    for place in [scan(1), scan(2), place("plans", 1, "scan")] {
        assert_eq!(web.put(&anna, &place, "hidden.png", &photo).await.status, 200, "{place}");
    }
    let cleo = web.sign_in("cleo").await;
    assert_eq!(web.file(&cleo, "picture", &scan(1)).await.status, 200);
    let nowhere = [
        // Hidden, missing, without a file, and with a field of another type.
        scan(2),
        scan(9),
        scan(3),
        place("plans", 1, "scan"),
        place("nothing", 1, "scan"),
        place("papers", 1, "title"),
        place("papers", 1, "nothing"),
        place("papers | take 1", 1, "scan"),
        place("papers", 1, "scan&id=2"),
        place("", 1, ""),
    ];
    let expected = web.file(&cleo, "picture", &nowhere[0]).await;
    assert_eq!(expected.status, 404, "{}", expected.body);
    for place in &nowhere {
        for form in ["picture", "download"] {
            let answer = web.file(&cleo, form, place).await;
            assert_eq!((answer.status, &answer.body), (404, &expected.body), "{form} {place}");
        }
        // The paper 3 is there for Cleo, only without a file.
        if *place == scan(3) {
            continue;
        }
        for name in [json!("new.png"), Json::Null] {
            let job = json!({ "place": place, "name": name, "seen": null });
            let answer = web.change_file(&cleo, &job, b"").await;
            assert_eq!((answer.status, &answer.body), (404, &expected.body), "{job}");
        }
    }
    assert_eq!(web.scan_of(&anna, 2).await["name"], "hidden.png");

    // The next request follows the new rule.
    web.database
        .change(|writer| writer.set_roles(role("read papers where title = \"closed\"")))
        .unwrap();
    let answer = web.file(&cleo, "picture", &scan(1)).await;
    assert_eq!((answer.status, &answer.body), (404, &expected.body));
    assert_eq!(web.file(&cleo, "picture", &scan(2)).await.status, 200);
    let job =
        json!({ "place": scan(2), "name": null, "seen": value("hidden.png", "image/png", &photo) });
    assert_eq!(web.change_file(&cleo, &job, b"").await.status, 403);
    assert_eq!(web.scan_of(&anna, 2).await["name"], "hidden.png");
}

/// WEB-17: Cleo sees all papers, and can write only the open ones.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_needs_the_right_to_write_this_record() {
    let (web, anna) = start().await;
    let photo = png(40, 30, &[]);
    for id in [1, 2] {
        assert_eq!(web.put(&anna, &scan(id), "a.png", &photo).await.status, 200);
    }
    let rule = "read papers; write papers where title = \"open\"";
    web.database.change(move |writer| writer.set_roles(role(rule))).unwrap();
    let cleo = web.sign_in("cleo").await;
    let seen = value("a.png", "image/png", &photo);
    for (id, status) in [(2, 403), (1, 200)] {
        for form in ["picture", "download"] {
            assert_eq!(web.file(&cleo, form, &scan(id)).await.status, 200, "{form} {id}");
        }
        let new = json!({ "place": scan(id), "name": "b.txt", "seen": seen });
        assert_eq!(web.change_file(&cleo, &new, b"b").await.status, status, "{id}");
        let now = web.scan_of(&anna, id).await;
        let away = json!({ "place": scan(id), "name": null, "seen": now });
        assert_eq!(web.change_file(&cleo, &away, b"").await.status, status, "{id}");
    }
    assert_eq!(web.scan_of(&anna, 2).await, seen);
    assert_eq!(web.scan_of(&anna, 1).await, Json::Null);
}

/// WEB-17
#[tokio::test(flavor = "multi_thread")]
async fn a_person_who_can_only_read_changes_no_file() {
    let (web, anna) = start().await;
    let bo = web.sign_in("bo").await;
    assert_eq!(web.put(&bo, &scan(1), "a.png", b"a").await.status, 403);
    assert_eq!(web.put(&anna, &scan(1), "a.png", b"a").await.status, 200);
    let seen = web.scan_of(&bo, 1).await;
    let job = json!({ "place": scan(1), "name": null, "seen": seen });
    assert_eq!(web.change_file(&bo, &job, b"").await.status, 403);
    assert_eq!(web.scan_of(&anna, 1).await, seen);
}

/// WEB-24: a person who saw an old file does not replace or remove the new one.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_somebody_changed_stays() {
    let (web, anna) = start().await;
    assert_eq!(web.put(&anna, &scan(1), "a.txt", b"one").await.status, 200);
    let now = value("a.txt", "text/plain", b"one");
    assert_eq!(web.scan_of(&anna, 1).await, now);
    for seen in [
        Json::Null,
        json!({}),
        value("b.txt", "text/plain", b"one"),
        value("a.txt", "image/png", b"one"),
        value("a.txt", "text/plain", b"four"),
        // Only the content is another one.
        value("a.txt", "text/plain", b"two"),
    ] {
        for name in [json!("new.txt"), Json::Null] {
            let job = json!({ "place": scan(1), "name": name, "seen": seen });
            let answer = web.change_file(&anna, &job, b"").await;
            assert_eq!(answer.status, 409, "{job}: {}", answer.body);
            assert_eq!(answer.json()["error"]["code"], "file_changed");
            assert_eq!(web.scan_of(&anna, 1).await, now);
        }
    }
    // Somebody removed the file.
    let job = json!({ "place": scan(3), "name": "new.txt", "seen": now });
    assert_eq!(web.change_file(&anna, &job, b"").await.status, 409);
    assert_eq!(web.scan_of(&anna, 3).await, Json::Null);
}

/// WEB-24: only the address for files compares the file that is there, so no other way changes one.
#[tokio::test(flavor = "multi_thread")]
async fn a_normal_write_changes_no_file() {
    let (web, anna) = start().await;
    assert_eq!(web.put(&anna, &scan(1), "a.txt", b"one").await.status, 200);
    let now = web.scan_of(&anna, 1).await;
    let file = json!({ "name": "b.txt", "text": "two" });
    let write = |changes: Json| {
        let (web, anna) = (&web, &anna);
        async move {
            let mut statuses = Vec::new();
            for dry_run in [true, false] {
                let body = json!({ "changes": changes, "dry_run": dry_run });
                statuses.push(web.call(anna, "/api/write", &body).await.status);
            }
            (statuses[0], statuses[1])
        }
    };
    for value in [Json::Null, file.clone()] {
        let record = json!({ "title": "new", "scan": value });
        let update = json!({ "op": "update", "collection": "papers", "id": "1", "record": record });
        let insert = json!({ "op": "insert", "collection": "papers", "record": record });
        let title = json!({ "op": "insert", "collection": "papers", "record": { "title": "x" } });
        let create = json!({ "op": "create_collection", "collection": "fresh",
            "fields": [{ "name": "scan", "type": "file" }] });
        let fresh = json!({ "op": "insert", "collection": "fresh", "record": { "scan": value } });
        for changes in [
            json!([update]),
            json!([insert]),
            json!([title, update]),
            json!([create, fresh]),
            json!([fresh, create]),
        ] {
            assert_eq!(write(changes.clone()).await, (403, 403), "{changes}");
        }
    }
    // A value that is no file never replaces one.
    for value in [json!("a.txt"), json!(1), json!([]), json!(true)] {
        let record = json!({ "scan": value });
        let update = json!({ "op": "update", "collection": "papers", "id": "1", "record": record });
        assert_eq!(write(json!([update])).await, (400, 400), "{value}");
    }
    assert_eq!(web.scan_of(&anna, 1).await, now);
    assert_eq!(web.rows(&anna, "papers").await.as_array().unwrap().len(), 3);
    // An empty value in another field is still good.
    let update =
        json!({ "op": "update", "collection": "papers", "id": "1", "record": { "title": null } });
    assert_eq!(write(json!([update])).await, (200, 200));
    assert_eq!(web.scan_of(&anna, 1).await, now);
}

/// WEB-21, WEB-24: an empty cell would remove a file that the person of the import never saw. The rule
/// holds for the check and for the save, because a program can send a save without a check.
#[tokio::test(flavor = "multi_thread")]
async fn an_import_changes_no_file_of_an_old_record() {
    let (web, anna) = start().await;
    assert_eq!(web.put(&anna, &scan(1), "a.txt", b"one").await.status, 200);
    let now = web.scan_of(&anna, 1).await;
    let recipe = Some("into papers\nupdate by id");
    // The record 3 has no file, and the rule is the same for it.
    for file in ["id,scan\n1,\n", "id,title,scan\n1,new,\n", "id,scan\n3,\n"] {
        for act in ["check", "save"] {
            let answer = web.import(&anna, act, recipe, file).await;
            assert_eq!(answer.status, 422, "{act} {file}: {}", answer.body);
            assert!(answer.body.contains("files in 'scan' of old records"), "{}", answer.body);
        }
    }
    let title = "papers | where id = 1 | select title";
    assert_eq!(web.rows(&anna, title).await, json!([["open"]]));
    // Without the column, the same import works, and the file stays.
    let answer = web.import(&anna, "save", recipe, "id,title\n1,new\n").await;
    assert_eq!(answer.status, 200, "{}", answer.body);
    assert_eq!(web.rows(&anna, title).await, json!([["new"]]));
    assert_eq!(web.scan_of(&anna, 1).await, now);
}

/// WEB-21
#[tokio::test(flavor = "multi_thread")]
async fn a_bad_change_saves_nothing_and_leaves_its_place() {
    let (web, anna) = start().await;
    let head = |size: usize| {
        let head = format!("Origin: {}\r\n{}", web.origin(), anna.head());
        let whole = request("POST", "/api/file-change", &web.host(), &head, "");
        whole.replace("Content-Length: 0", &format!("Content-Length: {size}"))
    };
    let job = json!({ "place": scan(1), "name": "a.txt", "seen": null });
    assert_eq!(web.raw(&head(64 << 20)).await.status, 413);
    assert_eq!(web.raw(&format!("{}{job}\nabc", head(1 << 20))).await.status, 408);
    let large = vec![0; MAX_FILE + 1];
    assert_eq!(web.change_file(&anna, &job, &large).await.status, 413);
    let json = head(0).replace("octet-stream", "json");
    assert_eq!(web.raw(&json).await.status, 415);
    // A request that lost the name must not remove a file.
    let unnamed = json!({ "place": scan(1), "name": null, "seen": null });
    assert_eq!(web.change_file(&anna, &unnamed, b"abc").await.status, 400);
    for wrong in [
        json!({}),
        json!({ "place": scan(1), "name": "a.txt" }),
        json!({ "place": scan(1), "name": "a.txt", "seen": null, "type": "image/png" }),
        json!({ "place": { "collection": "papers", "id": "-1", "field": "scan" }, "name": "a",
            "seen": null }),
    ] {
        assert_eq!(web.change_file(&anna, &wrong, b"").await.status, 400, "{wrong}");
    }
    for wrong in [
        json!({}),
        json!({ "place": scan(1) }),
        json!({ "place": scan(1), "as": "image/png" }),
        json!({ "place": scan(1), "as": "picture", "type": "image/png" }),
    ] {
        assert_eq!(web.call(&anna, "/api/file", &wrong).await.status, 400, "{wrong}");
    }
    assert_eq!(web.scan_of(&anna, 1).await, Json::Null);
    // The largest file is good, and comes back complete.
    assert_eq!(web.change_file(&anna, &job, &large[1..]).await.status, 200);
    let answer = web.file(&anna, "download", &scan(1)).await;
    assert_eq!((answer.status, answer.body.len()), (200, MAX_FILE));
}

/// WEB-15
#[tokio::test(flavor = "multi_thread")]
async fn a_hostile_name_reaches_no_header_and_no_path() {
    let (web, anna) = start().await;
    for name in [
        "",
        "..",
        "../../etc/passwd",
        "C:\\a.png",
        "a.png\r\nX-Evil: 1",
        "a\0.png",
        "photo\u{202E}gnp.exe",
        "a\u{200B}.png",
        &"a".repeat(256),
        // Too long for the head of a request.
        &"a".repeat(100_000),
    ] {
        let answer = web.put(&anna, &scan(1), name, b"a").await;
        assert!((400..500).contains(&answer.status), "{name:?}: {}", answer.body);
        assert_eq!(answer.header("x-evil"), None);
        assert_eq!(web.scan_of(&anna, 1).await, Json::Null, "{name:?}");
    }
    let name = "50%0d%0a+&\"';ä 图.png";
    let answer = web.put(&anna, &scan(1), name, b"a").await;
    assert_eq!(answer.status, 200, "{}", answer.body);
    assert_eq!(web.scan_of(&anna, 1).await["name"], name);
    // The page has the name from the record, so the answer needs no header with a text of a stranger.
    let answer = web.file(&anna, "download", &scan(1)).await;
    assert_eq!(answer.header("content-disposition"), Some("attachment"));
}

/// WEB-09
#[tokio::test(flavor = "multi_thread")]
async fn a_file_does_not_go_to_a_person_who_signed_out() {
    let (web, anna) = start().await;
    assert_eq!(web.put(&anna, &scan(1), "a.png", &png(4, 3, &[])).await.status, 200);
    for form in ["picture", "download"] {
        let anna = web.sign_in("anna").await;
        // The open connections end, so the request needs a slow new one.
        tokio::time::sleep(Duration::from_millis(700)).await;
        web.delay.store(500, Ordering::Relaxed);
        let place = scan(1);
        let sign_out = async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            web.call(&anna, "/api/sign-out", &json!({})).await.status
        };
        let (answer, status) = tokio::join!(web.file(&anna, form, &place), sign_out);
        web.delay.store(0, Ordering::Relaxed);
        assert_eq!((status, answer.status), (200, 401), "{}", answer.body);
        assert_eq!(web.file(&anna, form, &place).await.status, 401);
    }
}

/// WEB-09: the server has a part of the upload when the session or the rights of the person end.
#[tokio::test(flavor = "multi_thread")]
async fn a_slow_upload_does_not_outlive_its_session() {
    let (web, anna) = start().await;
    for name in ["dan", "eve", "finn"] {
        accounts::add(&web.db, name, "write", 1, PASSWORD).unwrap();
    }
    let bo = web.sign_in("bo").await;
    let job = json!({ "place": scan(1), "name": "late.txt", "seen": null });
    let late = format!("{job}\nlate");
    let path = "/api/file-change";

    let answer = web.slowly(&anna, path, &late, async {
        assert_eq!(web.call(&anna, "/api/sign-out", &json!({})).await.status, 200);
    });
    assert_eq!((answer.await.status, web.scan_of(&bo, 1).await), (401, Json::Null), "sign-out");

    let (one, two) = (web.sign_in("anna").await, web.sign_in("anna").await);
    let answer = web.slowly(&one, path, &late, async {
        let body = json!({ "old": PASSWORD, "new": "a completely new sentence" });
        assert_eq!(web.call(&two, "/api/password", &body).await.status, 200);
    });
    assert_eq!((answer.await.status, web.scan_of(&bo, 1).await), (401, Json::Null), "password");

    let dan = web.sign_in("dan").await;
    let answer = web.slowly(&dan, path, &late, async {
        accounts::remove(&web.db, "dan").unwrap();
    });
    assert_eq!((answer.await.status, web.scan_of(&bo, 1).await), (401, Json::Null), "account");

    let eve = web.sign_in("eve").await;
    let answer = web.slowly(&eve, path, &late, async {
        web.change_token("eve", "access", "read");
    });
    assert_eq!((answer.await.status, web.scan_of(&bo, 1).await), (401, Json::Null), "role");

    // The new role could write this record too, but it is not the one of this session.
    let finn = web.sign_in("finn").await;
    let answer = web.slowly(&finn, path, &late, async {
        web.change_token("finn", "role", "sales");
    });
    assert_eq!((answer.await.status, web.scan_of(&bo, 1).await), (401, Json::Null), "new role");

    // The rule of a role can change, and its name stays. The database server follows the new rule.
    let cleo = web.sign_in("cleo").await;
    let answer = web.slowly(&cleo, path, &late, async {
        let rule = "read papers; write papers where title = \"closed\"";
        web.database.change(move |writer| writer.set_roles(role(rule))).unwrap();
    });
    assert_eq!((answer.await.status, web.scan_of(&bo, 1).await), (403, Json::Null), "rule");
}

/// WEB-13: the page can show a picture from its memory, but never run or embed one.
#[tokio::test(flavor = "multi_thread")]
async fn the_policy_permits_addresses_of_blobs_only_for_pictures() {
    let web = Web::start().await;
    let answer = web.raw(&request("GET", "/", &web.host(), "", "")).await;
    let policy = answer.header("content-security-policy").unwrap();
    let rules: HashMap<&str, &str> =
        policy.split(';').filter_map(|rule| rule.trim().split_once(' ')).collect();
    let with_blob: Vec<_> = rules.iter().filter(|(_, rule)| rule.contains("blob:")).collect();
    assert_eq!(with_blob, [(&"img-src", &"'self' blob:")]);
    assert!(!policy.contains("data:") && !policy.contains('*'));
    assert_eq!((rules["default-src"], rules["object-src"]), ("'none'", "'none'"));
    // Without a rule of their own, frames use the default one, and workers the one for scripts.
    for other in ["frame-src", "child-src", "worker-src", "media-src"] {
        assert!(!rules.contains_key(other), "{other}");
    }
    assert_eq!(rules["script-src"], "'self'");
}

/// A rename changes no file. An open page keeps the old names until it reads the schema again.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_works_under_its_new_name() {
    let (web, anna) = start().await;
    let picture = png(40, 30, &[]);
    assert_eq!(web.put(&anna, &scan(1), "a.png", &picture).await.status, 200);
    let seen = web.scan_of(&anna, 1).await;
    let replace = |place: &Json| json!({ "place": place, "name": "b.txt", "seen": seen });
    let is_refused = |answer: Answer| {
        assert!((400..500).contains(&answer.status), "{} {}", answer.status, answer.body);
    };
    web.database
        .change(|writer| {
            writer.rename_field("papers", "scan", "paper")?;
            writer.rename_collection("papers", "bills")
        })
        .unwrap();
    let (old_field, new) = (place("bills", 1, "scan"), place("bills", 1, "paper"));
    for old in [&scan(1), &old_field] {
        is_refused(web.file(&anna, "picture", old).await);
        is_refused(web.file(&anna, "download", old).await);
        is_refused(web.change_file(&anna, &replace(old), b"two").await);
    }
    let file = async || web.rows(&anna, "bills | where id = 1 | select paper").await[0][0].clone();
    assert_eq!(file().await, seen);
    let answer = web.file(&anna, "picture", &new).await;
    assert_eq!((answer.status, answer.header("content-type")), (200, Some("image/png")));
    assert_eq!(web.change_file(&anna, &replace(&new), b"two").await.status, 200);
    assert_eq!(file().await, value("b.txt", "text/plain", b"two"));
    // The earlier file is gone, so the page has to show the new one first.
    assert_eq!(web.change_file(&anna, &replace(&new), b"three").await.status, 409);
    let remove = json!({ "place": new, "name": null, "seen": file().await });
    assert_eq!(web.change_file(&anna, &remove, b"").await.status, 200);
    assert_eq!(file().await, Json::Null);
}
