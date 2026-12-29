//! Accounts, passwords and sessions.

use std::time::Instant;

use super::*;
use crate::web::accounts::{Change, Command};
use crate::web::secret::ServerToken;

/// WEB-07, WEB-08, WEB-18
#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_gives_new_secrets_and_no_token() {
    let web = Web::start().await;
    let old = format!("honk-{}={}", web.port, "a".repeat(64));
    let (answer, _) = web.try_sign_in(" Anna ", PASSWORD, &format!("Cookie: {old}\r\n")).await;
    assert_eq!(answer.status, 200);
    assert!(!answer.body.contains("hnk_"));
    let cookies = &answer.headers["set-cookie"];
    assert_eq!(cookies.len(), 2);
    let start = format!("honk-{}=", web.port);
    assert!(cookies[0].starts_with(&start) && !cookies[0].contains(&"a".repeat(64)));
    assert_eq!(cookies[0].split(';').next().unwrap().len(), start.len() + 64);
    for cookie in cookies {
        assert!(cookie.contains("; Path=/; HttpOnly; SameSite=Strict"), "{cookie}");
        assert!(!cookie.contains("Domain"));
    }
    let proof = answer.json()["proof"].as_str().unwrap().to_owned();
    let fixed = format!("Cookie: {old}\r\nX-Honk-Proof: {proof}\r\n");
    assert_eq!(web.post("/api/me", &fixed, "{}").await.status, 401);

    let tls = Site::new(443, None);
    let cookie = tls.session_cookie("x").unwrap();
    let expected = "__Host-honk-443=x; Path=/; HttpOnly; SameSite=Strict; Secure";
    assert_eq!(cookie.to_str().unwrap(), expected);
}

/// WEB-26: the page loads again.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_that_loads_again_needs_the_key_of_the_browser() {
    let web = Web::start().await;
    let (anna, bo) = (web.sign_in("anna").await, web.sign_in("bo").await);
    let head = format!("Cookie: {}\r\n", anna.cookie);
    let challenge = async || {
        let answer = web.post("/api/challenge", &head, "{}").await;
        answer.json()["challenge"].as_str().unwrap().to_owned()
    };
    let resume = async |head: &str, text: &str, signature: Vec<u8>| {
        let body = json!({ "challenge": text, "signature": hex(&signature) }).to_string();
        web.post("/api/resume", head, &body).await
    };
    let text = challenge().await;
    let signature = anna.browser.sign(&web.origin(), &text);
    let other = format!("Cookie: {}\r\n", bo.cookie);
    assert_eq!(resume(&other, &text, signature.clone()).await.status, 401, "another session");
    let answer = resume(&head, &text, signature.clone()).await;
    let proof = answer.json()["proof"].as_str().unwrap().to_owned();
    assert_eq!(resume(&head, &text, signature).await.status, 401, "a second time");
    let again = Person { proof, ..anna };
    assert!(web.is_signed_in(&again).await);
    let text = challenge().await;
    let signature = bo.browser.sign(&web.origin(), &text);
    assert_eq!(resume(&head, &text, signature).await.status, 401, "the key of another browser");
    let text = challenge().await;
    let signature = again.browser.sign("http://localhost:1", &text);
    assert_eq!(resume(&head, &text, signature).await.status, 401, "another origin");
}

/// WEB-09
#[tokio::test(flavor = "multi_thread")]
async fn a_session_ends_on_the_server() {
    let web = Web::start().await;
    let (one, two, bo) =
        (web.sign_in("anna").await, web.sign_in("anna").await, web.sign_in("bo").await);
    let answer = web.call(&one, "/api/sign-out", &json!({})).await;
    assert_eq!(answer.header("clear-site-data"), Some("\"storage\""));
    assert!(answer.headers["set-cookie"][0].contains("Max-Age=0"));
    assert!(!web.is_signed_in(&one).await);
    assert!(web.is_signed_in(&two).await);

    let three = web.sign_in("anna").await;
    let new = "a completely new sentence";
    let change = |old: &str, new: &str| json!({ "old": old, "new": new });
    for (old, new) in [("wrong password 1", new), (PASSWORD, "short"), (PASSWORD, "anna anna anna")]
    {
        assert_eq!(web.call(&two, "/api/password", &change(old, new)).await.status, 400);
    }
    assert!(web.is_signed_in(&three).await);
    assert_eq!(web.call(&two, "/api/password", &change(PASSWORD, new)).await.status, 200);
    assert!(!web.is_signed_in(&two).await);
    assert!(!web.is_signed_in(&three).await);
    assert_eq!(web.try_sign_in("anna", PASSWORD, "").await.0.status, 401);
    let (answer, _) = web.try_sign_in("anna", new, "").await;
    assert_eq!(answer.status, 200);
    assert!(web.is_signed_in(&bo).await);

    // The owner removes only the token at the server. The next request with data ends the session.
    users::remove(&web.db, "bo").unwrap();
    assert_eq!(web.call(&bo, "/api/query", &json!({ "query": "items" })).await.status, 401);
    assert!(!web.is_signed_in(&bo).await);
    accounts::add(&web.db, "cleo", "read", 1, PASSWORD).unwrap();
    let cleo = web.sign_in("cleo").await;
    accounts::run(Command::Remove { db: web.db.clone(), name: "cleo".into() }).unwrap();
    assert!(!web.is_signed_in(&cleo).await);
    assert!(users::remove(&web.db, "cleo").is_err(), "the token is gone too");
}

/// WEB-09, WEB-18: a new password also gives a new token.
#[tokio::test(flavor = "multi_thread")]
async fn an_old_copy_of_the_accounts_is_useless_after_a_new_password() {
    let web = Web::start().await;
    let [tokens, all] =
        ["users", "web-accounts"].map(|end| web.dir.join(format!("shop.honk.{end}")));
    let is_valid =
        |token: &ServerToken| users::Users::of(&web.db).find(token.expose()).unwrap().is_some();
    let count = || {
        let file: Json = serde_json::from_slice(&fs::read(&tokens).unwrap()).unwrap();
        let users = file["users"].as_array().unwrap();
        let anna = users.iter().find(|user| user["name"] == "anna").unwrap();
        anna["keys"].as_array().unwrap().len()
    };
    let open = |password: &str| Accounts::of(&web.db).open("anna", password).unwrap();
    let new = "a completely new sentence";
    let (_, old) = open(PASSWORD).unwrap();
    let old_accounts = fs::read(&all).unwrap();

    // The program stops after step 1: the old password works, and the sign-in removes the rest.
    users::add_next(&web.db, "anna", old.expose(), "hnk_nobody_has_this").unwrap();
    assert_eq!(count(), 2);
    web.sign_in("anna").await;
    assert_eq!(count(), 1);
    assert!(is_valid(&old));

    let anna = web.sign_in("anna").await;
    let body = json!({ "old": PASSWORD, "new": new });
    let answer = web.call(&anna, "/api/password", &body).await;
    assert_eq!(answer.json(), json!({ "changed": true, "complete": true }));
    let (_, next) = open(new).unwrap();
    assert!(open(PASSWORD).is_none() && is_valid(&next) && !is_valid(&old));
    assert_eq!(count(), 1);

    // It stops after step 2: the new password works, and its sign-in removes the old token.
    let mut file: Json = serde_json::from_slice(&fs::read(&tokens).unwrap()).unwrap();
    let list = file["users"].as_array_mut().unwrap();
    let anna = list.iter_mut().find(|user| user["name"] == "anna").unwrap();
    let mut key = anna["keys"][0].clone();
    key["sha256"] = token::hash(old.expose()).into();
    anna["keys"].as_array_mut().unwrap().push(key);
    fs::write(&tokens, file.to_string()).unwrap();
    assert!(is_valid(&old) && is_valid(&next));
    assert_eq!(web.try_sign_in("anna", new, "").await.0.status, 200);
    assert!(!is_valid(&old) && is_valid(&next));

    // Somebody brings the old file back. The old password opens it, but the server refuses.
    fs::write(&all, old_accounts).unwrap();
    assert!(open(PASSWORD).is_some());
    assert_eq!(web.try_sign_in("anna", PASSWORD, "").await.0.status, 401);
}

/// WEB-04
#[tokio::test(flavor = "multi_thread")]
async fn an_unknown_name_looks_like_a_wrong_password() {
    let web = Web::start().await;
    let (wrong, _) = web.try_sign_in("anna", "a wrong password", "").await;
    let (unknown, _) = web.try_sign_in("nobody", PASSWORD, "").await;
    let (strange, _) = web.try_sign_in("a\r\nb: c", PASSWORD, "").await;
    assert_eq!((wrong.status, &wrong.body), (unknown.status, &unknown.body));
    assert_eq!((wrong.status, &wrong.body), (strange.status, &strange.body));
    assert!(!wrong.headers.contains_key("set-cookie"));

    // The two names take turns, so that other work on the computer slows both.
    let mut times = [Vec::new(), Vec::new()];
    for _ in 0..151 {
        for (name, times) in ["anna", "nobody"].iter().zip(&mut times) {
            let start = Instant::now();
            assert!(web.app_accounts.open(name, "a wrong password").unwrap().is_none());
            times.push(start.elapsed().as_secs_f64());
        }
    }
    let [anna, nobody] = times.map(|mut times| {
        times.sort_by(f64::total_cmp);
        times[times.len() / 2]
    });
    let ratio = anna / nobody;
    assert!((0.7..1.4).contains(&ratio), "{ratio}");
}

/// WEB-05
#[tokio::test(flavor = "multi_thread")]
async fn a_stranger_who_guesses_does_not_stop_the_person() {
    let web = Web::start().await;
    let anna = web.sign_in("anna").await;
    let mut last = 0;
    for _ in 0..12 {
        last = web.try_sign_in("anna", "a wrong password", "").await.0.status;
    }
    assert_eq!(last, 429);
    let (answer, _) = web.try_sign_in("anna", PASSWORD, "").await;
    assert_eq!(answer.status, 429, "the correct password also waits in a new browser");
    assert!(answer.header("retry-after").unwrap().parse::<u32>().unwrap() <= 61);
    let known = format!("Cookie: {}\r\n", anna.known);
    assert_eq!(web.try_sign_in("anna", PASSWORD, &known).await.0.status, 200);
    // The cookie of one name does not help to guess another one.
    let mut last = 0;
    for _ in 0..12 {
        last = web.try_sign_in("bo", "a wrong password", &known).await.0.status;
    }
    assert_eq!(last, 429);
}

/// WEB-03: many sign-ins at the same time cannot take all processors.
#[tokio::test(flavor = "multi_thread")]
async fn only_some_checks_of_passwords_run_at_one_time() {
    let web = Arc::new(Web::start().await);
    let anna = web.sign_in("anna").await;
    let known = format!("Cookie: {}\r\n", anna.known);
    let mut tries = JoinSet::new();
    // `api::tests` has a test of the number of checks.
    for i in 0..100 {
        let web = Arc::clone(&web);
        tries.spawn(async move { web.try_sign_in(&format!("n{i}"), PASSWORD, "").await.0.status });
    }
    let start = Instant::now();
    let person = web.try_sign_in("anna", PASSWORD, &known).await.0.status;
    assert_eq!(person, 200, "a known browser has its own places");
    assert!(start.elapsed() < Duration::from_secs(5));
    let mut counts = HashMap::new();
    while let Some(status) = tries.join_next().await {
        *counts.entry(status.unwrap()).or_insert(0) += 1;
    }
    assert_eq!(counts.values().sum::<usize>(), 100);
    assert!(counts.keys().all(|status| [401, 503].contains(status)), "{counts:?}");
}

/// The account of `honk web-view ssh://HOST`.
#[test]
fn an_account_in_the_memory_opens_only_with_its_password_and_never_changes() {
    let token = ServerToken::new("hnk_marker".to_owned().into()).unwrap();
    let all = Accounts::held("web-view", &token, PASSWORD).unwrap();
    let (version, found) = all.open("web-view", PASSWORD).unwrap().unwrap();
    assert_eq!(found.expose(), "hnk_marker");
    assert_eq!(all.version("web-view").unwrap(), Some(version.clone()));
    all.tidy("web-view", &version, &found).unwrap();
    for (name, password) in [("web-view", "another password"), ("anna", PASSWORD)] {
        assert!(all.open(name, password).unwrap().is_none(), "{name}");
    }
    let changed = all.change_password("web-view", PASSWORD, "another password").unwrap();
    assert!(matches!(changed, Change::Fixed), "{changed:?}");
}

/// WEB-03, WEB-06, WEB-18
#[test]
fn the_accounts_file_has_no_secret_that_somebody_can_use() {
    let dir = new_dir();
    let db = dir.join("shop.honk");
    Database::create(&db).unwrap();
    let all = Accounts::of(&db);
    assert_eq!(all.check().unwrap(), 0);
    assert!(all.open("admin", "admin").unwrap().is_none(), "there is no first account");
    for (name, role, password) in [
        ("anna", "admin", PASSWORD),
        ("anna", "read", "short"),
        ("anna", "read", "aaaaaaaaaaaaaaaaaaaa"),
        ("anna", "read", "my name is Anna"),
        ("a b", "read", PASSWORD),
    ] {
        assert!(accounts::add(&db, name, role, 1, password).is_err(), "{name} {role} {password}");
    }
    accounts::add(&db, "Anna", "read", 1, PASSWORD).unwrap();
    accounts::add(&db, "bo", "read", 1, PASSWORD).unwrap();
    assert!(accounts::add(&db, "ANNA", "read", 1, PASSWORD).is_err(), "the same name");
    let file = dir.join("shop.honk.web-accounts");
    #[cfg(unix)]
    {
        let mode = fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let text = fs::read_to_string(&file).unwrap();
    assert!(!text.contains("hnk_") && !text.contains(PASSWORD));

    let mut data: Json = serde_json::from_str(&text).unwrap();
    let list = data["accounts"].as_array_mut().unwrap();
    for part in ["salt", "nonce", "sealed", "version"] {
        assert_ne!(list[0][part], list[1][part], "{part}");
    }
    let (_, token) = all.open("anna", PASSWORD).unwrap().unwrap();
    assert!(token.expose().starts_with("hnk_"));
    assert_eq!(format!("{token:?}"), "ServerToken(hidden)");

    // Somebody who can change the file cannot give the token of one person to another one.
    let changed = |change: &dyn Fn(&mut Vec<Json>)| {
        let mut data = serde_json::from_str::<Json>(&text).unwrap();
        change(data["accounts"].as_array_mut().unwrap());
        fs::remove_file(&file).unwrap();
        fs::write(&file, data.to_string()).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        Accounts::of(&db)
    };
    let swapped = changed(&|list| {
        let name = list[0]["name"].take();
        list[0]["name"] = list[1]["name"].take();
        list[1]["name"] = name;
    });
    assert!(swapped.open("anna", PASSWORD).unwrap().is_none());
    let version = changed(&|list| list[0]["version"] = "00".into());
    assert!(version.open("anna", PASSWORD).unwrap().is_none());
    let memory = changed(&|list| list[0]["work"]["memory_kib"] = 4_000_000_000_u32.into());
    assert!(memory.open("anna", PASSWORD).is_err());
    let cheap = changed(&|list| list[0]["work"]["passes"] = 0.into());
    assert!(cheap.open("anna", PASSWORD).is_err());
    let endless = changed(&|list| list[0]["work"]["passes"] = 4_000_000_000_u32.into());
    assert!(endless.open("anna", PASSWORD).is_err());
    let short = changed(&|list| list[0]["sealed"] = "00".into());
    assert!(short.open("anna", PASSWORD).unwrap().is_none());

    #[cfg(unix)]
    {
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(Accounts::of(&db).check().unwrap_err().to_string().contains("chmod 600"));
    }
}
