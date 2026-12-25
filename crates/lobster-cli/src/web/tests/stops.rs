//! WEB-07, WEB-15, WEB-23: the work on a file ends with the person who asked for it.

use std::time::Instant;

use rustix::process::{Pid, test_kill_process};

use super::*;
use crate::web::sessions::IDLE;

/// More than any step here needs, and less than the 60 seconds of a process that nobody stops.
const SOON: Duration = Duration::from_secs(8);

/// The steps of the page that need a file process.
const STEPS: [&str; 4] = ["look", "check", "save", "export"];

/// Starts a web server whose file process is this shell script. `DIR` is the directory of the test.
async fn with_script(script: &str) -> (Web, Dir) {
    let dir = new_dir();
    let program = dir.join("program");
    let script = script.replace("DIR", dir.to_str().unwrap());
    fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
    (Web::start_with(program).await, dir)
}

/// A file process that writes its number and then never ends by itself in time.
async fn with_slow_files() -> (Web, Dir) {
    with_script("echo $$ >> DIR/started\nexec /bin/sleep 60").await
}

/// The processes that started until now.
fn started(dir: &Path) -> Vec<Pid> {
    let text = fs::read_to_string(dir.join("started")).unwrap_or_default();
    // The last line can be incomplete.
    let lines = text.split_inclusive('\n').filter(|line| line.ends_with('\n'));
    lines.map(|line| Pid::from_raw(line.trim().parse().unwrap()).unwrap()).collect()
}

async fn until(what: &str, is_done: impl Fn() -> bool) {
    let start = Instant::now();
    while !is_done() {
        assert!(start.elapsed() < SOON, "{what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// The system knows a process until its parent has waited for it. So this also finds one that nobody
/// waits for.
fn is_there(process: Pid) -> bool {
    test_kill_process(process).is_ok()
}

impl Web {
    /// The text of a request for one of [`STEPS`].
    fn step(&self, person: &Person, step: &str, file: &str) -> String {
        let (path, body) = if step == "export" {
            let job = json!({ "query": "items", "kind": "csv", "name": "x" });
            ("/api/export", job.to_string())
        } else {
            let recipe = (step != "look").then_some("into items");
            let job = json!({ "act": step, "name": "a", "extension": "csv", "recipe": recipe });
            ("/api/import", format!("{job}\n{file}"))
        };
        let head = format!(
            "Origin: {}\r\nSec-Fetch-Site: same-origin\r\n{}",
            self.origin(),
            person.head()
        );
        request("POST", path, &self.host(), &head, &body)
    }

    /// Sends a request, and leaves its connection open.
    async fn begin(&self, person: &Person, step: &str) -> TcpStream {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).await.unwrap();
        stream.write_all(self.step(person, step, "name\na\n").as_bytes()).await.unwrap();
        stream
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum End {
    /// Cancel, another screen, a closed tab: the browser closes the connection.
    Connection,
    SignOut,
    Time,
    Password,
    Account,
    Token,
}

/// Two people take all places for a process. After their end, the processes are gone, and the next
/// person gets a place at once.
async fn stops(end: End) {
    let (web, dir) = with_slow_files().await;
    let mut time = Duration::ZERO;
    for step in STEPS {
        let names = [format!("one-{step}"), format!("two-{step}")];
        let mut open = Vec::new();
        for name in &names {
            accounts::add(&web.db, name, "write", 1, PASSWORD).unwrap();
            let person = web.sign_in(name).await;
            let before = started(&dir).len();
            let stream = web.begin(&person, step).await;
            until("the process starts", || started(&dir).len() > before).await;
            open.push((person, stream));
        }
        let all = started(&dir);
        let mine = &all[all.len() - 2..];
        assert!(mine.iter().all(|process| is_there(*process)), "{end:?} {step}");

        if end == End::Time {
            time += IDLE;
            web.hands.at(time);
        }
        for (name, (person, stream)) in names.iter().zip(open) {
            match end {
                End::Connection => {
                    drop(stream);
                    continue;
                }
                End::SignOut => {
                    let answer = web.call(&person, "/api/sign-out", &json!({})).await;
                    assert_eq!(answer.status, 200, "{step}");
                }
                End::Time => {}
                End::Password => {
                    let body = json!({ "old": PASSWORD, "new": "another shop sentence 8" });
                    let answer = web.call(&person, "/api/password", &body).await;
                    assert_eq!(answer.status, 200, "{step}: {}", answer.body);
                }
                End::Account => drop(accounts::remove(&web.db, name).unwrap()),
                End::Token => token::remove(&web.db, name).unwrap(),
            }
            let mut stream = stream;
            let mut bytes = Vec::new();
            let answer = tokio::time::timeout(SOON, stream.read_to_end(&mut bytes)).await;
            answer.expect("an answer at once").unwrap();
            assert_eq!(read(&bytes).status, 401, "{end:?} {step}");
        }
        until("the processes end", || !mine.iter().any(|process| is_there(*process))).await;

        let bo = web.sign_in("bo").await;
        let stream = web.begin(&bo, "export").await;
        until("the next person has a place", || started(&dir).len() > all.len()).await;
        drop(stream);
        let last = *started(&dir).last().unwrap();
        until("the last process ends", || !is_there(last)).await;
    }
    assert_eq!(web.rows(&web.sign_in("bo").await, "items").await, json!([]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_closed_connection_ends_the_work_on_a_file() {
    stops(End::Connection).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_out_ends_the_work_on_a_file() {
    stops(End::SignOut).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_time_of_a_session_ends_the_work_on_a_file() {
    stops(End::Time).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_password_ends_the_work_on_a_file() {
    stops(End::Password).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removed_account_ends_the_work_on_a_file() {
    stops(End::Account).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removed_token_ends_the_work_on_a_file() {
    stops(End::Token).await;
}

/// A person who cancels and starts again does not hear about the first request.
#[tokio::test(flavor = "multi_thread")]
async fn a_person_can_start_again_directly_after_a_cancel() {
    let (web, dir) = with_slow_files().await;
    let anna = web.sign_in("anna").await;
    for round in 1..=5 {
        let stream = web.begin(&anna, "look").await;
        until("the process starts", || started(&dir).len() == round).await;
        drop(stream);
    }
    // While one request still runs, a second one gets an error and does not end the first one.
    let stream = web.begin(&anna, "look").await;
    until("the process starts", || started(&dir).len() == 6).await;
    assert_eq!(web.import(&anna, "look", None, "name\na\n").await.status, 409);
    assert!(is_there(*started(&dir).last().unwrap()));
    drop(stream);
}

/// WEB-07, WEB-09, WEB-21: the rest of a file never comes. The end of the session ends the upload before
/// its own time is over, and so does the end of the connection. Then the place of the person is free.
#[tokio::test(flavor = "multi_thread")]
async fn an_upload_ends_with_its_session() {
    let (web, _) = record_files::start().await;
    let place = record_files::scan(1);
    let import = json!({ "act": "look", "name": "a", "extension": "csv", "recipe": null });
    let change = json!({ "place": place, "name": "late.txt", "seen": null });
    for (path, job) in [("/api/import", import), ("/api/file-change", change)] {
        for is_sign_out in [true, false] {
            let anna = web.sign_in("anna").await;
            let head = format!("Origin: {}\r\n{}", web.origin(), anna.head());
            let head = request("POST", path, &web.host(), &head, "");
            let head = head.replace("Content-Length: 0", "Content-Length: 100000");
            let mut stream = TcpStream::connect(("127.0.0.1", web.port)).await.unwrap();
            stream.write_all(format!("{head}{job}\nlate").as_bytes()).await.unwrap();
            tokio::time::sleep(Duration::from_millis(200)).await;
            if is_sign_out {
                assert_eq!(web.call(&anna, "/api/sign-out", &json!({})).await.status, 200);
                let mut bytes = Vec::new();
                let _ = stream.read_to_end(&mut bytes).await;
                // An upload that waits for its next byte ends with 408.
                assert_eq!(read(&bytes).status, 401, "{path}");
            }
            drop(stream);
            assert!(web.app.files.enter("anna").await.is_ok(), "{path} {is_sign_out}");
        }
    }
    assert_eq!(web.scan_of(&web.sign_in("bo").await, 1).await, Json::Null);
}

/// WEB-07, WEB-09: the browser takes the start of a file, and the person signs out. The rest stays here, and
/// the next file of this person does not wait for it.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_on_its_way_ends_with_its_session() {
    // No connection of this system keeps so much between the two programs.
    const SIZE: usize = 24 << 20;
    let (web, _) = record_files::start().await;
    let bo = web.sign_in("bo").await;
    assert_eq!(web.put(&bo, &record_files::scan(1), "a.bin", &vec![7; SIZE]).await.status, 200);
    for is_sign_out in [false, true] {
        let anna = web.sign_in("anna").await;
        let head = format!("Origin: {}\r\n{}", web.origin(), anna.head());
        let wanted = json!({ "as": "download", "place": record_files::scan(1) }).to_string();
        let mut stream = TcpStream::connect(("127.0.0.1", web.port)).await.unwrap();
        let text = request("POST", "/api/file", &web.host(), &head, &wanted);
        stream.write_all(text.as_bytes()).await.unwrap();
        let mut start = vec![0; 1000];
        stream.read_exact(&mut start).await.unwrap();
        assert!(start.starts_with(b"HTTP/1.1 200"));
        if is_sign_out {
            assert_eq!(web.call(&anna, "/api/sign-out", &json!({})).await.status, 200);
        }
        let mut rest = Vec::new();
        let _ = stream.read_to_end(&mut rest).await;
        assert_eq!(rest.len() + start.len() < SIZE, is_sign_out, "{} bytes", rest.len());
        assert!(web.app.files.downloads.turns.enter("anna").await.is_ok());
    }
}

/// WEB-09: when the write is on its way, the save goes on without the browser and after a sign-out. It
/// saves all or nothing.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_cuts_a_save_after_its_write_went_out() {
    let web = Web::start().await;
    let bo = web.sign_in("bo").await;
    for is_sign_out in [false, true] {
        let mut is_saved = false;
        // The time until the write is not known. The database answers it within three seconds, so a
        // longer try cannot miss it.
        for time in (100..20_000).step_by(400) {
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
            let name = format!("save-{is_sign_out}-{time}");
            let file = format!("name\n{name}\n{name}\n");
            let mut stream = TcpStream::connect(("127.0.0.1", web.port)).await.unwrap();
            stream.write_all(web.step(&anna, "save", &file).as_bytes()).await.unwrap();
            tokio::time::sleep(Duration::from_millis(time)).await;
            let mut stream = Some(stream);
            if is_sign_out {
                let answer = web.call(&anna, "/api/sign-out", &json!({})).await;
                assert_eq!(answer.status, 200);
            } else {
                stream = None;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
            is_held.store(0, Ordering::Relaxed);
            other.join().unwrap().unwrap();

            let status = match stream {
                Some(mut stream) => {
                    let mut bytes = Vec::new();
                    stream.read_to_end(&mut bytes).await.unwrap();
                    Some(read(&bytes).status)
                }
                // Without a connection, only the records can tell what happened.
                None => {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    None
                }
            };
            let query = format!("items | where name = \"{name}\"");
            let count = web.rows(&bo, &query).await.as_array().unwrap().len();
            assert!([0, 2].contains(&count), "all or nothing: {count}");
            if let Some(status) = status {
                assert_eq!(status, if count == 2 { 200 } else { 401 }, "the answer is right");
            }
            if count == 2 {
                is_saved = true;
                break;
            }
        }
        assert!(is_saved, "the write never went out");
    }
}

/// WEB-23: an export that is on its way to the browser stops too, and its length shows that it is not
/// complete.
#[tokio::test(flavor = "multi_thread")]
async fn a_sign_out_stops_a_file_on_its_way() {
    const SIZE: usize = 48 << 20;
    let script = "/bin/cat > /dev/null\nexec /bin/dd if=/dev/zero bs=1048576 count=48 2> /dev/null";
    let (web, _dir) = with_script(script).await;
    for is_sign_out in [false, true] {
        let anna = web.sign_in("anna").await;
        let mut stream = web.begin(&anna, "export").await;
        let mut bytes = vec![0; 1024];
        stream.read_exact(&mut bytes).await.unwrap();
        assert_eq!(read(&bytes).status, 200);
        if is_sign_out {
            let answer = web.call(&anna, "/api/sign-out", &json!({})).await;
            assert_eq!(answer.status, 200);
        }
        // The end can be an error of the connection.
        let _ = stream.read_to_end(&mut bytes).await;
        assert_eq!(bytes.len() < SIZE, is_sign_out, "{}", bytes.len());
    }
}

/// The system stops this process as it stops a real one at its limit. The file is good, so the person
/// must not hear that it is damaged.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_needs_too_much_time_is_not_called_damaged() {
    let (web, _dir) = with_script("ulimit -S -t 1\nwhile :; do :; done").await;
    let anna = web.sign_in("anna").await;
    for step in STEPS {
        // An export needs a new sign-in after some seconds.
        let person = if step == "export" { &web.sign_in("anna").await } else { &anna };
        let answer = web.raw(web.step(person, step, "name\na\n")).await;
        assert_eq!(answer.status, 422, "{step}: {}", answer.body);
        let error = &answer.json()["error"];
        let text = format!("{} {}", error["message"], error["hint"]);
        assert!(text.contains("took too long") && text.contains("fewer columns"), "{text}");
        assert!(!text.contains("damaged"), "{text}");
    }
}
