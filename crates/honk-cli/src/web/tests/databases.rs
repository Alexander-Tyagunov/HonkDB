//! Several databases of one `honk web-view`: each has its own web server, and a session works at one.

use super::*;
use crate::web::databases::{List, Shown};
use crate::web::route::API;

/// For each route: all secrets of a session at one server do nothing at another one.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_opens_no_other_database() {
    let (shop, office) = tokio::join!(Web::start(), Web::start());
    let anna = shop.sign_in("anna").await;
    // The same person has an account and a session there too.
    let there = office.sign_in("anna").await;
    // A browser never sends the cookie there, and its name has the port. The attacker gives it the right one.
    let renamed = anna.cookie.replace(&shop.port.to_string(), &office.port.to_string());
    assert_ne!(renamed, anna.cookie);
    let mixed = |person: &Person, cookie: &str| {
        format!(
            "Cookie: {cookie}\r\nX-Honk-Session: {}\r\nX-Honk-Proof: {}\r\n",
            person.session, person.proof
        )
    };
    let bodies = [
        json!({}),
        json!({ "query": "items" }),
        json!({ "changes": [{ "op": "insert", "collection": "items", "record": { "name": "x" } }] }),
    ];
    for (path, _) in API {
        for head in [
            anna.head(),
            mixed(&anna, &renamed),
            mixed(&there, &renamed),
            mixed(&anna, &there.cookie),
        ] {
            for body in &bodies {
                let answer = office.post(path, &head, &body.to_string()).await;
                // These need no session, and give no data and no session here.
                let is_open = ["/api/sign-in", "/api/challenge", "/api/resume"].contains(&path);
                // This web app has no start page.
                if ["/api/enter", "/api/home"].contains(&path) {
                    let expected = if path == "/api/home" { 200 } else { 404 };
                    assert_eq!(answer.status, expected, "{path} {}", answer.body);
                    continue;
                }
                let is_random = path == "/api/challenge" && answer.status == 200;
                assert!(
                    answer.status == 401 || is_random || is_open && answer.status == 400,
                    "{path} {}",
                    answer.body
                );
                assert!(answer.cookie(&office.port.to_string()).is_none(), "{path}");
            }
            // A request with the address of the first server never gets to the second one.
            let head = format!("Origin: {}\r\n{head}", shop.origin());
            let answer = office.raw(&request("POST", path, &shop.host(), &head, "{}")).await;
            assert_eq!(answer.status, 421, "{path}");
        }
    }
    let rows = office.call(&there, "/api/query", &bodies[1]).await.json()["rows"].clone();
    assert_eq!(rows, json!([]));
    // The end of one session does not change the other one.
    assert_eq!(shop.call(&anna, "/api/sign-out", &json!({})).await.status, 200);
    assert!(!shop.is_signed_in(&anna).await && office.is_signed_in(&there).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn each_person_gets_the_list_only_after_the_sign_in() {
    let web = Web::start().await;
    let anna = web.sign_in("anna").await;
    let list = async || web.call(&anna, "/api/databases", &json!({})).await.json();
    assert_eq!(list().await, json!({ "here": 0, "databases": [] }));
    let all = [
        Shown {
            name: "shop".into(),
            origin: honk_connections::Origin::Local,
            address: Some(format!("{}/", web.origin())),
        },
        Shown { name: "office".into(), origin: honk_connections::Origin::Cloud, address: None },
    ];
    web.app.databases.set(List { here: 0, databases: all.to_vec() });
    assert_eq!(list().await, json!({ "here": 0, "databases": all }));
    let answer = web.post("/api/databases", "", "{}").await;
    assert_eq!(answer.status, 401);
    assert!(!answer.body.contains("office"));
}
