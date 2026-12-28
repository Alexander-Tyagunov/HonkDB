//! Website content over HTTP and MCP: the answers, the rights, and a repeated request.

use super::notes::{call, write};
use super::*;

async fn read(server: &Server, role: Role, ask: Json) -> (u16, Json) {
    let (status, body) = server.send(role, "POST", "/v1/content", &ask.to_string()).await;
    (status, serde_json::from_str(&body).unwrap())
}

/// Sends a request with the secret of a token.
async fn send(server: &Server, secret: &str, path: &str, body: Json) -> (u16, Json) {
    let head = format!("Authorization: Bearer {secret}\r\n");
    let request = request("POST", path, &head, &body.to_string());
    let (status, body) = exchange(server.connect().await, request).await;
    (status, serde_json::from_str(&body).unwrap())
}

/// A server with two types, one page with one text, and nothing published.
async fn site() -> Server {
    let server = Server::start().await;
    let create = json!([{ "op": "create_content" }]);
    let (status, error) = write(&server, Role::Write, create.clone()).await;
    assert_eq!((status, &error["error"]["code"]), (403, &json!("not_allowed")), "{error}");
    let missing = read(&server, Role::Read, json!({ "ask": "documents" })).await;
    assert_eq!((missing.0, &missing.1["error"]["code"]), (404, &json!("no_content")));
    assert_eq!(write(&server, Role::Admin, create.clone()).await.0, 200);
    // Only a client that can make the content learns that it is there.
    let (status, error) = write(&server, Role::Write, create.clone()).await;
    assert_eq!((status, &error["error"]["code"]), (403, &json!("not_allowed")), "{error}");
    let (status, error) = write(&server, Role::Admin, create).await;
    assert_eq!((status, &error["error"]["code"]), (409, &json!("content_exists")), "{error}");
    let types = json!([
        { "op": "set_type", "name": "page", "definition": {
            "document": true, "slots": [{ "name": "main" }],
            "settings": [{ "name": "title", "type": "text" }],
            "head": { "title": "title", "lang": "en" }, "template": [{ "slot": "main" }] } },
        { "op": "set_type", "name": "text", "definition": {
            "settings": [{ "name": "text", "type": "text" }],
            "template": [{ "tag": "p", "children": [{ "value": "text" }] }] } },
    ]);
    // How all pages look needs a right of its own.
    let (status, error) = write(&server, Role::Write, types.clone()).await;
    assert_eq!((status, &error["error"]["code"]), (403, &json!("not_allowed")), "{error}");
    assert_eq!(write(&server, Role::Admin, types).await.0, 200);
    let page = json!([{ "op": "add_document", "path": "index", "block": {
        "type": "page", "settings": { "title": "Home" },
        "slots": { "main": [{ "type": "text", "settings": { "text": "Hello" } }] } } }]);
    let (status, done) = write(&server, Role::Write, page).await;
    assert_eq!((status, &done["committed"]), (200, &json!(true)), "{done}");
    assert_eq!(done["content"][0]["document"], 1, "{done}");
    server
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_edits_a_draft_and_the_admin_publishes_it() {
    let server = site().await;
    let (_, outline) =
        read(&server, Role::Read, json!({ "ask": "outline", "path": "index" })).await;
    let (revision, lines) = (&outline["revision"], outline["outline"].as_str().unwrap());
    assert!(lines.contains(" main: text \"Hello\""), "{lines}");
    let block: u64 =
        lines.lines().nth(1).unwrap().split_whitespace().next().unwrap().parse().unwrap();
    let set = |seen: &Json, text: &str| json!([{ "op": "set_block", "block": block, "seen": seen, "settings": { "text": text } }]);
    let body = json!({ "changes": set(revision, "Hi"), "dry_run": true }).to_string();
    let (status, dry) = server.send(Role::Write, "POST", "/v1/write", &body).await;
    let dry: Json = serde_json::from_str(&dry).unwrap();
    assert_eq!((status, &dry["committed"]), (200, &json!(false)), "{dry}");
    assert!(dry["content"][0].is_object(), "{dry}");
    assert_eq!(write(&server, Role::Write, set(revision, "Hi")).await.0, 200);
    let (status, error) = write(&server, Role::Write, set(revision, "Hey")).await;
    assert_eq!((status, &error["error"]["code"]), (409, &json!("record_changed")), "{error}");
    assert_eq!(read(&server, Role::Read, json!({ "ask": "pages" })).await.0, 404);

    let publish = json!({ "op": "publish", "documents": [1], "expected": null });
    let body = json!({ "changes": [publish], "dry_run": true }).to_string();
    let (status, dry) = server.send(Role::Write, "POST", "/v1/write", &body).await;
    assert_eq!(status, 200, "{dry}");
    let dry: Json = serde_json::from_str(&dry).unwrap();
    let mut publish = publish;
    publish["sha256"] = dry["content"][0]["sha256"].clone();
    let (status, error) = write(&server, Role::Write, json!([publish])).await;
    assert_eq!((status, &error["error"]["code"]), (403, &json!("not_allowed")), "{error}");
    let (status, done) = write(&server, Role::Admin, json!([publish])).await;
    assert_eq!(status, 200, "{done}");
    let (_, pages) = read(&server, Role::Read, json!({ "ask": "pages" })).await;
    let html = pages["pages"][0]["html"].as_str().unwrap();
    assert!(html.contains("<p>Hi</p>"), "{html}");

    // No other way changes a block, and a program sees this in the schema.
    let direct = json!([{ "op": "update", "collection": "content_blocks", "id": block,
        "record": { "text": "x" } }]);
    for role in [Role::Write, Role::Admin] {
        let (status, error) = write(&server, role, direct.clone()).await;
        assert!(status >= 400, "{error}");
    }
    let (_, schema) = server.send(Role::Write, "GET", "/v1/schema", "").await;
    let schema: Json = serde_json::from_str(&schema).unwrap();
    for collection in schema["collections"].as_array().unwrap() {
        let name = collection["name"].as_str().unwrap();
        if name.starts_with("content_") {
            let access = if name == "content_media" { "write" } else { "read" };
            assert_eq!(collection["access"], access, "{name}");
        }
    }
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repeated_request_adds_no_second_document() {
    let server = site().await;
    let page = json!({ "changes": [{ "op": "add_document", "path": "about",
        "block": { "type": "page" } }] })
    .to_string();
    let head =
        format!("{}Idempotency-Key: 0123456789abcdef01234567\r\n", server.login(Role::Write));
    for _ in 0..2 {
        let request = request("POST", "/v1/write", &head, &page);
        let (status, body) = exchange(server.connect().await, request).await;
        assert_eq!(status, 200, "{body}");
    }
    let (_, all) = read(&server, Role::Read, json!({ "ask": "documents" })).await;
    assert_eq!(all["documents"].as_array().unwrap().len(), 2, "{all}");
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_role_gives_each_client_only_its_part() {
    let server = site().await;
    let editor = "read content_types, content_versions, content_published, content_facts, \
                  content_public_media, content_site; write content_documents, content_blocks, \
                  content_media";
    let program = "read content_versions, content_published, content_facts, content_public_media, \
                   content_site";
    let roles = json!([{ "op": "set_roles", "roles": [
        { "name": "editor", "rule": editor }, { "name": "program", "rule": program },
        { "name": "other", "rule": "write items" } ] }]);
    let (status, body) = write(&server, Role::Admin, roles).await;
    assert_eq!(status, 200, "{body}");
    let path = server.dir.join("shop.honk");
    let token = |name: &str| users::add_app(&path, name, Role::Write, Some(name), Some(1)).unwrap();
    let [editor, program, other] = ["editor", "program", "other"].map(token);

    let add = json!({ "changes": [{ "op": "add_document", "path": "new",
        "block": { "type": "page" } }] });
    assert_eq!(send(&server, &editor, "/v1/write", add.clone()).await.0, 200);
    let (status, error) = send(&server, &program, "/v1/write", add.clone()).await;
    assert!(status == 403 || status == 404 || status == 400, "{error}");
    let publish = json!({ "changes": [{ "op": "publish", "documents": [1], "expected": null }],
        "dry_run": true });
    let mut real = publish.clone();
    let (status, dry) = send(&server, &editor, "/v1/write", publish).await;
    if status == 200 {
        real["changes"][0]["sha256"] = dry["content"][0]["sha256"].clone();
    }
    real["dry_run"] = false.into();
    assert!(send(&server, &editor, "/v1/write", real).await.0 >= 400);
    let versions = json!({ "ask": "versions" });
    let drafts = json!({ "ask": "documents" });
    assert_eq!(send(&server, &program, "/v1/content", versions.clone()).await.0, 200);
    assert!(send(&server, &program, "/v1/content", drafts.clone()).await.0 >= 400);

    // This client does not hear that there is a website.
    let (_, seen) = send(&server, &other, "/v1/content", drafts).await;
    assert_eq!(seen["error"]["message"], "the database has no website content");
    let list = rpc("tools/list", &json!({}));
    let head = format!("Authorization: Bearer {other}\r\n");
    let (_, tools) = exchange(server.connect().await, request("POST", "/mcp", &head, &list)).await;
    assert!(
        tools.contains("\"write\"") && !tools.contains("content_") && !tools.contains("website")
    );
    server.stop().await;
}

/// Shared settings change types, so they have the same right as a type.
#[tokio::test(flavor = "multi_thread")]
async fn only_an_admin_changes_shared_settings() {
    let server = site().await;
    let set = |most: u64, expected: Json| {
        json!([{ "op": "set_settings", "name": "space", "expected": expected,
            "settings": [{ "name": "top", "type": "number", "max": most, "default": 1 }] }])
    };
    let first = write(&server, Role::Admin, set(5, Json::Null)).await.1["content"][0].clone();
    let sha256 = &first["sha256"];
    let change = set(9, sha256.clone());
    let delete = json!([{ "op": "delete_settings", "name": "space", "expected": sha256 }]);
    for operation in [&change, &delete] {
        let (status, error) = write(&server, Role::Write, operation.clone()).await;
        assert_eq!((status, &error["error"]["code"]), (403, &json!("not_allowed")), "{error}");
        let body = json!({ "changes": operation, "dry_run": true }).to_string();
        assert_eq!(server.send(Role::Write, "POST", "/v1/write", &body).await.0, 200);
        assert!(write(&server, Role::Read, operation.clone()).await.0 >= 400);
    }
    let uses = json!([{ "op": "set_type", "name": "box", "definition": { "use": ["space"] } }]);
    assert_eq!(write(&server, Role::Admin, uses).await.0, 200);
    let (status, done) = write(&server, Role::Admin, change).await;
    assert_eq!((status, &done["content"][0]["types"][0]["type"]), (200, &json!("box")), "{done}");
    let (status, error) = write(&server, Role::Admin, set(8, sha256.clone())).await;
    assert_eq!((status, &error["error"]["code"]), (409, &json!("record_changed")), "{error}");
    let (_, list) = read(&server, Role::Read, json!({ "ask": "settings" })).await;
    assert_eq!(list["settings"][0]["used_by"], json!(["box"]), "{list}");

    // An agent has the same operations with its own tool.
    let old = list["settings"][0]["sha256"].clone();
    let change = json!({ "changes": set(7, old), "dry_run": true });
    let (done, is_error) = call(&server, &server.tokens[1], "edit_content", &change).await;
    assert!(!is_error && done["content"][0]["changed"] == true, "{done}");
    server.stop().await;
}

/// A publisher can write all collections of a version, but nothing brings back what is erased.
#[tokio::test(flavor = "multi_thread")]
async fn only_the_owner_can_erase_a_version() {
    let server = site().await;
    let rule = "read content_types, content_documents, content_blocks, content_media; write \
                content_versions, content_published, content_facts, content_public_media, \
                content_site";
    let roles = json!([{ "op": "set_roles", "roles": [{ "name": "publisher", "rule": rule }] }]);
    assert_eq!(write(&server, Role::Admin, roles).await.0, 200);
    let path = server.dir.join("shop.honk");
    let secret =
        users::add_app(&path, "publisher", Role::Write, Some("publisher"), Some(1)).unwrap();
    for expected in [Json::Null, json!(1)] {
        let mut publish = json!({ "op": "publish", "documents": [1], "expected": expected });
        let body = json!({ "changes": [publish], "dry_run": true });
        let (status, dry) = send(&server, &secret, "/v1/write", body).await;
        assert_eq!(status, 200, "{dry}");
        publish["sha256"] = dry["content"][0]["sha256"].clone();
        let body = json!({ "changes": [publish] });
        let (status, done) = send(&server, &secret, "/v1/write", body).await;
        assert_eq!(status, 200, "{done}");
        let title = json!([{ "op": "add_blocks", "at": { "into": 1, "slot": "main" },
            "blocks": [{ "type": "text", "settings": { "text": "More" } }] }]);
        assert_eq!(write(&server, Role::Write, title).await.0, 200);
    }
    let erase = json!([{ "op": "erase_version", "version": 1 }]);
    let body = json!({ "changes": erase });
    let (status, error) = send(&server, &secret, "/v1/write", body).await;
    assert_eq!((status, &error["error"]["code"]), (403, &json!("not_allowed")), "{error}");
    assert!(error.to_string().contains("only the owner"), "{error}");
    let body = json!({ "changes": erase, "dry_run": true });
    let (status, dry) = send(&server, &secret, "/v1/write", body).await;
    assert_eq!(status, 200, "{dry}");
    let (status, done) = write(&server, Role::Admin, erase).await;
    assert_eq!((status, &done["content"][0]["version"]), (200, &json!(1)), "{done}");
    server.stop().await;
}

/// All that an editor in a browser needs, with only requests: an upload, a new block with a name, a
/// dry run, a publish, and the published file by its SHA-256.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_does_all_of_it_with_requests() {
    let server = site().await;
    let shape = json!([{ "op": "set_type", "name": "shape", "definition": {
        "slots": [{ "name": "in" }], "settings": [{ "name": "model", "type": "file" }],
        "template": [{ "slot": "in" }] } }]);
    assert_eq!(write(&server, Role::Admin, shape).await.0, 200);
    let file =
        json!([{ "op": "insert", "collection": "content_media", "record": { "name": "a" } }]);
    assert_eq!(write(&server, Role::Write, file).await.0, 200);
    let place = "/v1/file?collection=content_media&id=1&field=file";
    let (status, error) = server.send(Role::Write, "PUT", place, "solid cube").await;
    assert_eq!(status, 200, "{error}");
    let changes = json!([
        { "op": "add_blocks", "at": { "into": 1, "slot": "main" },
            "blocks": [{ "type": "shape", "as": "a", "settings": { "model": 1 } }] },
        { "op": "move_block", "block": 2, "seen": 1, "at": { "into": "a", "slot": "in" } }]);
    let (status, done) = write(&server, Role::Write, changes).await;
    assert_eq!((status, &done["content"][0]["names"]), (200, &json!({ "a": 3 })), "{done}");

    let mut publish = json!({ "op": "publish", "documents": [1], "expected": null });
    let body = json!({ "changes": [publish], "dry_run": true }).to_string();
    let (_, dry) = server.send(Role::Admin, "POST", "/v1/write", &body).await;
    let dry: Json = serde_json::from_str(&dry).unwrap();
    let files = &dry["content"][0]["changes"][0]["files_as_uploaded"];
    assert_eq!(files, &json!([{ "media": 1, "bytes": 10 }]), "{dry}");
    publish["sha256"] = dry["content"][0]["sha256"].clone();
    assert_eq!(write(&server, Role::Admin, json!([publish])).await.0, 200);

    let (_, pages) = read(&server, Role::Read, json!({ "ask": "pages" })).await;
    let sha256 = &pages["pages"][0]["media"]["1"]["sha256"];
    let query = "content_public_media | where sha256 = $sha | select id";
    let body = json!({ "query": query, "params": { "sha": sha256 } }).to_string();
    let (_, found) = server.send(Role::Read, "POST", "/v1/query", &body).await;
    let found: Json = serde_json::from_str(&found).unwrap();
    let id = found["rows"][0][0].as_str().unwrap();
    let place = format!("/v1/file?collection=content_public_media&id={id}&field=file");
    assert_eq!(server.send(Role::Read, "GET", &place, "").await, (200, "solid cube".to_owned()));

    let (_, first) = read(&server, Role::Read, json!({ "ask": "drafts", "first": true })).await;
    assert_eq!(first["documents"][0]["blocks"].as_array().unwrap().len(), 1, "{first}");
    // This database has no history.
    let earlier = json!({ "ask": "draft", "document": 1, "revision": 1 });
    let (status, earlier) = read(&server, Role::Read, earlier).await;
    assert!(status >= 400 && earlier.to_string().contains("history"), "{status} {earlier}");
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_has_two_tools_for_the_website_and_cannot_erase() {
    let server = Server::start().await;
    let list = rpc("tools/list", &json!({}));
    let (_, tools) = server.send(Role::Write, "POST", "/mcp", &list).await;
    assert!(!tools.contains("\"edit_content\""), "{tools}");
    server.stop().await;

    let server = site().await;
    let (_, tools) = server.send(Role::Read, "POST", "/mcp", &list).await;
    assert!(tools.contains("\"content\"") && !tools.contains("\"edit_content\""), "{tools}");
    let (_, tools) = server.send(Role::Write, "POST", "/mcp", &list).await;
    assert!(tools.contains("\"edit_content\""), "{tools}");
    // A write waits for others, so it must not be on a thread for queries.
    let (_, all) = server.send(Role::Admin, "POST", "/mcp", &list).await;
    let all: Json = serde_json::from_str(&all).unwrap();
    for tool in all["result"]["tools"].as_array().unwrap() {
        let is_read = tool["annotations"]["readOnlyHint"].as_bool().unwrap();
        let name = tool["name"].as_str().unwrap();
        assert_ne!(crate::mcp::tools::is_write(name), is_read, "{name}");
    }
    let secret = &server.tokens[1];
    let (text, _) = call(&server, secret, "describe", &json!({})).await;
    let text = text.as_str().unwrap();
    assert!(
        text.contains("the content of a website (") && text.contains("content_media"),
        "{text}"
    );
    assert!(!text.contains("\ncontent_blocks ("), "{text}");

    let (found, is_error) =
        call(&server, secret, "content", &json!({ "ask": "find", "words": "hello" })).await;
    assert!(!is_error, "{found}");
    let found = &found["blocks"][0];
    let change = json!({ "changes": [{ "op": "set_block", "block": found["block"],
        "seen": found["revision"], "settings": { "text": "Hi" } }], "reason": "shorter" });
    let (done, is_error) = call(&server, secret, "edit_content", &change).await;
    assert!(!is_error && done["content"][0].is_object(), "{done}");
    let (old, is_error) = call(&server, secret, "edit_content", &change).await;
    assert!(is_error && old["error"]["code"] == "record_changed", "{old}");
    let publish = json!({ "changes": [{ "op": "publish", "documents": [1], "expected": null }],
        "dry_run": true });
    let (dry, is_error) = call(&server, secret, "edit_content", &publish).await;
    assert!(!is_error && dry["content"][0]["changes"][0]["change"] == "new", "{dry}");
    let erase = json!({ "changes": [{ "op": "erase_version", "version": 1 }] });
    let (error, is_error) = call(&server, secret, "edit_content", &erase).await;
    assert!(is_error && error.to_string().contains("not for agents"), "{error}");
    server.stop().await;
}
