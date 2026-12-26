//! A field that somebody adds after the publishing of a frame.
//!
//! The server cannot add a field to a collection yet. So the two late fields and their values are in the
//! database from the start, and a mock between the frames and the real server first hides them in the
//! answer of `/v1/schema`. When it stops, they are there as added fields. A query that asks for one
//! gets its real values. The mock also writes the planned members of the answers.

use super::*;
use crate::frames::page;

/// A late field of the sales. Its values, and those of the late field `name` of the customers, are
/// [`VALUE`].
const LATE: &str = "late_field";
const VALUE: &str = "late value";

/// Changes an answer of the server, before the client gets it. It gets the path of the request.
type Change = Arc<dyn Fn(&str, &mut Json) + Send + Sync>;

/// The place of the real server for the frames.
#[derive(Clone)]
pub(super) struct Mock {
    change: Arc<Mutex<Change>>,
    queries: Arc<Mutex<Vec<String>>>,
}

impl Mock {
    /// Takes the place of the server of these frames.
    pub(super) fn start(
        frames: &mut Frames,
        change: impl Fn(&str, &mut Json) + Send + Sync + 'static,
    ) -> Self {
        frames.stop_server();
        let change: Change = Arc::new(change);
        let own = Self { change: Arc::new(Mutex::new(change)), queries: Arc::default() };
        let (listener, to) = (listen(&frames.dir.join("run")), frames.dir.join("server"));
        frames.proxy = frames.tasks.spawn(own.clone().serve(listener, to));
        own
    }

    async fn serve(self, listener: UnixListener, to: PathBuf) {
        let mut connections = JoinSet::new();
        loop {
            let (client, _) = listener.accept().await.unwrap();
            connections.spawn(self.clone().pass(client, to.join(SOCKET)));
        }
    }

    pub(super) fn set(&self, change: impl Fn(&str, &mut Json) + Send + Sync + 'static) {
        *self.change.lock().unwrap() = Arc::new(change);
    }

    /// The queries since the last time.
    pub(super) fn queries(&self) -> Vec<String> {
        std::mem::take(&mut *self.queries.lock().unwrap())
    }

    async fn pass(self, mut client: UnixStream, to: PathBuf) {
        while let Some((head, body)) = message(&mut client).await {
            let path = head.split(' ').nth(1).unwrap().to_owned();
            if path == "/v1/query" {
                let request: Json = serde_json::from_slice(&body).unwrap();
                self.queries.lock().unwrap().push(request["query"].as_str().unwrap().to_owned());
            }
            let mut server = UnixStream::connect(&to).await.unwrap();
            server.write_all(&[head.as_bytes(), &body].concat()).await.unwrap();
            let (head, body) = message(&mut server).await.unwrap();
            let mut answer: Json = serde_json::from_slice(&body).unwrap();
            let change = Arc::clone(&*self.change.lock().unwrap());
            change(&path, &mut answer);
            let body = answer.to_string();
            let is_kept = |line: &&str| !line.to_lowercase().starts_with("content-length:");
            let head: Vec<&str> = head.trim_end().split("\r\n").filter(is_kept).collect();
            let head = format!("{}\r\ncontent-length: {}\r\n\r\n", head.join("\r\n"), body.len());
            if client.write_all(&[head.as_bytes(), body.as_bytes()].concat()).await.is_err() {
                return;
            }
        }
    }
}

/// The head and the body of one message, or `None` at the end of the connection.
async fn message(stream: &mut UnixStream) -> Option<(String, Vec<u8>)> {
    let mut bytes = Vec::new();
    let end = loop {
        if let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
            break end + 4;
        }
        if stream.read_buf(&mut bytes).await.ok()? == 0 {
            return None;
        }
    };
    let mut body = bytes.split_off(end);
    let head = String::from_utf8(bytes).unwrap();
    let lower = head.to_lowercase();
    let size = lower.lines().find_map(|line| line.strip_prefix("content-length:"));
    let size: usize = size.map_or(0, |size| size.trim().parse().unwrap());
    while body.len() < size {
        if stream.read_buf(&mut body).await.ok()? == 0 {
            return None;
        }
    }
    Some((head, body))
}

fn fields<'a>(schema: &'a mut Json, collection: &str) -> &'a mut Vec<Json> {
    let mut all = schema["collections"].as_array_mut().unwrap().iter_mut();
    let own = all.find(|own| own["name"] == collection).unwrap();
    own["fields"].as_array_mut().unwrap()
}

fn set_version(schema: &mut Json, end: &str) {
    let version = format!("{}-{end}", schema["version"].as_str().unwrap());
    schema["version"] = version.into();
}

/// Nobody added the late fields yet.
fn before(path: &str, answer: &mut Json) {
    if path == "/v1/schema" {
        set_version(answer, "before");
        fields(answer, "customers").retain(|field| field["name"] != "name");
        fields(answer, "sales").retain(|field| field["name"] != LATE);
    }
}

/// The late fields are there, and the server says that it can add fields.
fn added(path: &str, answer: &mut Json) {
    if path == "/v1/info" {
        answer["schema_changes"] = json!(["add_fields"]);
    }
}

/// One more field has a type that this version does not know.
fn added_type(path: &str, answer: &mut Json) {
    added(path, answer);
    if path == "/v1/schema" {
        set_version(answer, "type");
        for collection in ["customers", "sales"] {
            fields(answer, collection).push(json!({
                "name": "newest_field", "type": "a type of tomorrow", "indexed": false, "required": false,
                "unique": false,
            }));
        }
    }
}

/// A member that this program does not know, so it could be a right to write.
fn added_member(path: &str, answer: &mut Json) {
    added(path, answer);
    if path == "/v1/schema" {
        set_version(answer, "member");
        fields(answer, "sales").last_mut().unwrap()["writable_by_roles"] = json!(["viewer"]);
    }
}

/// Each answer has the late field too, also when nobody asked for it.
fn wider(path: &str, answer: &mut Json) {
    added(path, answer);
    if path == "/v1/query" && answer["columns"].is_array() {
        answer["columns"].as_array_mut().unwrap().push(LATE.into());
        answer["types"].as_array_mut().unwrap().push("string".into());
        for row in answer["rows"].as_array_mut().unwrap() {
            row.as_array_mut().unwrap().push(VALUE.into());
        }
    }
}

/// Three customers with ten sales each.
pub(super) fn fill(db: &Database) {
    db.change(|writer| {
        let texts = |names: [&str; 2]| names.map(|name| Field::new(name, Type::String)).to_vec();
        writer.create_collection("customers", texts(["city", "name"]))?;
        let mut sales = vec![
            Field::new("customer", Type::Link("customers".into())),
            Field::new("total", Type::Int),
            Field::new("weight", Type::Int),
            Field::new("day", Type::Date),
        ];
        sales.extend(texts(["kind", LATE]));
        writer.create_collection("sales", sales)?;
        for city in ["Paris", "Rome", "Oslo"] {
            let customer = json!({ "city": city, "name": VALUE });
            writer.insert_json("customers", customer.as_object().unwrap())?;
        }
        for i in 0..30 {
            let kind = if i % 2 == 0 { "new" } else { "used" };
            let sale = json!({
                "customer": i % 3 + 1, "total": i % 3, "weight": i, "kind": kind,
                "day": format!("2026-0{}-10", i % 2 + 3), LATE: VALUE,
            });
            writer.insert_json("sales", sale.as_object().unwrap())?;
        }
        writer.set_roles(roles("read sales; read customers"))
    })
    .unwrap();
}

/// One frame of each kind.
fn all_kinds() -> Vec<(&'static str, Json)> {
    let of_sales = |kind: &str, x: Option<&str>| {
        let mut shows = plot(kind, x);
        shows["of"]["collection"] = "sales".into();
        shows
    };
    let mut all = Vec::new();
    for kind in ["bars", "pie", "donut"] {
        all.push((kind, of_sales(kind, Some("customer"))));
    }
    for kind in ["grouped", "stacked", "shares", "heatmap"] {
        let mut shows = of_sales(kind, Some("kind"));
        shows["plot"]["split"] = "customer".into();
        all.push((kind, shows));
    }
    let mut blocks = all[6].1.clone();
    blocks["has_blocks"] = true.into();
    all.push(("blocks", blocks));
    for kind in ["line", "area", "progression"] {
        let mut shows = of_sales(kind, Some("day"));
        shows["plot"]["bucket"] = "month".into();
        all.push((kind, shows));
    }
    let mut points = of_sales("points", Some("total"));
    points["plot"]["y"] = "weight".into();
    all.push(("points", points));
    all.push(("histogram", of_sales("histogram", Some("total"))));
    let mut number = of_sales("number", None);
    (number["plot"]["measure"], number["plot"]["field"]) = ("sum".into(), "weight".into());
    all.push(("number", number));
    // Without `select`, the rows of this text have all fields.
    let mut text = of_sales("bars", Some("customer"));
    text["of"] = json!({ "query": "sales | where total >= 0" });
    all.push(("text", text));
    let mut single = records();
    (single["collection"], single["color"]) = ("sales".into(), "kind".into());
    single["axes"] = json!(["total", "weight", "day"]);
    all.push(("records", single));
    all
}

/// The parts of an answer that stay the same when the data stays the same.
pub(super) fn shown(answer: &Answer) -> Json {
    let mut shown = answer.json();
    (shown["result"], shown["next"]) = (Json::Null, Json::Null);
    shown
}

fn check_without_late(name: &str, text: &str) {
    let fields = [LATE, VALUE, "late field", "customer name", "customer.name", "newest_field"];
    // What the server says about its own changes is not for a reader.
    for late in fields.into_iter().chain(["schema_changes", "add_fields"]) {
        assert!(!text.contains(late), "{name}: {late} is in {text}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_field_is_in_no_frame_and_ends_none() {
    let mut frames = Frames::start().await;
    fill(&frames.db);
    let mock = Mock::start(&mut frames, before);
    for (name, shows) in all_kinds() {
        mock.set(before);
        let frame = frames.publish(name, &prepared("Sales", &shows)).await;
        let session = frames.open(&frame).await;
        let mut last = frames.data(&frame.id, &session).await;
        assert_eq!(last.status, 200, "{name}: {}", last.body);
        let first = shown(&last);
        mock.queries();
        for change in [added as fn(&str, &mut Json), added_type] {
            mock.set(change);
            // The open page learns that its numbers are old, and gets new ones with the same session.
            let result = last.json()["result"].clone();
            until("the page keeps its numbers", async || {
                let answer = frames.check_result(&frame.id, &session, &result).await;
                answer.status == 200 && answer.json()["is_old"] == true
            })
            .await;
            last = frames.data(&frame.id, &session).await;
            assert_eq!(last.status, 200, "{name}: {}", last.body);
            assert_eq!(shown(&last), first, "{name}");
            check_without_late(name, &last.body);
        }
        let queries = mock.queries();
        assert!(queries.len() >= 2, "{name}: {queries:?}");
        for query in queries {
            check_without_late(name, &query);
            // Only the question for the names of the columns has all of them, and it has no rows.
            let is_selected = query.contains("| select ") || query.contains("| agg ");
            assert!(is_selected || query.ends_with("| take 0"), "{name}: {query}");
        }
        let told = frames.tested(&frame.id).await.unwrap();
        check_without_late(name, &told);
        if ["bars", "text"].contains(&name) {
            assert!(told.contains("customer city and id") && told.contains("Paris"), "{told}");
        }
        check_without_late(name, &frames.page(&frame.id).await.body);
    }
    check_without_late("script", page::script());
    check_without_late("style", page::style());
    for (path, (content, _)) in frames.files() {
        check_without_late(&path.display().to_string(), &String::from_utf8_lossy(&content));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_with_one_more_column_ends_the_numbers() {
    let mut frames = Frames::start().await;
    fill(&frames.db);
    let mock = Mock::start(&mut frames, added);
    for (name, shows) in all_kinds() {
        mock.set(added);
        let frame = frames.publish(name, &prepared("Sales", &shows)).await;
        frames.numbers(&frame).await;
        mock.set(wider);
        frames.app.results.end(&frame.id);
        let answer = frames.data(&frame.id, &frames.open(&frame).await).await;
        assert_eq!(answer.status, 403, "{name}: {}", answer.body);
        check_without_late(name, &answer.body);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_member_that_can_be_a_right_ends_a_frame_until_it_is_gone() {
    let mut frames = Frames::start().await;
    fill(&frames.db);
    let mock = Mock::start(&mut frames, before);
    let (name, shows) = all_kinds().remove(0);
    let frame = frames.publish(name, &prepared("Sales", &shows)).await;
    let session = frames.open(&frame).await;
    assert_eq!(frames.data(&frame.id, &session).await.status, 200);
    mock.set(added_member);
    until("the result stays", async || frames.check(&frame.id, &session).await.status == 403).await;
    let answer = frames.data(&frame.id, &frames.open(&frame).await).await;
    assert_eq!(answer.status, 403);
    check_without_late(name, &answer.body);
    let reason = format!("{:#}", frames.tested(&frame.id).await.unwrap_err());
    assert!(reason.contains("update the program for frames"), "{reason}");
    mock.set(added);
    until("the frame does not come back", async || {
        frames.data(&frame.id, &frames.open(&frame).await).await.status == 200
    })
    .await;
}
