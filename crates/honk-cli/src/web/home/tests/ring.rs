//! The key ring at the start page.

use std::sync::Arc;

use super::super::ring::Joined;
use super::*;
use crate::ring::file::{self, Entry, Of, Ring};
use crate::ring::keys::Keys;
use crate::test_dir::TestDir;
use crate::token::hash;
use crate::web::identity::Server;

const PASSWORD: &str = "a password of a key ring 1";

/// Two databases of one key ring, and their tokens. No server answers.
fn start(dir: &TestDir) -> (All, [String; 2]) {
    let path = dir.join("ring").join("keys");
    let (mut ring, opener) = Ring::new(PASSWORD).unwrap();
    let [(first, one), (second, two)] = NAMES.map(|name| {
        let of = Of {
            address: format!("unix:/run/{name}"),
            name: Some("ada".into()),
            computer: "laptop".into(),
            certificate: None,
        };
        let keys = Keys::new().unwrap();
        ring.entries.push(Entry::new(of.clone(), &keys, &opener).unwrap());
        let server = Server::socket(dir.join(name)).unwrap();
        (Way::Joined(Arc::new(Joined::new(path.clone(), of, server))), keys.token.to_string())
    });
    file::save(&path, None, &ring).unwrap();
    (All::with([first, second], None), [one, two])
}

impl All {
    async fn unlock(&self, person: &Person, password: &str) -> Answer {
        self.post("/api/unlock", &person.head, &json!({ "password": password })).await
    }

    fn has_tokens(&self) -> bool {
        !self.home.lock().0.tokens.is_empty()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn one_password_gives_each_database_only_its_own_token() {
    let dir = TestDir::new("home-ring");
    let (all, tokens) = start(&dir);
    let person = all.sign_in().await;
    let secret = new_secret();
    assert_eq!(all.open(&person, 0, &hash(&secret)).await.status, 423);
    let wrong = all.unlock(&person, "another password 1").await;
    assert_eq!((wrong.status, all.has_tokens()), (400, false), "{}", wrong.body);
    assert_eq!(all.unlock(&person, PASSWORD).await.status, 200);
    for (at, token) in tokens.iter().enumerate() {
        let secret = new_secret();
        let answer = all.open(&person, at, &hash(&secret)).await;
        assert_eq!(answer.status, 200, "{}", answer.body);
        assert!(!answer.body.contains("hnk_"), "no page gets a token");
        let code = answer.json()["code"].as_str().unwrap().to_owned();
        let given = all.dbs[at].link.take(code, secret).await.unwrap();
        assert_eq!(given.token.as_ref().map(|token| token.0.as_str()), Some(token.as_str()));
        assert!(!format!("{given:?}").contains("hnk_"));
    }
    // Another browser types it too, and an end closes only its own sign-in.
    let other = all.sign_in().await;
    assert_eq!(all.open(&other, 0, &hash(&new_secret())).await.status, 423);
    assert_eq!(all.unlock(&other, PASSWORD).await.status, 200);
    assert_eq!(all.post("/api/sign-out", &other.head, &json!({})).await.status, 200);
    assert_eq!(all.home.lock().0.tokens.len(), 1);
    // The time ends it too.
    all.later(IDLE.as_secs() + 60);
    all.home.sweep();
    assert!(!all.has_tokens());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_ring_opens_nothing_and_a_change_needs_the_password() {
    let dir = TestDir::new("home-ring-changed");
    let (all, _) = start(&dir);
    let person = all.sign_in().await;
    assert_eq!(all.unlock(&person, PASSWORD).await.status, 200);
    let order = json!({ "op": "remove", "name": "bo" });
    for (password, reason) in [
        (Json::Null, "needs the password"),
        ("x".repeat(300).into(), "needs the password"),
        ("another password 1".into(), "is wrong"),
    ] {
        let body = json!({ "database": 0, "order": order, "password": password });
        let answer = all.post("/api/change-user", &person.head, &body).await;
        assert_eq!(answer.status, 400);
        assert!(answer.body.contains(reason), "{}", answer.body);
    }
    // With it, the request goes to the server, which is not there.
    let body = json!({ "database": 0, "order": order, "password": PASSWORD });
    assert_eq!(all.post("/api/change-user", &person.head, &body).await.status, 502);

    // The entry of another server or user is not the one from the start.
    let path = dir.join("ring").join("keys");
    let ring = file::load(&path).unwrap().unwrap();
    let opener = ring.open(&path, PASSWORD, true).unwrap();
    let mut new = ring.clone();
    for entry in &mut new.entries {
        let of = Of { name: Some("eve".into()), ..entry.of.clone() };
        entry.set_of(of, &opener).unwrap();
    }
    file::save(&path, Some(&ring), &new).unwrap();
    let person = all.sign_in().await;
    let answer = all.unlock(&person, PASSWORD).await;
    assert_eq!(answer.status, 400);
    assert!(answer.body.contains("key ring changed"), "{}", answer.body);
}
