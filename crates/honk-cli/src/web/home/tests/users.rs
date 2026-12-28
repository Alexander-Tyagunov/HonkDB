//! The users of the databases, at the start page.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::bail;

use super::super::message::{Found, FoundRole};
use super::*;
use crate::test_dir::TestDir;
use crate::users::orders::{Order, list};
use crate::users::{Knowledge, Role};

/// The roles of a database, without the database.
struct Kept(Mutex<Vec<(String, bool)>>);

impl Roles for Kept {
    fn find(&self) -> anyhow::Result<Found> {
        let roles = self.0.lock().unwrap();
        let role = |(name, is_broken): &(String, bool)| FoundRole {
            name: name.clone(),
            rule: "can read orders".into(),
            is_broken: *is_broken,
        };
        Ok(Found {
            roles: roles.iter().map(role).collect(),
            collections: vec!["orders".into()],
            memory: None,
        })
    }

    fn add(&self, name: &str, _rule: &str) -> anyhow::Result<()> {
        let mut roles = self.0.lock().unwrap();
        if roles.iter().any(|(other, _)| other == name) {
            bail!("there is a role \u{202e}{name}");
        }
        roles.push((name.to_owned(), false));
        Ok(())
    }
}

/// The first database is a file here, and this page has only a token for the second one.
fn start(dir: &TestDir) -> (All, PathBuf) {
    let file = dir.join("shop.honk");
    // The users need only its place.
    std::fs::write(&file, "").unwrap();
    let kept = Kept(Mutex::new(vec![("sales".into(), false), ("old".into(), true)]));
    let kept: Arc<dyn Roles> = Arc::new(kept);
    (All::with([Way::File(file.clone()), Way::Token], Some(&kept)), file)
}

fn admin(file: &Path) {
    let order = Order::Add {
        name: "boss".into(),
        person: true,
        role: "admin".into(),
        knowledge: Knowledge::Add,
        days: None,
        again: false,
    };
    order.run(file).unwrap();
}

fn new_app(name: &str, role: &str) -> Json {
    json!({ "op": "add", "name": name, "role": role, "days": 30 })
}

impl All {
    async fn change(&self, person: &Person, database: usize, order: Json) -> Answer {
        let body = json!({ "database": database, "order": order });
        self.post("/api/change-user", &person.head, &body).await
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_makes_changes_and_removes_a_user() {
    let dir = TestDir::new("home-users");
    let (all, file) = start(&dir);
    let person = all.sign_in().await;
    let made = all.change(&person, 0, new_app("report", "sales")).await;
    assert_eq!(made.status, 200, "{}", made.body);
    let token = made.json()["token"].as_str().unwrap().to_owned();
    assert!(token.starts_with("hnk_"));

    let found = all.post("/api/users", &person.head, &json!({ "database": 0 })).await;
    assert!(!found.body.contains(&token), "nobody reads a token again");
    let found = found.json();
    assert_eq!(found["users"][0]["database_role"], "sales");
    assert_eq!(
        (&found["roles"][1]["is_broken"], &found["collections"][0]),
        (&json!(true), &json!("orders"))
    );

    let order = json!({ "op": "change", "name": "report", "role": "read" });
    assert_eq!(all.change(&person, 0, order).await.status, 200);
    assert_eq!(list(&file).unwrap()[0].role, Some(Role::Read));
    let order = json!({ "op": "remove", "name": "report" });
    assert_eq!(all.change(&person, 0, order).await.status, 200);
    assert!(list(&file).unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_admin_is_out_of_reach() {
    let dir = TestDir::new("home-admin");
    let (all, file) = start(&dir);
    admin(&file);
    let before = list(&file).unwrap();
    let person = all.sign_in().await;
    for order in [
        new_app("other", "admin"),
        json!({ "op": "change", "name": "boss", "role": "read" }),
        json!({ "op": "change", "name": "BOSS", "publish": true }),
        json!({ "op": "invite", "name": "Boss", "end_others": true }),
        json!({ "op": "token", "name": "boss" }),
        json!({ "op": "forget", "name": "boss", "computer": "laptop" }),
        json!({ "op": "remove", "name": "boss" }),
    ] {
        let answer = all.change(&person, 0, order.clone()).await;
        assert_eq!(answer.status, 400, "{order}");
        assert!(answer.body.contains("Only the command honk user"), "{order} {}", answer.body);
    }
    assert_eq!(all.change(&person, 0, new_app("app", "read")).await.status, 200);
    let order = json!({ "op": "change", "name": "app", "role": "admin" });
    assert_eq!(all.change(&person, 0, order).await.status, 400);
    let after = list(&file).unwrap();
    assert_eq!((&after[..1], after[1].role), (&before[..], Some(Role::Read)));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_role_must_be_there_and_a_new_one_changes_no_other() {
    let dir = TestDir::new("home-roles");
    let (all, file) = start(&dir);
    let person = all.sign_in().await;
    for role in ["old", "missing", "Admin"] {
        assert_eq!(all.change(&person, 0, new_app("app", role)).await.status, 400, "{role}");
    }
    assert!(list(&file).unwrap().is_empty());
    let role = json!({ "database": 0, "name": "app_access", "rule": "can read orders" });
    assert_eq!(all.post("/api/add-role", &person.head, &role).await.status, 200);
    let again = all.post("/api/add-role", &person.head, &role).await;
    assert_eq!(again.status, 400);
    assert!(
        !again.body.contains('\u{202e}'),
        "a text of a database cannot turn the text of the page"
    );
    assert_eq!(all.change(&person, 0, new_app("app", "app_access")).await.status, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_database_with_only_a_token_or_without_its_process_changes_nothing() {
    let dir = TestDir::new("home-gone");
    let (all, file) = start(&dir);
    let person = all.sign_in().await;
    for path in ["/api/users", "/api/add-role", "/api/change-user"] {
        for database in [1, 2] {
            let mut body = json!({ "database": database });
            if path == "/api/add-role" {
                body["name"] = "a".into();
                body["rule"] = "can read orders".into();
            } else if path == "/api/change-user" {
                body["order"] = new_app("app", "read");
            }
            let answer = all.post(path, &person.head, &body).await;
            assert_eq!(answer.status, 400, "{path} {database}");
            assert_eq!(answer.body.contains("only a token"), database == 1, "{}", answer.body);
        }
    }
    all.home.gone(0);
    let answer = all.post("/api/users", &person.head, &json!({ "database": 0 })).await;
    assert_eq!(answer.status, 409, "{}", answer.body);
    assert_eq!(all.change(&person, 0, new_app("app", "sales")).await.status, 409);
    assert!(list(&file).unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn too_many_questions_to_a_database_that_hangs_must_wait() {
    let dir = TestDir::new("home-hangs");
    let (all, _) = start(&dir);
    let person = all.sign_in().await;
    all.dbs[0].hangs.store(true, Ordering::SeqCst);
    let body = json!({ "database": 0 });
    let ask = || all.post("/api/users", &person.head, &body);
    let many = async { tokio::join!(ask(), ask(), ask(), ask(), ask(), ask(), ask(), ask()) };
    let last = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let status = ask().await.status;
        // The others get their answer when the process is gone.
        all.home.gone(0);
        status
    };
    let (many, last) = tokio::join!(many, last);
    assert_eq!((last, many.0.status, many.7.status), (503, 409, 409));
}
