//! Uploaded files, and files for a download.
//!
//! They need the program `honk`, which `cargo test` builds.

use std::io::{Cursor, Write};

use honk_core::{Field, Type};
use zip::write::{SimpleFileOptions, ZipWriter};

use super::*;

impl Web {
    /// Sends a file as the page does.
    pub(super) async fn import(
        &self,
        person: &Person,
        act: &str,
        recipe: Option<&str>,
        file: &str,
    ) -> Answer {
        let job = json!({ "act": act, "name": "bills", "extension": "csv", "recipe": recipe });
        self.post("/api/import", &person.head(), &format!("{job}\n{file}")).await
    }

    /// Sends the parts of an Excel file.
    async fn import_excel(&self, person: &Person, parts: &[(&str, &[u8])]) -> Answer {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, content) in parts {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(content).unwrap();
        }
        let job = json!({ "act": "look", "name": "a", "extension": "xlsx", "recipe": null });
        let mut body = format!("{job}\n").into_bytes();
        body.extend(zip.finish().unwrap().into_inner());
        let mut bytes = format!(
            "POST /api/import HTTP/1.1\r\nHost: {}\r\nOrigin: {}\r\nConnection: close\r\n\
             Content-Type: application/octet-stream\r\nContent-Length: {}\r\n{}\r\n",
            self.host(),
            self.origin(),
            body.len(),
            person.head()
        )
        .into_bytes();
        bytes.extend(body);
        self.raw(bytes).await
    }

    pub(super) async fn rows(&self, person: &Person, query: &str) -> Json {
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

/// WEB-21: the web app does not add fields, and must say so also when the line would change nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_recipe_that_adds_fields_is_refused_and_saves_nothing() {
    let web = Web::start().await;
    let anna = web.sign_in("anna").await;
    let file = "name,color\na,red\n";
    for (recipe, field) in [
        ("new fields color\ninto items", "color"),
        // The collection has this field already.
        ("drop color\nnew fields name\ninto items", "name"),
        // A new collection gets all fields without the line.
        ("new fields color\ninto bills", "color"),
        // Only the second tab has the line.
        ("tab \"bills\"\ninto items\ntab \"b\"\nnew fields color\ninto items", "color"),
    ] {
        for act in ["look", "check", "save"] {
            let answer = web.import(&anna, act, Some(recipe), file).await;
            assert_eq!(answer.status, 422, "{act}, {recipe}: {}", answer.body);
            let error = answer.json()["error"].clone();
            assert_eq!(error["code"], "file_refused");
            let message = error["message"].as_str().unwrap();
            let line = format!("'new fields' with '{field}'");
            assert!(message.contains(&line), "{act}, {recipe}: {message}");
            assert!(error["hint"].as_str().unwrap().contains("honk import"), "{error}");
        }
    }
    assert_eq!(web.rows(&anna, "items").await, json!([]));
    {
        let view = web.database.read().unwrap();
        let collections = &view.catalog().collections;
        assert_eq!(collections.len(), 1, "no new collection");
        let fields: Vec<&str> = collections[0].fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(fields, ["name"]);
    }
    // So the page must not tell the person to write the line.
    let job = json!({ "act": "look", "name": "items", "extension": "csv", "recipe": null });
    let look = web.post("/api/import", &anna.head(), &format!("{job}\n{file}")).await;
    let notes = look.json()["notes"].to_string();
    assert!(
        notes.contains("items has no field 'color'. The web app cannot add fields."),
        "{notes}"
    );
    assert!(notes.contains("honk import") && !notes.contains("new fields"), "{notes}");
    // Without the line, the same file is good.
    let save = web.import(&anna, "save", Some("drop color\ninto items"), file).await;
    assert_eq!(save.status, 200, "{}", save.body);
    assert_eq!(web.rows(&anna, "items | select name").await, json!([["a"]]));
}

/// WEB-09, WEB-21: a large import saves its new collections first. The session ends during this step,
/// so the records never go out. The answer must say so, and must not look like a request that did
/// nothing: the page sends such a request again.
#[tokio::test(flavor = "multi_thread")]
async fn an_import_that_stops_after_its_first_step_says_what_is_saved() {
    let web = Web::start().await;
    let bo = web.sign_in("bo").await;
    // More than one request to `/v1/write` can have, and less than one load.
    let file = format!("name\n{}", format!("{}\n", "a".repeat(20_000)).repeat(80));
    let recipe = "into bills";
    // The time until the first step is not known. Before it, the answer is 401 and nothing is saved.
    // The step waits for at most three seconds, so a longer try cannot miss it.
    for time in (500..60_000).step_by(1000) {
        let anna = web.sign_in("anna").await;
        let is_held = Arc::new(AtomicU32::new(1));
        let (held, database) = (Arc::clone(&is_held), web.database.clone());
        // While this change runs, the one of the import waits.
        let other = std::thread::spawn(move || {
            database.change(move |_| {
                while held.load(Ordering::Relaxed) == 1 {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Ok(())
            })
        });
        let end = async {
            tokio::time::sleep(Duration::from_millis(time)).await;
            let answer = web.call(&anna, "/api/sign-out", &json!({})).await;
            is_held.store(0, Ordering::Relaxed);
            answer.status
        };
        let (answer, signed_out) =
            tokio::join!(web.import(&anna, "save", Some(recipe), &file), end);
        other.join().unwrap().unwrap();
        assert_eq!(signed_out, 200);
        let count = json!({ "query": "bills | agg count()" });
        let saved = web.call(&bo, "/api/query", &count).await;
        if answer.status == 401 {
            assert_eq!(saved.status, 400, "after 401, nothing is saved: {}", saved.body);
            continue;
        }
        assert_eq!(answer.status, 409, "{}", answer.body);
        let body = answer.json();
        let error = &body["error"];
        assert_eq!(error["code"], "half_saved");
        let message = error["message"].as_str().unwrap();
        assert!(message.contains("collections are saved, but without the records"), "{message}");
        let count = saved.json()["rows"][0][0].to_string();
        assert_eq!(count.trim_matches('"'), "0", "{}", saved.body);
        return;
    }
    panic!("the first step never ran");
}

/// WEB-21: the server of this test has 256 MiB, so a request can have only 1 MiB.
#[tokio::test(flavor = "multi_thread")]
async fn an_import_follows_the_limits_of_a_server_with_little_memory() {
    let web = Web::start().await;
    let anna = web.sign_in("anna").await;
    let name = "a".repeat(20_000);
    // Together, the changes have between 1 MiB and 2 MiB.
    let file = format!("name\n{}", format!("{name}\n").repeat(80));
    let check = web.import(&anna, "check", Some("into items"), &file).await;
    assert_eq!((check.status, &check.json()["is_complete"]), (200, &json!(true)), "{}", check.body);
    let save = web.import(&anna, "save", Some("into items"), &file).await;
    assert_eq!(save.status, 200, "{}", save.body);
    assert_eq!(
        web.rows(&anna, "items | agg count()").await[0][0].to_string().trim_matches('"'),
        "80"
    );
    // More than one load can have. The page must hear this before anything goes to the server.
    let file = format!("name\n{}", format!("{name}\n").repeat(110));
    let save = web.import(&anna, "save", Some("into items"), &file).await;
    assert_eq!(save.status, 422, "{}", save.body);
    assert!(save.body.contains("more than about 2 MiB of records"), "{}", save.body);
}

/// WEB-21: small changes of large records can be too much work for one request.
#[tokio::test(flavor = "multi_thread")]
async fn an_import_with_too_much_work_says_to_divide_the_file() {
    const RECORDS: usize = 70;
    let web = Web::start_of(program(), |writer| {
        let fields = ["code", "state", "text"].map(|name| Field::new(name, Type::String));
        writer.create_collection("papers", fields.into())?;
        let text = "a".repeat(1 << 20);
        for i in 0..RECORDS {
            let record = json!({ "code": format!("c{i}"), "state": "old", "text": text });
            writer.insert_json("papers", record.as_object().unwrap())?;
        }
        Ok(())
    })
    .await;
    let anna = web.sign_in("anna").await;
    let lines: String = (0..RECORDS).map(|i| format!("c{i},new\n")).collect();
    let file = format!("code,state\n{lines}");
    for act in ["check", "save"] {
        let answer = web.import(&anna, act, Some("into papers\nupdate by code"), &file).await;
        assert_eq!(answer.status, 422, "{act}: {}", answer.body);
        let error = answer.json()["error"].clone();
        assert_eq!(error["code"], "write_too_large", "{act}: {}", answer.body);
        assert_eq!(error["hint"], "Divide the file into smaller ones.");
    }
    let old = web.rows(&anna, "papers | where state = \"old\" | agg count()").await;
    assert_eq!(old[0][0].to_string().trim_matches('"'), RECORDS.to_string(), "nothing is saved");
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

/// The parts of an Excel file with one cell, which shows the first shared text.
const LINKS: &str = r#"<Relationships>
    <Relationship Id="r1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/a.xml"/>
    <Relationship Id="r2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/>
    </Relationships>"#;
const ROOT: &str = r#"<Relationships><Relationship Id="r1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;
const BOOK: &str =
    r#"<workbook xmlns:r="r"><sheets><sheet name="A" sheetId="1" r:id="r1"/></sheets></workbook>"#;
const SHEET: &str = r#"<worksheet><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c></row>
    <row r="2"><c r="A2" t="s"><v>1</v></c></row></sheetData></worksheet>"#;

async fn look_at_texts(web: &Web, person: &Person, texts: &[u8]) -> Answer {
    let parts = [
        ("_rels/.rels", ROOT.as_bytes()),
        ("xl/_rels/workbook.xml.rels", LINKS.as_bytes()),
        ("xl/workbook.xml", BOOK.as_bytes()),
        ("xl/sharedStrings.xml", texts),
        ("xl/worksheets/a.xml", SHEET.as_bytes()),
    ];
    web.import_excel(person, &parts).await
}

/// WEB-21: a small file that unpacks to a large one.
#[tokio::test(flavor = "multi_thread")]
async fn a_small_excel_file_cannot_fill_the_memory() {
    let web = Web::start().await;
    let anna = web.sign_in("anna").await;
    // The limit is 512 MiB, and spaces are the fastest content to pack.
    let bomb = vec![b' '; 513 << 20];
    let answer = look_at_texts(&web, &anna, &bomb).await;
    assert_eq!(answer.status, 422, "{}", answer.body);
    assert!(answer.body.contains("unpacks to too much data"), "{}", answer.body);
    assert_eq!(web.import(&anna, "look", None, CSV).await.status, 200);
}

/// WEB-21: a file within the limit for its size, which needs more memory than the process can have.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "it needs 5 GB of memory"]
async fn a_file_that_needs_too_much_memory_ends_only_its_process() {
    let web = Web::start().await;
    let anna = web.sign_in("anna").await;
    // Each pair of brackets becomes a list with its own memory.
    let one = "[[[[]]]],";
    let mut file = "[".to_owned() + &one.repeat((60 << 20) / one.len());
    file.pop();
    file.push(']');
    let job = json!({ "act": "look", "name": "a", "extension": "json", "recipe": null });
    let answer = web.post("/api/import", &anna.head(), &format!("{job}\n{file}")).await;
    assert_eq!(answer.status, 422, "{}", answer.body);
    assert!(answer.body.contains("need too much memory"), "{}", answer.body);
    assert_eq!(web.import(&anna, "look", None, CSV).await.status, 200);
}

/// The limit for the memory on Windows counts right only for one thread, see `web/limits.rs`. The code
/// for the files is the same on all systems, and Linux can show the threads of another process.
#[cfg(target_os = "linux")]
#[test]
fn the_file_process_has_one_thread_from_start_to_end() {
    use std::process::{Command, Stdio};
    use std::thread;
    use std::time::Instant;

    let dir = new_dir();
    let job = json!({
        "name": "a", "extension": "json", "recipe": null, "existing": null,
        "schema": { "zone": "UTC", "collections": [],
            "caller": { "role": "write", "database_role": null } },
    });
    let mut read = fs::File::options();
    let read = read.read(true).write(true).create_new(true).open(dir.join("file"));
    let mut read = read.unwrap();
    read.write_all(format!("[{}{{}}]", r#"{"a":1},"#.repeat(200_000)).as_bytes()).unwrap();
    let job = serde_json::from_value(job).unwrap();
    crate::web::files::add_job(&mut read, &job).unwrap();
    let export = fs::File::create_new(dir.join("export")).unwrap();
    let start = |work: &str, input: Stdio, output: Stdio| {
        let mut command = Command::new(program());
        command.args(["web-file", work]).env_clear().current_dir("/");
        command.stdin(input).stdout(output).stderr(Stdio::null()).spawn().unwrap()
    };
    let mut reader = start("read", read.into(), Stdio::null());
    let mut writer = start("write", Stdio::piped(), export.into());
    let mut lines = writer.stdin.take().unwrap();
    // An Excel file with much text, so that the writer has work.
    let feed = thread::spawn(move || {
        let head = r#"{"columns":["a","b"],"types":["int","string"]}"#;
        let job = r#"{"kind":"xlsx","name":"a","steps":[],"zone":"UTC"}"#;
        let rows = (0..50_000).map(|row| format!("[\"{row}\",\"text {row}\"]\n"));
        let rows = rows.collect::<String>();
        let end = r#"{"end":true,"rows":50000}"#;
        write!(lines, "{job}\n{head}\n{rows}{end}\n").unwrap();
    });
    let mut looks = [0; 2];
    let most = Instant::now() + Duration::from_secs(60);
    while reader.try_wait().unwrap().is_none() || writer.try_wait().unwrap().is_none() {
        assert!(Instant::now() < most, "a process does not end");
        for (process, looks) in [&reader, &writer].into_iter().zip(&mut looks) {
            let folder = format!("/proc/{}/task", process.id());
            // A process that just ended has no folder.
            let threads = fs::read_dir(folder).map_or(0, Iterator::count);
            assert!(threads <= 1, "{threads}");
            *looks += threads;
        }
        thread::sleep(Duration::from_millis(1));
    }
    assert!(looks.iter().all(|looks| *looks > 20), "{looks:?}");
    feed.join().unwrap();
    assert!(writer.wait().unwrap().success());
    assert!(fs::read(dir.join("export")).unwrap().starts_with(b"PK"));
}

/// WEB-21: XML can name other files, and texts that grow with each use.
#[tokio::test(flavor = "multi_thread")]
async fn the_xml_of_an_excel_file_reads_no_other_file_and_does_not_grow() {
    let web = Web::start().await;
    let anna = web.sign_in("anna").await;
    let texts = |head: &str, text: &str| {
        format!("{head}<sst><si><t>name</t></si><si><t>{text}</t></si></sst>").into_bytes()
    };
    // Without an attack, the file is correct. So a later error comes from the attack.
    let good = look_at_texts(&web, &anna, &texts("", "seen")).await;
    assert_eq!(good.status, 200, "{}", good.body);
    assert!(good.body.contains("seen"), "{}", good.body);

    let dir = new_dir();
    let secret = dir.join("secret");
    fs::write(&secret, "do-not-show").unwrap();
    let outside = format!(r#"<!DOCTYPE sst [<!ENTITY e SYSTEM "file://{}">]>"#, secret.display());
    let answer = look_at_texts(&web, &anna, &texts(&outside, "&e;")).await;
    assert!([200, 422].contains(&answer.status), "{}", answer.body);
    assert!(!answer.body.contains("do-not-show"), "{}", answer.body);

    let mut growing = String::from("<!DOCTYPE sst [<!ENTITY a0 \"grow\">");
    for i in 1..30 {
        let last = format!("&a{};", i - 1).repeat(10);
        growing.push_str(&format!("<!ENTITY a{i} \"{last}\">"));
    }
    growing.push_str("]>");
    let answer = look_at_texts(&web, &anna, &texts(&growing, "&a29;")).await;
    assert!([200, 422].contains(&answer.status), "{}", answer.body);
    assert!(!answer.body.contains("growgrow"), "{}", answer.body);
    assert!(web.is_signed_in(&anna).await);
}

/// WEB-18, WEB-21, BLD-11: the process gets no secret of this one.
#[cfg(unix)]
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
}

/// WEB-21
#[cfg(unix)]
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
    let query = "items | take 1 | select n = $n, on = date($at)";
    let at = json!({ "type": "timestamp", "value": "2025-12-31T20:00:00Z" });
    let mut with_values = json!({ "query": query, "params": { "n": 7, "at": at },
        "zone": "Asia/Tokyo", "kind": "csv", "name": "items" });
    let answer = web.call(&anna, "/api/export", &with_values).await;
    assert_eq!(answer.body, "n,on\n7,2026-01-01\n");
    with_values["zone"] = "Nowhere/Land".into();
    assert_eq!(web.call(&anna, "/api/export", &with_values).await.status, 400);
    let wrong = json!({ "query": "secrets", "kind": "csv", "name": "x" });
    assert_eq!(web.call(&anna, "/api/export", &wrong).await.status, 400);

    // In a test, a password is recent for 5 seconds.
    web.hands.at(Duration::from_secs(5));
    let answer = web.call(&anna, "/api/export", &export).await;
    let code = answer.json()["error"]["code"].clone();
    assert_eq!((answer.status, code), (403, json!("password_needed")));
    let confirm = |password: &str| json!({ "password": password });
    assert_eq!(web.call(&anna, "/api/confirm", &confirm("wrong password")).await.status, 400);
    assert_eq!(web.call(&anna, "/api/export", &export).await.status, 403);
    assert_eq!(web.call(&anna, "/api/confirm", &confirm(PASSWORD)).await.status, 200);
    assert_eq!(web.call(&anna, "/api/export", &export).await.status, 200);
}

/// WEB-21: the system must refuse more memory, also on macOS, which refuses a limit that is too small.
///
/// The limit is for a whole process, so this test starts itself again.
#[cfg(unix)]
#[test]
fn the_file_process_has_a_limit_for_its_memory() {
    use crate::web::files::Work;
    use crate::web::limits::{MEMORY, limit};
    const NAME: &str = "web::tests::files::the_file_process_has_a_limit_for_its_memory";
    // It only asks for the addresses, and does not write to them.
    let can_have = |size: u64| Vec::<u8>::new().try_reserve_exact(size as usize).is_ok();
    if std::env::var_os("HONK_TEST_LIMIT").is_some() {
        assert!(can_have(MEMORY + (1 << 30)), "without the limit, there is enough");
        limit(Work::Read).unwrap();
        assert!(can_have(MEMORY / 2));
        assert!(!can_have(MEMORY + (1 << 30)));
        println!("limited");
        return;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([NAME, "--exact", "--nocapture"])
        .env_clear()
        .env("HONK_TEST_LIMIT", "1")
        .output()
        .unwrap();
    // A wrong name would run no test, and that is a success too.
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success() && text.contains("limited"), "{text}");
}

/// WEB-21: neither process can start another one. The limit is for a whole process, see above.
#[test]
fn the_file_process_starts_no_other_process() {
    use crate::web::files::Work;
    use crate::web::limits::limit;
    const NAME: &str = "web::tests::files::the_file_process_starts_no_other_process";
    let start = || std::process::Command::new("/usr/bin/true").status();
    if let Some(work) = std::env::var_os("HONK_TEST_WORK") {
        assert!(start().unwrap().success(), "without the limit, it works");
        limit(if work == "read" { Work::Read } else { Work::Write }).unwrap();
        assert!(start().is_err());
        println!("refused");
        return;
    }
    for work in ["read", "write"] {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([NAME, "--exact", "--nocapture"])
            .env_clear()
            .env("HONK_TEST_WORK", work)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success() && text.contains("refused"), "{work}: {text}");
    }
}

/// WEB-17, WEB-26: a file belongs to the person who asked, and the cookie alone gets none.
#[tokio::test(flavor = "multi_thread")]
async fn an_export_needs_the_rights_and_the_proof_of_its_person() {
    let web = Web::start().await;
    let (anna, bo) = (web.sign_in("anna").await, web.sign_in("bo").await);
    let export = json!({ "query": "items", "kind": "csv", "name": "items" });
    assert_eq!(web.call(&bo, "/api/export", &export).await.status, 200);
    let head = anna.named();
    let answer = web.post("/api/export", &head, &export.to_string()).await;
    assert_eq!(answer.status, 401, "{}", answer.body);
    // The session of one person does not work with the proof of another one.
    let proof = bo.head().lines().find(|line| line.starts_with("X-Honk-Proof")).map(str::to_owned);
    let mixed = format!("{head}{}\r\n", proof.unwrap());
    let answer = web.post("/api/export", &mixed, &export.to_string()).await;
    assert_eq!(answer.status, 401, "{}", answer.body);
}
