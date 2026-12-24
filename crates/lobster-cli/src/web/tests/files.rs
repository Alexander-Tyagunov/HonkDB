//! Uploaded files, and files for a download.
//!
//! They need the program `lobster`, which `cargo test` builds.

use super::*;

impl Web {
    /// Sends a file as the page does.
    async fn import(&self, person: &Person, act: &str, recipe: Option<&str>, file: &str) -> Answer {
        let job = json!({ "act": act, "name": "bills", "extension": "csv", "recipe": recipe });
        self.post("/api/import", &person.head(), &format!("{job}\n{file}")).await
    }

    async fn rows(&self, person: &Person, query: &str) -> Json {
        self.call(person, "/api/query", &json!({ "query": query })).await.json()["rows"].clone()
    }
}

const CSV: &str = "number,total\n0017,\"$1,200.50\"\n0018,$3.00\n";

/// WEB-21
#[tokio::test(flavor = "multi_thread")]
async fn a_file_is_saved_only_after_the_last_step() {
    let web = Web::start().await;
    let anna = web.sign_in("anna").await;
    let look = web.import(&anna, "look", None, CSV).await;
    assert_eq!(look.status, 200, "{}", look.body);
    let look = look.json();
    assert_eq!(look["tabs"][0]["table"]["count"], 2);
    let recipe = look["recipe"].as_str().unwrap();
    let is_there =
        async || web.call(&anna, "/api/query", &json!({ "query": "bills" })).await.status == 200;
    let check = web.import(&anna, "check", Some(recipe), CSV).await;
    assert_eq!((check.status, &check.json()["saved"]), (200, &json!(false)), "{}", check.body);
    assert!(!is_there().await);
    let save = web.import(&anna, "save", Some(recipe), CSV).await;
    assert_eq!((save.status, &save.json()["summary"]["inserted"]), (200, &json!(2)));
    // The number is a code, so its zeros stay.
    let rows = web.rows(&anna, "bills | sort id | select number").await;
    assert_eq!(rows, json!([["0017"], ["0018"]]));
}

/// WEB-17, WEB-21
#[tokio::test(flavor = "multi_thread")]
async fn a_person_who_can_only_read_cannot_import() {
    let web = Web::start().await;
    let bo = web.sign_in("bo").await;
    let save = web.import(&bo, "save", Some("into items"), "name\na\n").await;
    assert_eq!(save.status, 403, "{}", save.body);
    assert_eq!(web.rows(&bo, "items").await, json!([]));
}

/// WEB-21
#[tokio::test(flavor = "multi_thread")]
async fn a_bad_upload_ends_and_leaves_its_place() {
    let web = Web::start().await;
    let anna = web.sign_in("anna").await;
    let origin = web.origin();
    let head = |size: u64, kind: &str| {
        format!(
            "POST /api/import HTTP/1.1\r\nHost: {}\r\nOrigin: {origin}\r\nConnection: close\r\n\
             Content-Type: {kind}\r\nContent-Length: {size}\r\n{}\r\n",
            web.host(),
            anna.head()
        )
    };
    let job = json!({ "act": "save", "name": "a", "extension": "csv", "recipe": "into items" });
    let octets = "application/octet-stream";
    // Too large, stopped in the middle, and with the type of another route.
    assert_eq!(web.raw(&head(1 << 30, octets)).await.status, 413);
    let cut = format!("{}{job}\nname\na\n", head(1 << 20, octets));
    assert_eq!(web.raw(&cut).await.status, 408);
    assert_eq!(web.raw(&head(0, "application/json")).await.status, 415);
    assert_eq!(web.raw(&head(0, "text/csv")).await.status, 415);
    for wrong in ["", "\n", "{}\n", "{\"act\":\"save\",\"act\":\"look\"}\n"] {
        let answer = web.post("/api/import", &anna.head(), wrong).await;
        assert_eq!(answer.status, 400, "{wrong:?}");
    }
    assert_eq!(web.rows(&anna, "items").await, json!([]));
    assert_eq!(web.import(&anna, "look", None, CSV).await.status, 200);
}

/// WEB-21: a file that is not what its name says must give a plain error.
#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_file_gives_an_error_and_the_server_continues() {
    let web = Web::start().await;
    let anna = web.sign_in("anna").await;
    for extension in ["xlsx", "xls", "json", "zip", "../../etc/passwd"] {
        let job = json!({ "act": "look", "name": "a", "extension": extension, "recipe": null });
        let body = format!("{job}\nPK\u{3}\u{4} this is no file");
        let answer = web.post("/api/import", &anna.head(), &body).await;
        assert_eq!(answer.status, 422, "{extension}: {}", answer.body);
        assert_eq!(answer.json()["error"]["code"], "file_refused");
    }
    assert!(web.is_signed_in(&anna).await);
}

/// WEB-18, WEB-21, BLD-11: the process gets no secret of this one.
#[tokio::test(flavor = "multi_thread")]
async fn the_file_process_gets_no_environment_and_no_name_of_a_file() {
    let dir = new_dir();
    let (program, seen) = (dir.join("program"), dir.join("seen"));
    let script = format!("#!/bin/sh\n{{ echo \"$@\"; pwd; env; }} > {}\n", seen.display());
    fs::write(&program, script).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
    let web = Web::start_with(program).await;
    let anna = web.sign_in("anna").await;
    // The script writes nothing, and that is no good answer.
    assert_eq!(web.import(&anna, "look", None, CSV).await.status, 500);
    let seen = fs::read_to_string(&seen).unwrap();
    let mut lines = seen.lines();
    assert_eq!((lines.next(), lines.next()), (Some("web-file read"), Some("/")));
    for line in lines {
        // The shell sets these itself. macOS adds the last one to each process.
        let name = line.split('=').next().unwrap();
        let own = ["PWD", "OLDPWD", "SHLVL", "_", "__CF_USER_TEXT_ENCODING"];
        assert!(own.contains(&name), "{name}");
    }
    fs::remove_dir_all(&dir).unwrap();
}

/// WEB-21
#[test]
fn a_temporary_file_has_no_name_and_only_our_user_can_open_it() {
    use std::os::unix::fs::MetadataExt;
    let data = crate::web::upload::unnamed_file().unwrap().metadata().unwrap();
    assert_eq!((data.mode() & 0o777, data.nlink()), (0o600, 0));
}

/// WEB-16, WEB-17, WEB-22, WEB-23
#[tokio::test(flavor = "multi_thread")]
async fn an_export_is_a_download_and_needs_a_recent_password() {
    let web = Web::start().await;
    let anna = web.sign_in("anna").await;
    let link = r#"=HYPERLINK("x")"#;
    let change = json!({ "op": "insert", "collection": "items", "record": { "name": link } });
    let saved = web.call(&anna, "/api/write", &json!({ "changes": [change] })).await;
    assert_eq!(saved.status, 200, "{}", saved.body);
    let export = json!({ "query": "items | select name", "kind": "csv", "name": "items" });
    let answer = web.call(&anna, "/api/export", &export).await;
    assert_eq!(answer.status, 200, "{}", answer.body);
    // A program for tables must not run the text.
    assert_eq!(answer.body, "name\n\"'=HYPERLINK(\"\"x\"\")\"\n");
    assert_eq!(answer.header("content-type"), Some("application/octet-stream"));
    assert_eq!(answer.header("content-disposition"), Some("attachment"));
    assert_eq!(answer.header("cache-control"), Some("no-store"));
    let wrong = json!({ "query": "secrets", "kind": "csv", "name": "x" });
    assert_eq!(web.call(&anna, "/api/export", &wrong).await.status, 400);

    // In a test, a password is recent for 5 seconds.
    tokio::time::sleep(Duration::from_secs(6)).await;
    let answer = web.call(&anna, "/api/export", &export).await;
    let code = answer.json()["error"]["code"].clone();
    assert_eq!((answer.status, code), (403, json!("password_needed")));
    let confirm = |password: &str| json!({ "password": password });
    assert_eq!(web.call(&anna, "/api/confirm", &confirm("wrong password")).await.status, 400);
    assert_eq!(web.call(&anna, "/api/export", &export).await.status, 403);
    assert_eq!(web.call(&anna, "/api/confirm", &confirm(PASSWORD)).await.status, 200);
    assert_eq!(web.call(&anna, "/api/export", &export).await.status, 200);
}
