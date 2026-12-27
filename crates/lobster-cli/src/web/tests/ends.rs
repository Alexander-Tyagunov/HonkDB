//! WEB-07, WEB-09: all that ends a session while its page is open and nobody touches it.

use lobster_core::{Field, Role, Type};

use super::*;

const NIGHT: i64 = 13 * 60 * 60;

impl Web {
    /// What an open page asks. It has no proof with it, and is not a use of the session.
    async fn check(&self, person: &Person) -> Answer {
        self.post("/api/challenge", &format!("Cookie: {}\r\n", person.cookie), "{}").await
    }

    /// Asks for a new proof with the key of the person. `head` goes out in addition to the cookie.
    async fn resume(&self, person: &Person, head: &str) -> Answer {
        let answer = self.check(person).await.json();
        let challenge = answer["challenge"].as_str().unwrap();
        let signature = hex(&person.browser.sign(&self.origin(), challenge));
        let body = json!({ "challenge": challenge, "signature": signature }).to_string();
        let head = format!("Cookie: {}\r\n{head}", person.cookie);
        self.post("/api/resume", &head, &body).await
    }

    fn change_role(&self, name: &str, role: &str) {
        self.change_token(name, "access", role);
    }

    /// Changes one member of a token in its file, as the owner could do it by hand.
    pub(super) fn change_token(&self, name: &str, member: &str, value: &str) {
        let file = self.dir.join("shop.lobster.users");
        let mut all: Json = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        let tokens = all["users"].as_array_mut().unwrap();
        let token = tokens.iter_mut().find(|token| token["name"] == name).unwrap();
        assert_ne!(token[member], value);
        // A user has one of the two.
        let user = token.as_object_mut().unwrap();
        user.retain(|name, _| !["access", "role"].contains(&name.as_str()));
        token[member] = value.into();
        // The server sees a new file by its number, also when the size and the time are the same.
        let next = self.dir.join("next");
        fs::write(&next, all.to_string()).unwrap();
        fs::set_permissions(&next, fs::Permissions::from_mode(0o600)).unwrap();
        fs::rename(next, file).unwrap();
    }
}

/// The computer sleeps, or somebody sets its time.
#[tokio::test(flavor = "multi_thread")]
async fn a_night_ends_a_session_by_each_clock() {
    let web = Web::start().await;
    let now = Some(0);
    for (steady, day) in [
        (Some(NIGHT), Some(NIGHT)),
        (Some(NIGHT), now),
        (now, Some(NIGHT)),
        (Some(NIGHT), Some(-NIGHT)),
        (None, now),
        (now, None),
    ] {
        web.hands.set(now, now);
        let anna = web.sign_in("anna").await;
        assert_eq!(web.check(&anna).await.status, 200);
        web.hands.set(steady, day);
        for path in ["/api/me", "/api/query", "/api/export", "/api/schema"] {
            let answer = web.call(&anna, path, &json!({ "query": "items" })).await;
            assert_eq!(answer.status, 401, "{path} {steady:?} {day:?}");
        }
        assert_eq!(web.check(&anna).await.status, 401, "{steady:?} {day:?}");
        // The clock is good again, and the session stays over.
        web.hands.set(now, now);
        assert_eq!(web.check(&anna).await.status, 401, "{steady:?} {day:?}");
    }
}

/// Each reason has the same answer, and ends the session for all requests.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_that_only_asks_sees_a_changed_account() {
    let web = Web::start().await;
    accounts::add(&web.db, "cleo", "read", 1, PASSWORD).unwrap();
    accounts::add(&web.db, "dan", "read", 1, PASSWORD).unwrap();
    let mut people = Vec::new();
    for name in ["anna", "bo", "cleo", "dan"] {
        let person = web.sign_in(name).await;
        assert_eq!(web.check(&person).await.status, 200, "{name}");
        people.push(person);
    }
    let [anna, bo, cleo, dan] = &people[..] else { panic!("four people") };

    accounts::remove(&web.db, "anna").unwrap();
    let account = web.check(anna).await;
    users::remove(&web.db, "bo").unwrap();
    let token = web.check(bo).await;
    web.change_role("cleo", "write");
    let role = web.check(cleo).await;
    let over = web.check(cleo).await;
    assert_eq!(web.check(dan).await.status, 200, "nothing changed for this person");
    web.change_role("dan", "admin");
    let admin = web.check(dan).await;

    for (kind, answer) in
        [("account", &account), ("token", &token), ("role", &role), ("admin", &admin)]
    {
        assert_eq!((answer.status, &answer.body), (401, &over.body), "{kind}");
        assert_eq!(answer.header("clear-site-data"), over.header("clear-site-data"), "{kind}");
    }
    web.change_role("cleo", "read");
    for person in &people {
        assert!(!web.is_signed_in(person).await, "the session does not come back");
    }
}

/// The page gives a kept text back only for the same value. A new account with an old name, and a new
/// password, have another one. The page also gets the age of its session.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_account_with_an_old_name_is_another_one() {
    let web = Web::start().await;
    let me = async |person: &Person| web.call(person, "/api/me", &json!({})).await.json();
    web.hands.set(Some(0), Some(0));
    let anna = web.sign_in("anna").await;
    let first = me(&anna).await;
    let text = first["account"].as_str().unwrap();
    assert_eq!(text.len(), 64);
    let file = fs::read_to_string(web.dir.join("shop.lobster.web-accounts")).unwrap();
    assert!(!file.contains(text), "the page gets no value of the file");
    let version = web.app_accounts.version("anna").unwrap().unwrap();
    assert!(file.contains(&version) && !first.to_string().contains(&version));
    assert_eq!(me(&web.sign_in("anna").await).await["account"], first["account"]);
    assert_ne!(me(&web.sign_in("bo").await).await["account"], first["account"]);
    assert!(first["age"].as_u64().unwrap() < 60, "{first}");
    web.hands.set(Some(0), Some(600));
    assert!((600..660).contains(&me(&anna).await["age"].as_u64().unwrap()));

    accounts::remove(&web.db, "anna").unwrap();
    accounts::add_as(&web.db, "anna", "write", 1, PASSWORD, true).unwrap();
    let second = me(&web.sign_in("anna").await).await;
    assert_eq!(second["name"], first["name"]);
    assert_ne!(second["account"], first["account"]);
}

/// A page has the data of Anna, and Cleo signs in at the same browser. The page then sends the cookie
/// of Cleo. The server refuses it also when the page has all secrets of Cleo.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_reads_and_writes_nothing_for_another_person() {
    let web = Web::start().await;
    accounts::add(&web.db, "cleo", "write", 1, PASSWORD).unwrap();
    let (anna, cleo) = (web.sign_in("anna").await, web.sign_in("cleo").await);
    let named = async |person: &Person| web.check(person).await.json()["session"].clone();
    assert_eq!(anna.session.len(), 64);
    for _ in 0..2 {
        assert_eq!(named(&anna).await, anna.session, "the value stays for the whole session");
    }
    assert_eq!(named(&cleo).await, cleo.session);
    let again = web.sign_in("anna").await;
    assert!(anna.session != cleo.session && anna.session != again.session);
    // The value must not tell the cookie, or the hash with which the server finds it.
    let (_, cookie) = anna.cookie.split_once('=').unwrap();
    assert!(anna.session != cookie && anna.session != token::hash(cookie));

    let mixed = cleo.head().replace(&cleo.session, &anna.session);
    let record = json!({ "name": "from the page of Anna" });
    let insert = json!({ "op": "insert", "collection": "items", "record": record });
    for (path, body) in [
        ("/api/me", json!({})),
        ("/api/query", json!({ "query": "items" })),
        ("/api/write", json!({ "changes": [insert] })),
        ("/api/sign-out", json!({})),
    ] {
        let answer = web.post(path, &mixed, &body.to_string()).await;
        assert_eq!(answer.status, 401, "{path}: {}", answer.body);
        assert_eq!(answer.header("clear-site-data"), None, "{path}: Cleo keeps the key");
    }
    assert!(web.is_signed_in(&cleo).await, "the old page does not end the new session");
    assert_eq!(web.rows(&cleo, "items").await, json!([]));

    // The page gets no new proof for Cleo either. A page that starts has no data and names nobody.
    for (session, expected) in [(&anna.session, 401), (&String::new(), 401), (&cleo.session, 200)] {
        let answer = web.resume(&cleo, &format!("X-Lobster-Session: {session}\r\n")).await;
        assert_eq!(answer.status, expected, "{session}: {}", answer.body);
    }
    let answer = web.resume(&cleo, "").await.json();
    assert_eq!(answer["session"], cleo.session);
    assert_eq!(answer["proof"].as_str().unwrap().len(), 64);
}

/// A database server that is busy or gone says nothing about the account.
#[tokio::test(flavor = "multi_thread")]
async fn a_failure_of_the_database_server_ends_no_session() {
    let web = Web::start().await;
    let anna = web.sign_in("anna").await;
    for (status, body, expected) in [
        ("503 Service Unavailable", "", 503),
        ("429 Too Many Requests", "", 429),
        ("500 Internal Server Error", "", 500),
        ("200 OK", "marker", 500),
        ("200 OK", r#"{"token":{"role":"marker"}}"#, 500),
        ("200 OK", r#"{"token":null}"#, 500),
    ] {
        web.answer_with(status, "", body);
        // The app uses an open connection again for a short time, and only new ones get this answer.
        tokio::time::sleep(Duration::from_millis(600)).await;
        let answer = web.check(&anna).await;
        assert_eq!(answer.status, expected, "{status} {body}: {}", answer.body);
        assert!(!answer.body.contains("challenge") && !answer.body.contains("marker"));
        assert_eq!(answer.header("clear-site-data"), None, "the page keeps its key");
    }
    *web.false_answer.text.lock().unwrap() = None;
    assert_eq!(web.check(&anna).await.status, 200);
    assert!(web.is_signed_in(&anna).await);
}

/// WEB-17: the owner changes the rule of a role, and the name of the role stays. A new request
/// follows the new rule at once. The page cannot see this change, so its session goes on.
#[tokio::test(flavor = "multi_thread")]
async fn a_request_follows_the_new_rule_of_a_role() {
    let role = |rule: &str| vec![Role { name: "sales".into(), rule: rule.into() }];
    let web = Web::start_of(program(), move |writer| {
        let fields = vec![Field::new("name", Type::String), Field::new("region", Type::String)];
        writer.create_collection("customers", fields)?;
        for (name, region) in [("Ada", "north"), ("Bea", "south")] {
            let record = json!({ "name": name, "region": region });
            writer.insert_json("customers", record.as_object().unwrap())?;
        }
        writer.set_roles(role("write customers where region = \"north\""))
    })
    .await;
    accounts::add(&web.db, "cleo", "sales", 1, PASSWORD).unwrap();
    let cleo = web.sign_in("cleo").await;
    let names = async || {
        let query = json!({ "query": "customers | select name" });
        web.call(&cleo, "/api/query", &query).await.json()["rows"].clone()
    };
    let insert = async |region: &str| {
        let record = json!({ "name": "new", "region": region });
        let insert = json!({ "op": "insert", "collection": "customers", "record": record });
        web.call(&cleo, "/api/write", &json!({ "changes": [insert], "dry_run": true })).await.status
    };
    assert_eq!(names().await, json!([["Ada"]]));
    assert_eq!(insert("north").await, 200);

    web.database
        .change(move |writer| writer.set_roles(role("read customers where region = \"south\"")))
        .unwrap();
    assert_eq!(names().await, json!([["Bea"]]));
    for region in ["north", "south"] {
        assert_eq!(insert(region).await, 403, "{region}");
    }
    let export = json!({ "query": "customers | select name", "kind": "csv", "name": "x" });
    let file = web.call(&cleo, "/api/export", &export).await;
    assert_eq!((file.status, &file.body[..]), (200, "name\nBea\n"));
    assert_eq!(web.check(&cleo).await.status, 200, "the name of the role is the same");
}
