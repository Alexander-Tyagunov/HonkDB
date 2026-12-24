//! Comparisons that wait for another writer. The test has the writer, so the requests always overlap.
//!
//! A server that compared before it waited would find the old value and save the change. The sleeps give
//! the requests time to arrive. A request that comes later makes a test weaker, but never wrong.

use super::*;

const ARRIVE: Duration = Duration::from_millis(300);
const NAMES: [&str; 4] = ["a", "b", "c", "d"];
const PATHS: [&str; 2] = ["/v1/write", "/v1/load"];

/// A request that gives the record another name when its name is still `old`.
fn rename(path: &str, id: usize, new: &str) -> String {
    let change = json!({ "op": "update", "collection": "items", "id": id.to_string(),
        "expected": { "name": "old" }, "record": { "name": new } });
    if path == "/v1/load" {
        format!("{{}}\n{change}\n")
    } else {
        json!({ "changes": [change] }).to_string()
    }
}

fn name(server: &Server, id: usize) -> String {
    let query = format!("items | where id = {id} | select name");
    let result = server.db.query(&query, &QueryOptions::default()).unwrap();
    result.rows[0][0].to_string()
}

fn is_changed((status, answer): &(u16, String)) -> bool {
    *status == 409 && answer.contains("record_changed")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_comparison_sees_what_the_writer_before_it_saved() {
    let server = Server::start().await;
    for (i, path) in PATHS.into_iter().enumerate() {
        let id = i + 1;
        assert_eq!(server.insert(Role::Write, "old").await.0, 200);
        let mut writer = server.db.write().unwrap();
        let body = rename(path, id, "late");
        let write = server.send(Role::Write, "POST", path, &body);
        let other = async {
            sleep(ARRIVE).await;
            let new = [(0, Value::Str("first".into()))];
            writer.update("items", id as u64, &new).unwrap();
            writer.commit().unwrap();
        };
        let (answer, ()) = tokio::join!(write, other);
        assert!(is_changed(&answer), "{path}: {answer:?}");
        assert_eq!(name(&server, id), "first", "{path}");
    }
    server.stop().await;
}

/// The writes that wait can share one commit, and each one must see the change of the one before it.
#[tokio::test(flavor = "multi_thread")]
async fn of_the_comparisons_that_wait_together_one_wins() {
    let server = Server::start().await;
    for (i, path) in PATHS.into_iter().enumerate() {
        let id = i + 1;
        assert_eq!(server.insert(Role::Write, "old").await.0, 200);
        let writer = server.db.write().unwrap();
        let bodies = NAMES.map(|new| rename(path, id, new));
        let [a, b, c, d] =
            bodies.each_ref().map(|body| server.send(Role::Write, "POST", path, body));
        let release = async {
            sleep(ARRIVE).await;
            drop(writer);
        };
        let (a, b, c, d, ()) = tokio::join!(a, b, c, d, release);
        let answers = [a, b, c, d];
        let winner = answers.iter().position(|(status, _)| *status == 200);
        let winner = winner.unwrap_or_else(|| panic!("{path}: nobody won: {answers:?}"));
        let refused = answers.iter().filter(|answer| is_changed(answer)).count();
        assert_eq!(refused, answers.len() - 1, "{path}: {answers:?}");
        assert_eq!(name(&server, id), NAMES[winner], "{path}");
    }
    server.stop().await;
}
