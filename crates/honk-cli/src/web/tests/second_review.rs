//! The findings of the second security review. Each test failed before its correction.

#[cfg(unix)]
use std::os::unix::fs::symlink;
#[cfg(unix)]
use std::thread;

use super::*;
#[cfg(unix)]
use crate::web::accounts::Change;

#[cfg(unix)]
const NEW: &str = "a completely new sentence";

impl Web {
    /// All later connections to the database server get this answer.
    pub fn answer_with(&self, status: &str, head: &str, body: &str) {
        let length = body.len();
        let text = format!(
            "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {length}\r\n{head}\r\n{body}"
        );
        *self.false_answer.text.lock().unwrap() = Some(text);
    }
}

/// WEB-09: a sign-out needs neither the accounts file nor the database server.
#[tokio::test(flavor = "multi_thread")]
async fn a_person_can_sign_out_while_other_parts_fail() {
    let web = Web::start().await;
    let anna = web.sign_in("anna").await;
    web.answer_with("503 Service Unavailable", "", "");
    let file = web.dir.join("shop.honk.web-accounts");
    let away = web.dir.join("away");
    fs::rename(&file, &away).unwrap();
    fs::create_dir(&file).unwrap();
    assert_eq!(web.call(&anna, "/api/me", &json!({})).await.status, 500);
    let answer = web.call(&anna, "/api/sign-out", &json!({})).await;
    assert_eq!(answer.status, 200, "{}", answer.body);
    assert_eq!(web.false_answer.count.load(Ordering::Relaxed), 0, "nobody asked the server");
    // The session is gone here, and not only in the browser: the copied cookie gets no challenge.
    let head = format!("Cookie: {}\r\n", anna.cookie);
    assert_eq!(web.post("/api/challenge", &head, "{}").await.status, 401);
    fs::remove_dir(&file).unwrap();
    fs::rename(&away, &file).unwrap();
    assert!(!web.is_signed_in(&anna).await);
}

/// WEB-07, WEB-09: another local program adds a cookie with our name.
#[tokio::test(flavor = "multi_thread")]
async fn a_planted_cookie_ends_the_session_and_says_why() {
    let web = Web::start().await;
    let anna = web.sign_in("anna").await;
    let name = format!("honk-{}", web.port);
    let planted = |proof: &str| {
        let cookies = format!("Cookie: {name}={}; {}\r\n", "a".repeat(64), anna.cookie);
        format!("{cookies}X-Honk-Proof: {proof}\r\n")
    };
    // Without the proof, this is only somebody who knows the cookie.
    let answer = web.post("/api/me", &planted("0"), "{}").await;
    assert_eq!(answer.status, 401);
    assert!(web.is_signed_in(&anna).await);

    let answer = web.post("/api/me", &planted(&anna.proof), "{}").await;
    assert_eq!(answer.status, 401);
    let error = &answer.json()["error"];
    assert_eq!(error["code"], "cookies_changed");
    assert!(error["message"].as_str().unwrap().starts_with("Another program"));
    let removed = &answer.headers["set-cookie"];
    for path in ["/", "/api", "/api/", "/api/me"] {
        for domain in ["", &format!("; Domain={LABEL}.localhost"), "; Domain=localhost"] {
            let expected = format!("{name}=; Path={path}{domain}; Max-Age=0");
            assert!(removed.contains(&expected), "{expected} is not in {removed:?}");
        }
    }
    assert!(!web.is_signed_in(&anna).await, "nobody can use the session any more");
    // The sign-in tells the same, and does not start a session beside the planted cookie.
    let head = format!("Cookie: {name}=1; {name}=2\r\n");
    let (answer, _) = web.try_sign_in("anna", PASSWORD, &head).await;
    assert_eq!((answer.status, &answer.json()["error"]["code"]), (401, &json!("cookies_changed")));
    web.sign_in("anna").await;
}

/// WEB-16: the header would stop other local programs that have no TLS.
#[tokio::test]
async fn no_answer_forces_tls_on_all_local_programs() {
    for site in [Site::new(443, None), Site::new(7601, Some(LABEL))] {
        let mut headers = hyper::HeaderMap::new();
        site.protect(&mut headers);
        assert!(headers.contains_key("content-security-policy"));
        assert!(!headers.contains_key("strict-transport-security"));
    }
}

/// WEB-19: an error of the database server gives the browser only the parts of the contract.
#[tokio::test(flavor = "multi_thread")]
async fn an_error_of_the_server_shows_only_the_parts_for_the_person() {
    let web = Web::start().await;
    let anna = web.sign_in("anna").await;
    let full = json!({ "error": {
        "code": "unknown_name", "message": "there is no field 'x'", "hint": "did you mean 'y'?",
        "start": 3, "end": 4, "position": 0, "detail": "marker", "path": "marker",
    }, "marker": 1 })
    .to_string();
    let insert = json!({ "op": "insert", "collection": "items", "record": { "name": "a" } });
    let write = json!({ "changes": [insert] });
    let limits = "Retry-After: marker\r\nX-Marker: 1\r\nSet-Cookie: marker=1\r\n";
    for (status, head, body, expected, wait) in [
        ("400 Bad Request", limits, full.as_str(), 400, None),
        ("403 Forbidden", "", &full, 403, None),
        ("404 Not Found", "", &full, 404, None),
        ("409 Conflict", "", &full, 409, None),
        ("413 Payload Too Large", "", &full, 413, None),
        ("422 Unprocessable Entity", "", &full, 422, None),
        ("507 Insufficient Storage", "", &full, 507, None),
        ("400 Bad Request", "", "marker", 500, None),
        ("400 Bad Request", "", "{\"error\": \"marker\"}", 500, None),
        ("429 Too Many Requests", "Retry-After: 7\r\n", &full, 429, Some("7")),
        ("429 Too Many Requests", "Retry-After: 86400\r\n", "marker", 429, Some("60")),
        ("429 Too Many Requests", "Retry-After: 0\r\n", "marker", 429, Some("1")),
        ("429 Too Many Requests", limits, "marker", 429, Some("1")),
        ("408 Request Timeout", "", "marker", 503, Some("5")),
        ("503 Service Unavailable", "", "marker", 503, Some("5")),
        // The page would think that its own address is old.
        ("421 Misdirected Request", "", "marker", 502, None),
        ("500 Internal Server Error", "", "marker", 500, None),
        ("418 I'm a teapot", "", "marker", 500, None),
        ("204 No Content", "", "marker", 500, None),
        ("307 Temporary Redirect", "Location: http://127.0.0.1:9/\r\n", "", 502, None),
    ] {
        web.answer_with(status, head, body);
        let before = web.false_answer.count.load(Ordering::Relaxed);
        let answer = web.call(&anna, "/api/write", &write).await;
        assert_eq!(answer.status, expected, "{status} {}", answer.body);
        assert_eq!(answer.header("retry-after"), wait, "{status}");
        let all = format!("{:?}{}", answer.headers, answer.body);
        assert!(!all.to_lowercase().contains("marker"), "{status}: {all}");
        let sent = web.false_answer.count.load(Ordering::Relaxed) - before;
        assert_eq!(sent, 1, "{status}: a write goes out one time");
        if answer.status < 500 && answer.status != 429 {
            let expected = json!({ "code": "unknown_name", "message": "there is no field 'x'",
                "hint": "did you mean 'y'?", "start": 3, "end": 4, "position": 0 });
            assert_eq!(answer.json()["error"], expected);
        }
        assert!(web.is_signed_in(&anna).await, "{status}");
    }
    web.answer_with("401 Unauthorized", "", "marker");
    let answer = web.call(&anna, "/api/write", &write).await;
    assert_eq!((answer.status, answer.body.contains("marker")), (401, false));
    assert!(!web.is_signed_in(&anna).await, "the token is not good any more");
}

/// WEB-09, WEB-18: the removal of an account stops after its first or before its second half.
#[tokio::test(flavor = "multi_thread")]
async fn the_removal_of_an_account_can_run_again_after_each_failure() {
    let web = Web::start().await;
    let anna = web.sign_in("anna").await;
    let tokens = web.dir.join("shop.honk.users");
    let all = web.dir.join("shop.honk.web-accounts");
    let query = json!({ "query": "items" });

    // The token cannot go. Then the account stays, so that the owner sees it and tries again.
    let good = fs::read(&tokens).unwrap();
    fs::write(&tokens, "{").unwrap();
    assert!(accounts::remove(&web.db, "anna").is_err());
    fs::write(&tokens, good).unwrap();
    assert!(fs::read_to_string(&all).unwrap().contains("\"anna\""));
    assert!(web.is_signed_in(&anna).await);

    // The token went away, and the program stopped before it saved the accounts.
    users::remove(&web.db, "anna").unwrap();
    assert_eq!(web.call(&anna, "/api/query", &query).await.status, 401);
    assert_eq!(web.try_sign_in("anna", PASSWORD, "").await.0.status, 401);
    accounts::remove(&web.db, " Anna ").unwrap();
    assert!(!fs::read_to_string(&all).unwrap().contains("\"anna\""));
    assert!(!fs::read_to_string(&tokens).unwrap().contains("\"name\": \"anna\""));
    assert!(accounts::remove(&web.db, "anna").is_err(), "there is none now");
    accounts::add_as(&web.db, "anna", "read", 1, PASSWORD, true).unwrap();
    web.sign_in("anna").await;
    web.sign_in("bo").await;
}

/// WEB-18: somebody exchanges the accounts file while a change of the password waits for its lock.
#[cfg(unix)]
#[test]
fn a_change_of_the_password_does_not_use_an_exchanged_file() {
    let dir = new_dir();
    let db = dir.join("shop.honk");
    Database::create(&db).unwrap();
    accounts::add(&db, "anna", "write", 1, PASSWORD).unwrap();
    let [tokens, file] = ["users", "web-accounts"].map(|end| dir.join(format!("shop.honk.{end}")));
    let (old_tokens, old) = (fs::read(&tokens).unwrap(), fs::read(&file).unwrap());
    let private = |path: &Path, bytes: &[u8]| {
        fs::write(path, bytes).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    };
    // The same name with another password.
    let other = dir.join("other.honk");
    Database::create(&other).unwrap();
    accounts::add(&other, "anna", "write", 1, NEW).unwrap();
    let other = fs::read(dir.join("other.honk.web-accounts")).unwrap();
    let away = dir.join("away");

    let kinds: [(&str, &dyn Fn()); 6] = [
        ("a link", &|| {
            private(&away, &old);
            symlink(&away, &file).unwrap();
        }),
        ("a directory", &|| fs::create_dir(&file).unwrap()),
        ("no file", &|| {}),
        ("another text", &|| private(&file, b"{")),
        ("another account", &|| private(&file, &other)),
        ("open rights", &|| {
            private(&file, &old);
            fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        }),
    ];
    for (kind, exchange) in kinds {
        let lock = honk_views::files::lock(&file).unwrap();
        let path = db.clone();
        let change =
            thread::spawn(move || Accounts::of(&path).change_password("anna", PASSWORD, NEW));
        // It reads the good file, and then waits for the lock.
        thread::sleep(Duration::from_secs(1));
        assert!(!change.is_finished(), "{kind}");
        fs::remove_file(&file).unwrap();
        exchange();
        drop(lock);
        let result = change.join().unwrap();
        assert!(result.is_err(), "{kind}: {result:?}");
        assert_eq!(fs::read(&tokens).unwrap(), old_tokens, "{kind}: there is no new token");
        if kind == "a link" {
            assert_eq!(fs::read(&away).unwrap(), old, "the file behind the link");
        }
        assert!(!dir.join("shop.honk.web-accounts.new").exists(), "{kind}");
        if fs::symlink_metadata(&file).is_ok_and(|data| data.is_dir()) {
            fs::remove_dir(&file).unwrap();
        } else {
            let _ = fs::remove_file(&file);
        }
        private(&file, &old);
    }
    let changed = Accounts::of(&db).change_password("anna", PASSWORD, NEW).unwrap();
    assert!(matches!(changed, Change::Done), "{changed:?}");
    assert!(Accounts::of(&db).open("anna", NEW).unwrap().is_some());
}
