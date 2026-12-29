//! The findings of the security review of the first version. Each test failed before its correction.

#[cfg(unix)]
use std::os::unix::fs::symlink;
use std::time::Instant;

use super::*;

impl Web {
    /// Sends the head and one byte of the body, waits for `meanwhile`, and sends the rest.
    pub(super) async fn slowly(
        &self,
        person: &Person,
        path: &str,
        body: &impl ToString,
        meanwhile: impl Future<Output = ()>,
    ) -> Answer {
        let origin = self.origin();
        let head = format!("Origin: {origin}\r\n{}", person.head());
        let text = request("POST", path, &self.host(), &head, &body.to_string());
        let start = text.find("\r\n\r\n").unwrap() + 5;
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).await.unwrap();
        stream.write_all(&text.as_bytes()[..start]).await.unwrap();
        // The server now looks at the session, and then waits for the body.
        tokio::time::sleep(Duration::from_millis(100)).await;
        meanwhile.await;
        let _ = stream.write_all(&text.as_bytes()[start..]).await;
        let mut bytes = Vec::new();
        let _ = stream.read_to_end(&mut bytes).await;
        read(&bytes)
    }

    async fn count(&self, person: &Person) -> u64 {
        let query = json!({ "query": "items | agg n = count()" });
        let answer = self.call(person, "/api/query", &query).await;
        answer.json()["rows"][0][0].to_string().trim_matches('"').parse().unwrap()
    }
}

fn insert() -> Json {
    json!({ "changes": [{ "op": "insert", "collection": "items", "record": { "name": "late" } }] })
}

/// WEB-09: a request that starts before the end of a session and arrives after it.
#[tokio::test(flavor = "multi_thread")]
async fn a_slow_write_does_not_outlive_its_session() {
    let web = Web::start().await;
    let bo = web.sign_in("bo").await;
    let (new, late) = ("a completely new sentence", insert());

    let anna = web.sign_in("anna").await;
    let answer = web.slowly(&anna, "/api/write", &late, async {}).await;
    assert_eq!((answer.status, web.count(&bo).await), (200, 1), "{}", answer.body);

    let answer = web.slowly(&anna, "/api/write", &late, async {
        assert_eq!(web.call(&anna, "/api/sign-out", &json!({})).await.status, 200);
    });
    assert_eq!((answer.await.status, web.count(&bo).await), (401, 1), "sign-out");

    let (one, two) = (web.sign_in("anna").await, web.sign_in("anna").await);
    let answer = web.slowly(&one, "/api/write", &late, async {
        let body = json!({ "old": PASSWORD, "new": new });
        assert_eq!(web.call(&two, "/api/password", &body).await.status, 200);
    });
    assert_eq!((answer.await.status, web.count(&bo).await), (401, 1), "new password");

    accounts::add(&web.db, "cleo", "write", 1, PASSWORD).unwrap();
    let cleo = web.sign_in("cleo").await;
    let answer = web.slowly(&cleo, "/api/write", &late, async {
        users::remove(&web.db, "cleo").unwrap();
    });
    assert_eq!((answer.await.status, web.count(&bo).await), (401, 1), "removed token");
}

/// WEB-09: the answer of a long query comes after the end of the session.
#[tokio::test(flavor = "multi_thread")]
async fn a_slow_answer_does_not_go_to_a_person_who_signed_out() {
    let web = Web::start().await;
    let anna = web.sign_in("anna").await;
    // The connections of the sign-in end.
    tokio::time::sleep(Duration::from_millis(700)).await;
    web.delay.store(500, Ordering::Relaxed);
    let query = json!({ "query": "items" });
    let answer = web.call(&anna, "/api/query", &query);
    let sign_out = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        web.call(&anna, "/api/sign-out", &json!({})).await.status
    };
    let (answer, status) = tokio::join!(answer, sign_out);
    assert_eq!((status, answer.status), (200, 401), "{}", answer.body);
}

/// WEB-05: one program invents names all the time, and a person signs in at a new browser.
#[tokio::test(flavor = "multi_thread")]
async fn invented_names_do_not_stop_a_new_browser() {
    let web = Arc::new(Web::start().await);
    let mut flood = JoinSet::new();
    for i in 0..24 {
        let web = Arc::clone(&web);
        flood.spawn(async move {
            for n in 0..u32::MAX {
                web.try_sign_in(&format!("n{i}-{n}"), PASSWORD, "").await;
            }
        });
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    for _ in 0..30 {
        let (answer, _) = web.try_sign_in("anna", PASSWORD, "").await;
        assert_eq!(answer.status, 200, "{}", answer.body);
    }
}

/// SRV-15: connections without a session do not take the places of the others.
#[tokio::test(flavor = "multi_thread")]
async fn idle_connections_do_not_stop_a_person_who_is_signed_in() {
    let web = Web::start().await;
    let anna = web.sign_in("anna").await;
    // A browser keeps its connection.
    let head = format!("Origin: {}\r\n{}", web.origin(), anna.head());
    let me = request("POST", "/api/me", &web.host(), &head, "{}");
    let me = me.replace("Connection: close\r\n", "");
    let mut own = TcpStream::connect(("127.0.0.1", web.port)).await.unwrap();
    let mut ask = async || {
        own.write_all(me.as_bytes()).await.unwrap();
        let mut bytes = [0; 4096];
        let size = own.read(&mut bytes).await.unwrap();
        read(&bytes[..size]).status
    };
    assert_eq!(ask().await, 200);
    let mut idle = Vec::new();
    for i in 0..600 {
        idle.push(TcpStream::connect(("127.0.0.1", web.port)).await.unwrap());
        // In a test, a connection without a request ends after one second.
        if i % 50 == 0 {
            assert_eq!(ask().await, 200, "{i}");
        }
    }
    let start = Instant::now();
    assert_eq!(ask().await, 200, "its connection stays");
    assert!(web.is_signed_in(&anna).await, "a new connection");
    assert_eq!(web.raw(&request("GET", "/", &web.host(), "", "")).await.status, 200);
    assert!(start.elapsed() < Duration::from_millis(500), "{:?}", start.elapsed());
}

/// WEB-18: the rights of the accounts file change while the server runs.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn an_open_accounts_file_refuses_everybody() {
    let web = Web::start().await;
    let anna = web.sign_in("anna").await;
    let file = web.dir.join("shop.honk.web-accounts");
    let me = async || web.call(&anna, "/api/me", &json!({})).await.status;
    for mode in [0o640, 0o604, 0o620] {
        fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
        assert_eq!(me().await, 500, "{mode:o}");
        assert_eq!(web.try_sign_in("anna", PASSWORD, "").await.0.status, 500);
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(me().await, 200);
    }
    // Another kind of file in its place.
    let real = web.dir.join("real");
    fs::rename(&file, &real).unwrap();
    symlink(&real, &file).unwrap();
    assert_eq!(me().await, 500, "a link");
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(me().await, 500, "a directory");
}
