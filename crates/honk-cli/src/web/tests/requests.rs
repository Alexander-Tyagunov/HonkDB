//! Requests from other pages, without a session, or for something that is not permitted.

use super::*;
use crate::web::pages::PAGES;
use crate::web::route::API;

/// Without a start page, `enter` is not there, and `home` says that there is none.
const OPEN: [&str; 5] =
    ["/api/sign-in", "/api/enter", "/api/home", "/api/challenge", "/api/resume"];

/// WEB-02, WEB-26: a cookie that somebody copied is not sufficient.
#[tokio::test(flavor = "multi_thread")]
async fn each_route_with_data_needs_a_cookie_and_a_proof() {
    let web = Web::start().await;
    let (anna, bo) = (web.sign_in("anna").await, web.sign_in("bo").await);
    let mut heads = [
        String::new(),
        anna.named(),
        format!("X-Honk-Session: {}\r\nX-Honk-Proof: {}\r\n", anna.session, anna.proof),
        format!("{}X-Honk-Proof: {}\r\n", anna.named(), bo.proof),
        String::new(),
        format!("Cookie: {}\r\nCookie: {}\r\n", anna.cookie, bo.cookie),
        format!("{0}X-Honk-Proof: {1}\r\n", anna.head(), bo.proof),
        anna.head().replace(&anna.cookie, &format!("honk={}", &anna.cookie[14..])),
        // Both secrets are good, but the page has no session, the one of Bo, or two of them.
        format!("Cookie: {}\r\nX-Honk-Proof: {}\r\n", anna.cookie, anna.proof),
        anna.head().replace(&anna.session, &bo.session),
        format!("{}X-Honk-Session: {}\r\n", anna.head(), bo.session),
    ];
    let mut open = Vec::new();
    for (path, _) in API {
        // A cookie from another program on this computer. This request ends the session.
        let other = web.sign_in("anna").await;
        heads[4] = format!("Cookie: {0}; {0}\r\nX-Honk-Proof: {1}\r\n", other.cookie, other.proof);
        for (i, head) in heads.iter().enumerate() {
            let answer = web.post(path, head, "{}").await;
            if OPEN.contains(&path) {
                open.push(path);
                // The cookie alone gives only a random text to sign.
                let is_random =
                    path == "/api/challenge" && answer.json().get("challenge").is_some();
                let is_nothing = || answer.json() == serde_json::json!({ "home": null, "here": 0 });
                assert!(
                    answer.status != 200 || is_random || path == "/api/home" && is_nothing(),
                    "{path} {head}: {}",
                    answer.body
                );
            } else {
                assert_eq!(answer.status, 401, "{path} {head}");
                let is_doubled = [4, 5].contains(&i);
                let expected = if is_doubled { "Another program" } else { "Sign in to continue." };
                let message = answer.json()["error"]["message"].to_string();
                assert!(message[1..].starts_with(expected), "{path} {head}: {message}");
            }
        }
    }
    open.dedup();
    assert_eq!(open, OPEN);
    assert!(web.is_signed_in(&anna).await);
}

/// WEB-10, WEB-11, WEB-12, WEB-13
#[tokio::test(flavor = "multi_thread")]
async fn a_request_from_another_page_is_refused() {
    let web = Web::start().await;
    let anna = web.sign_in("anna").await;
    let port = web.port;
    let (host, origin) = (web.host(), web.origin());
    let ours = format!("Origin: {origin}\r\n{}", anna.head());
    let local = format!("Origin: http://localhost:{port}\r\n");
    let with = |origin: &str| format!("Origin: {origin}\r\n{}", anna.head());
    let site = |value: &str| format!("{ours}Sec-Fetch-Site: {value}\r\n");
    for (path, _) in API {
        for (host, head) in [
            (host.as_str(), anna.head()),
            (&host, with("null")),
            (&host, with("http://evil.example")),
            (&host, with(&origin.replace("http", "https"))),
            (&host, with("http://127.0.0.1")),
            (&host, with(&format!("http://127.0.0.1:{}", port ^ 1))),
            (&host, with(&format!("{origin}.evil.example"))),
            (&host, format!("{ours}Origin: {origin}\r\n")),
            // Another name of this computer is another origin.
            (&host, local.clone()),
            (&host, site("cross-site")),
            (&host, site("same-site")),
            (&host, site("none")),
            (&host, format!("{ours}Host: {host}\r\n")),
            ("evil.example", ours.clone()),
            (&format!("evil.example:{port}"), with(&format!("http://evil.example:{port}"))),
            ("127.0.0.1", with("http://127.0.0.1")),
            ("127.0.0.1:1", with("http://127.0.0.1:1")),
        ] {
            let answer = web.raw(&request("POST", path, host, &head, "{}")).await;
            // hyper refuses two hosts or gives them to us, but nobody gets an answer with data.
            assert!(
                [400, 403, 421].contains(&answer.status),
                "{path} {host} {head}: {}",
                answer.status
            );
            assert!(answer.header("access-control-allow-origin").is_none());
        }
        let form = request("POST", path, &host, &ours, "{}");
        let form = form.replace("application/json", "text/plain");
        let form = form.replace("application/octet-stream", "text/plain");
        let answer = web.raw(&form).await;
        assert_eq!(answer.status, 415, "{path}: {}", answer.body);
    }
    // A name that changes to this address cannot read the pages. Neither can a preflight pass.
    let evil = format!("evil.example:{port}");
    let other = LABEL.replace('0', "1");
    for name in [
        &*evil,
        "",
        &format!("127.0.0.1:{port}"),
        &format!("localhost:{port}"),
        &format!("[::1]:{port}"),
        &format!("{other}.localhost:{port}"),
        &format!("x.{LABEL}.localhost:{port}"),
        &format!("{LABEL}.localhost"),
        &format!("{LABEL}.localhost.:{port}"),
    ] {
        for path in ["/", "/sw.js", "/api/me"] {
            let answer = web.raw(&request("GET", path, name, "", "")).await;
            assert_eq!(answer.status, 421, "{name}");
            assert_eq!(answer.header("clear-site-data"), Some("\"storage\""));
            let all = format!("{:?}{}", answer.headers, answer.body);
            assert!(!all.contains(LABEL), "the answer tells the correct address");
        }
    }
    let ask =
        format!("Origin: http://evil.example\r\n{}", "Access-Control-Request-Method: POST\r\n");
    let answer = web.raw(&request("OPTIONS", "/api/query", &host, &ask, "")).await;
    assert_eq!(answer.status, 403);
    assert!(answer.header("access-control-allow-origin").is_none());
    assert!(web.is_signed_in(&anna).await);
}

/// WEB-10: a link or an image can only send `GET`.
#[tokio::test(flavor = "multi_thread")]
async fn a_get_request_reaches_only_the_pages() {
    let web = Web::start().await;
    let anna = web.sign_in("anna").await;
    let host = web.host();
    let get = |path: &str| request("GET", path, &host, &anna.head(), "");
    for path in API.map(|(path, _)| path).iter().chain(&[
        "/app.js?x=1",
        "/../Cargo.toml",
        "//evil.example",
        "/%2e%2e/shop.honk",
        "/shop.honk.web-accounts",
        "/app.js/",
    ]) {
        assert_eq!(web.raw(&get(path)).await.status, 404, "{path}");
    }
    for page in &PAGES {
        assert_eq!(web.raw(&get(page.path)).await.status, 200);
    }
    for method in ["PUT", "DELETE", "PATCH", "HEAD", "TRACE"] {
        let answer = web.raw(&request(method, "/api/query", &host, &anna.head(), "")).await;
        assert_eq!(answer.status, 403, "{method}");
    }
}

/// WEB-14, WEB-16, WEB-20
#[tokio::test(flavor = "multi_thread")]
async fn all_answers_have_the_protection_of_the_browser() {
    let web = Web::start().await;
    let anna = web.sign_in("anna").await;
    let host = web.host();
    let mut answers = Vec::new();
    for path in ["/", "/app.js", "/app.css", "/nothing"] {
        answers.push(web.raw(&request("GET", path, &host, "", "")).await);
    }
    answers.push(web.raw(&request("GET", "/", "evil.example", "", "")).await);
    let pages = 3;
    answers.push(web.post("/api/me", "", "{}").await);
    answers.push(web.call(&anna, "/api/query", &json!({ "query": "items" })).await);
    answers.push(web.call(&anna, "/api/query", &json!({ "query": "nothing" })).await);
    for (i, answer) in answers.iter().enumerate() {
        let policy = answer.header("content-security-policy").unwrap();
        assert!(policy.starts_with("default-src 'none'; "));
        for part in ["object-src 'none'", "frame-ancestors 'none'", "base-uri 'none'"] {
            assert!(policy.contains(part), "{part}");
        }
        for wrong in ["unsafe", "*", "http", "data:"] {
            assert!(!policy.contains(wrong), "{wrong}");
        }
        for (name, value) in [
            ("x-content-type-options", "nosniff"),
            ("referrer-policy", "no-referrer"),
            ("cross-origin-opener-policy", "same-origin"),
            ("cross-origin-resource-policy", "same-origin"),
            ("cache-control", if i < pages { "no-cache" } else { "no-store" }),
        ] {
            assert_eq!(answer.header(name), Some(value), "{i} {name}");
        }
    }
    // An SVG has the name of its format as an address, and an image can run no script and load nothing.
    for page in PAGES.iter().filter(|page| page.kind.starts_with("text/")) {
        let text = String::from_utf8_lossy(page.content);
        for wrong in ["//cdn", "https://", "http://", "innerHTML", "document.write", "eval("] {
            assert!(!text.contains(wrong), "{} has {wrong}", page.path);
        }
    }
}

/// WEB-27: a program that had this port before could leave a worker, which would control our page.
#[tokio::test(flavor = "multi_thread")]
async fn there_is_no_service_worker() {
    let web = Web::start().await;
    let host = web.host();
    for path in ["/", "/app.js", "/sw.js"] {
        let ask = request("GET", path, &host, "Service-Worker: script\r\n", "");
        let answer = web.raw(&ask).await;
        assert_eq!(answer.status, 403);
        assert_eq!(answer.header("clear-site-data"), Some("\"storage\""));
    }
    // The page asks this first. Without a session, all that is stored goes away.
    let answer = web.post("/api/challenge", "", "{}").await;
    assert_eq!((answer.status, answer.header("clear-site-data")), (401, Some("\"storage\"")));
    // A page with a session keeps its key, also when a second one opens.
    let anna = web.sign_in("anna").await;
    let head = format!("Cookie: {}\r\n", anna.cookie);
    for _ in 0..2 {
        let answer = web.post("/api/challenge", &head, "{}").await;
        assert_eq!((answer.status, answer.header("clear-site-data")), (200, None));
    }
}

/// WEB-17: the server decides, and the web app adds only limits.
#[tokio::test(flavor = "multi_thread")]
async fn a_person_can_do_only_what_the_account_permits() {
    let web = Web::start().await;
    let (anna, bo) = (web.sign_in("anna").await, web.sign_in("bo").await);
    let insert = json!({ "op": "insert", "collection": "items", "record": { "name": "a" } });
    let write = json!({ "changes": [insert] });
    assert_eq!(web.call(&bo, "/api/write", &write).await.status, 403);
    assert_eq!(web.call(&bo, "/api/history", &json!({})).await.status, 403);
    assert_eq!(web.call(&anna, "/api/write", &write).await.status, 200);
    let history = web.call(&anna, "/api/history", &json!({})).await;
    assert!(history.body.contains("\"anna\""), "history {}", history.body);
    let rows = web.call(&bo, "/api/query", &json!({ "query": "items | select name" })).await;
    assert!(rows.body.contains("\"a\""), "{}", rows.body);
    assert_eq!(web.call(&bo, "/api/describe", &json!({})).await.status, 200);

    for op in [
        "purge",
        "set_roles",
        "set_triggers",
        "set_schedules",
        "set_role",
        "set_trigger",
        "set_schedule",
        "run_schedule",
        "keep_history",
        "remove_history",
        "set_time_zone",
        "set_numbers",
        "",
        "Insert",
    ] {
        let list = json!({ "changes": [insert, { "op": op, "collection": "items", "id": 1 }] });
        assert_eq!(web.call(&anna, "/api/write", &list).await.status, 403, "{op}");
    }
    // Only the owner can use an old name again, and only with the command.
    let mut create = json!({ "op": "create_collection", "collection": "bills",
        "fields": [{ "name": "total", "type": "decimal" }] });
    for names in [json!(["bills"]), json!([]), Json::Null] {
        create["reuse_names"] = names;
        let answer = web.call(&anna, "/api/write", &json!({ "changes": [create] })).await;
        assert_eq!(answer.status, 403, "{}", answer.body);
        assert!(answer.body.contains("Use the honk command"), "{}", answer.body);
    }
    // The server must see the same operation that this program checked.
    let two = r#"{"changes": [{"op": "purge", "op": "delete", "collection": "items", "id": 1}]}"#;
    let answer = web.post("/api/write", &anna.head(), two).await;
    assert_eq!(answer.status, 400, "{}", answer.body);
    let history = web.call(&anna, "/api/history", &json!({ "collection": "items", "id": 1 })).await;
    assert_eq!(history.json()["changes"].as_array().unwrap().len(), 1, "{}", history.body);
    for wrong in ["", "[]", "1", "{\"changes\": 1}", "{", "\u{0}"] {
        assert_eq!(web.post("/api/write", &anna.head(), wrong).await.status, 400, "{wrong}");
    }
}

/// WEB-21, SRV-15
#[tokio::test(flavor = "multi_thread")]
async fn a_large_or_slow_request_ends() {
    let web = Web::start().await;
    let anna = web.sign_in("anna").await;
    let large = "x".repeat(5000);
    assert_eq!(web.post("/api/sign-in", "", &large).await.status, 413);
    assert_eq!(web.post("/api/query", &anna.head(), &"x".repeat(65 << 10)).await.status, 413);
    // A small text with very many values.
    let many = format!("{{\"changes\": [{}1]}}", "1,".repeat(300_000));
    assert_eq!(web.post("/api/write", &anna.head(), &many).await.status, 413);
    let host = web.host();
    let head = format!("Origin: {}\r\n{}", web.origin(), anna.head());
    let whole = request("POST", "/api/query", &host, &head, "{}");
    let cut = whole.replace("Content-Length: 2", "Content-Length: 9");
    assert_eq!(web.raw(&cut).await.status, 408);
    let endless = whole.replace("Content-Length: 2", "Transfer-Encoding: chunked");
    let endless =
        endless.replace("\r\n\r\n{}", &format!("\r\n\r\n11170\r\n{}", "y".repeat(70_000)));
    assert_eq!(web.raw(&endless).await.status, 413);
    let long = request("GET", "/", &host, &format!("X: {}\r\n", "z".repeat(20 << 10)), "");
    assert!([0, 400, 431].contains(&web.raw(&long).await.status));
    assert!(web.is_signed_in(&anna).await);
}
