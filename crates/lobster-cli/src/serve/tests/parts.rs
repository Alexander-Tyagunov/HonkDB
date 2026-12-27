//! `tests/conformance/parts.ndjson` says which part of the product has which feature. These tests
//! compare it with the code, so a new feature cannot forget a part. The README beside it has the form.
//!
//! Some lists are private to another crate, so the tests read them in its source.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use serde_json::{Value as Json, json};

use super::{Server, rpc};
use crate::changes::Change;
use crate::users::Role;

type Names = BTreeSet<String>;

const LIST: &str = include_str!("../../../../../tests/conformance/parts.ndjson");
const CONTRACT: &str = include_str!("../../../../../docs/api/openapi.yaml");
const ROUTES: &str = include_str!("../route.rs");
const PARSER: &str = include_str!("../../../../lobster-core/src/query/parser.rs");
const FUNCTIONS: &str = include_str!("../../../../lobster-core/src/query/functions.rs");
const BINDER: &str = include_str!("../../../../lobster-core/src/query/bind.rs");
const EDITOR: &str = include_str!("../../../../lobster-app/src/suggest.rs");
const WEB_API: &str = include_str!("../../web/api.rs");
const WEB_EDITOR: &str = include_str!("../../web/pages/suggest.js");

/// The kinds of a line, with its members apart from `kind` and `name`.
const KINDS: [(&str, &[&str]); 4] = [
    ("operation", &["desktop", "web", "mcp", "sdk"]),
    ("address", &["sdk"]),
    ("word", &["desktop", "web", "mcp"]),
    ("answer", &["members"]),
];
const ADD: &str = "Each new feature needs its line in tests/conformance/parts.ndjson";

/// The lines of one kind, by their names.
fn lines(kind: &str) -> BTreeMap<String, Json> {
    let mut found = BTreeMap::new();
    for text in LIST.lines() {
        let line: Json = serde_json::from_str(text).unwrap();
        let known = KINDS.iter().find(|(known, _)| line["kind"] == *known);
        let (_, parts) = known.unwrap_or_else(|| panic!("unknown kind: {text}"));
        let members: BTreeSet<_> = line.as_object().unwrap().keys().map(String::as_str).collect();
        let needed: BTreeSet<_> = ["kind", "name"].iter().chain(*parts).copied().collect();
        assert_eq!(members, needed, "{text}");
        if line["kind"] == kind {
            let name = line["name"].as_str().unwrap().to_owned();
            assert!(found.insert(name, line).is_none(), "two lines: {text}");
        }
    }
    found
}

/// A part that does not have a feature says why.
fn has(line: &Json, part: &str) -> bool {
    let state = line[part].as_str().unwrap();
    let reason = state.strip_prefix("no: ").or_else(|| state.strip_prefix("later: "));
    let is_known = match reason {
        Some(reason) => !reason.trim().is_empty(),
        None => state == "yes" || part == "sdk" && state == "raw",
    };
    assert!(is_known, "'{state}' is not a state of {part}: {line}");
    reason.is_none()
}

fn same(place: &str, listed: &Names, found: &Names, help: &str) {
    let new: Vec<_> = found.difference(listed).collect();
    let gone: Vec<_> = listed.difference(found).collect();
    let is_same = new.is_empty() && gone.is_empty();
    assert!(is_same, "{place}: not in the list: {new:?}, only in the list: {gone:?}. {help}");
}

fn names(lines: &BTreeMap<String, Json>) -> Names {
    lines.keys().cloned().collect()
}

/// The names of the lines where this part has the feature.
fn names_with(lines: &BTreeMap<String, Json>, part: &str) -> Names {
    let lines = lines.iter().filter(|(_, line)| has(line, part));
    lines.map(|(name, _)| name.clone()).collect()
}

/// The texts in quotes in the first block between `start` and `end`.
fn quoted(source: &str, start: &str, end: &str) -> Names {
    let (_, rest) = source.split_once(start).unwrap_or_else(|| panic!("{start} is not there"));
    let (block, _) = rest.split_once(end).unwrap_or_else(|| panic!("{end} is not there"));
    block.split('"').skip(1).step_by(2).map(str::to_owned).collect()
}

/// The tools as an agent with all rights sees them.
async fn tool(server: &Server, name: &str) -> Json {
    let list = rpc("tools/list", &json!({}));
    let (status, body) = server.send(Role::Admin, "POST", "/mcp", &list).await;
    assert_eq!(status, 200, "{body}");
    let answer: Json = serde_json::from_str(&body).unwrap();
    let tools = answer["result"]["tools"].as_array().unwrap();
    tools.iter().find(|tool| tool["name"] == name).unwrap().clone()
}

/// The source of the desktop app without its tests. Without spaces, the form of a call does not matter.
fn desktop() -> String {
    let mut source = String::new();
    let mut dirs = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("../lobster-app/src")];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.ends_with("tests") || path.ends_with("tests.rs") {
                continue;
            }
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|kind| kind == "rs") {
                let text = fs::read_to_string(path).unwrap();
                let code = text.split("\n#[cfg(test)]\nmod ").next().unwrap_or_default();
                source.extend(code.split_whitespace());
            }
        }
    }
    source
}

/// The start of the call in the desktop app. Most operations have the name of the function.
fn call(operation: &str) -> String {
    match operation {
        "set_time_zone" => "writer.set_zone(".into(),
        "keep_history" => "writer.set_history(Some(".into(),
        "remove_history" => "writer.set_history(None".into(),
        _ => format!("writer.{operation}("),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn each_part_has_the_operations_of_the_list() {
    let listed = lines("operation");
    // The error for an unknown operation has all names.
    let error = serde_json::from_value::<Change>(json!({ "op": "" })).err().unwrap().to_string();
    let known: Names = error.split('`').skip(3).step_by(2).map(str::to_owned).collect();
    assert!(known.contains("insert"), "{error}");
    same("The server", &names(&listed), &known, ADD);

    let (_, other) = CONTRACT.split_once("\n    OtherChange:\n").unwrap();
    let (_, other) = other.split_once("enum: [").unwrap();
    let (other, _) = other.split_once(']').unwrap();
    let single = CONTRACT.split("op: { const: ").skip(1);
    let single = single.map(|rest| rest.split(' ').next().unwrap_or_default());
    let contract: Names = other.split(", ").chain(single).map(str::to_owned).collect();
    same("docs/api/openapi.yaml", &known, &contract, "It must have each operation.");

    let server = Server::start().await;
    let write = tool(&server, "write").await;
    server.stop().await;
    let shown = &write["inputSchema"]["properties"]["changes"]["items"]["properties"]["op"]["enum"];
    let shown = shown.as_array().unwrap().iter().map(|name| name.as_str().unwrap().to_owned());
    let help = "Correct the tool write, or the member mcp of the line.";
    same("The tools for agents", &names_with(&listed, "mcp"), &shown.collect(), help);

    let source = desktop();
    let called = listed.keys().filter(|name| source.contains(&call(name))).cloned().collect();
    let help = "Correct the desktop app, or the member desktop of the line.";
    same("The desktop app", &names_with(&listed, "desktop"), &called, help);

    let permitted = quoted(WEB_API, "const CHANGES: ", "];");
    let help = "Correct CHANGES in web/api.rs, or the member web of the line.";
    same("The web app", &names_with(&listed, "web"), &permitted, help);
    // The repository of each SDK compares this member with its own calls.
    names_with(&listed, "sdk");
}

#[test]
fn each_address_is_in_the_list_and_in_the_contract() {
    let listed = lines("address");
    let mut routes = quoted(ROUTES, "match path {", "_ => return None");
    same("The server", &names(&listed), &routes, ADD);
    names_with(&listed, "sdk");
    // The Model Context Protocol has its own contract.
    routes.remove("/mcp");
    let paths = CONTRACT.lines().filter(|line| line.starts_with("  /"));
    let paths = paths.map(|line| line.trim().trim_end_matches(':').to_owned()).collect();
    same("docs/api/openapi.yaml", &routes, &paths, "It must have each address.");
}

#[tokio::test(flavor = "multi_thread")]
async fn each_part_knows_the_words_of_a_query() {
    let listed = lines("word");
    let mut known = quoted(PARSER, "const STAGES: ", "];");
    known.extend(quoted(PARSER, "Token::Word(word) => match", "_ => return None"));
    known.extend(quoted(FUNCTIONS, "const FUNCTIONS: ", "];"));
    known.extend(quoted(BINDER, "const AGGREGATES: ", "];"));
    // The parser reads these two apart from the other operators.
    known.extend(["in", "not"].map(str::to_owned));
    same("LobsterQuery", &names(&listed), &known, ADD);

    for (part, editor) in [("desktop", EDITOR), ("web", WEB_EDITOR)] {
        let mut suggested = quoted(editor, "const STAGES", "];");
        let words = quoted(editor, "const WORDS", "];");
        suggested.extend(words.iter().map(|word| word.trim_end_matches(['(', ')']).to_owned()));
        let suggested = suggested.intersection(&known).cloned().collect();
        let help = "Correct the suggestions of the editor, or this member of the line.";
        same(part, &names_with(&listed, part), &suggested, help);
    }

    let server = Server::start().await;
    let query = tool(&server, "query").await;
    server.stop().await;
    let text = query["description"].as_str().unwrap();
    let explained: Names =
        text.split(|c: char| !c.is_alphanumeric() && c != '_').map(str::to_owned).collect();
    let explained = explained.intersection(&known).cloned().collect();
    let help = "Correct the help of the tool query, or the member mcp of the line.";
    same("The tools for agents", &names_with(&listed, "mcp"), &explained, help);
}

/// Adds the path of each member, such as `limits.rows`. The items of a list have its path.
fn add_members(json: &Json, path: &str, found: &mut Names) {
    match json {
        Json::Object(object) => {
            for (name, value) in object {
                let path = if path.is_empty() { name.clone() } else { format!("{path}.{name}") };
                add_members(value, &path, found);
                found.insert(path);
            }
        }
        Json::Array(items) => items.iter().for_each(|item| add_members(item, path, found)),
        _ => {}
    }
}

/// A frame on a web page can be older than the server, and refuses an answer with an unknown member.
#[tokio::test(flavor = "multi_thread")]
async fn no_new_member_surprises_a_frame() {
    let listed = lines("answer");
    let server = Server::start().await;
    // A member that is only sometimes there must be in this example.
    let changes = json!({ "changes": [
        { "op": "keep_history", "days": 90 },
        { "op": "create_memory", "collection": "notes" },
        { "op": "create_collection", "collection": "bills",
          "fields": [
            { "name": "number", "type": "string", "auto": "B-{0000}" },
            { "name": "status", "type": "choice [open, paid]", "default": "open" },
            { "name": "issued", "type": "date" },
            { "name": "due", "type": "date", "default_expression": "issued + 14" }],
          "computed": [{ "name": "label", "expression": "number" }],
          "checks": [{ "condition": "issued = null or issued <= due", "message": "too early" }],
          "unique_together": [["number", "issued"]] },
    ] });
    let (status, body) = server.send(Role::Admin, "POST", "/v1/write", &changes.to_string()).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(names(&listed), Names::from(["/v1/info", "/v1/schema"].map(str::to_owned)));
    for (path, line) in &listed {
        let (status, body) = server.send(Role::Admin, "GET", path, "").await;
        assert_eq!(status, 200, "{body}");
        let mut found = Names::new();
        add_members(&serde_json::from_str(&body).unwrap(), "", &mut found);
        let members = line["members"].as_array().unwrap().iter();
        let members = members.map(|name| name.as_str().unwrap().to_owned()).collect();
        let help = "A new member stops every published frame. Change the frames first, and release \
                    both together.";
        same(path, &members, &found, help);
    }
    server.stop().await;
}
