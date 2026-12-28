//! Who can publish a live view, and when it ends.

use std::fs;
use std::os::unix::fs::PermissionsExt;

use honk_views::{Id, Shelf};

use super::*;

const POST: &str = "POST";

/// A server with 6 items, whose name is the one group of the chart.
async fn start() -> Server {
    let dir = new_dir();
    let views = dir.join("views");
    fs::create_dir(&views).unwrap();
    fs::set_permissions(&views, fs::Permissions::from_mode(0o750)).unwrap();
    let db = Database::create(dir.join("shop.honk")).unwrap();
    let server = Server::start_with(dir, db, None).await;
    for _ in 0..6 {
        assert_eq!(server.insert(Role::Write, "pen").await.0, 200);
    }
    server
}

fn draft() -> Json {
    json!({
        "title": "Items", "collection": "items", "website": null, "refresh_minutes": 60,
        "is_exact": false, "days": 30,
        "plot": {
            "kind": "bars", "x": "name", "y": null, "bucket": null, "split": null, "measure": "count",
            "field": null, "order": "natural", "limit": null,
        },
    })
}

impl Server {
    async fn act(&self, role: Role, act: &Json) -> (u16, Json) {
        let (status, text) = self.send(role, POST, "/v1/views", &act.to_string()).await;
        (status, serde_json::from_str(&text).unwrap())
    }

    async fn publish(&self, role: Role) -> Id {
        let (status, preview) =
            self.act(role, &json!({ "act": "preview", "draft": draft() })).await;
        assert_eq!((status, &preview["names"]), (200, &json!(["pen"])), "{preview}");
        let act = json!({
            "act": "publish", "id": null, "draft": draft(), "confirmed": preview["confirmed"],
        });
        let (status, answer) = self.act(role, &act).await;
        assert_eq!(status, 200, "{answer}");
        Id::read(answer["id"].as_str().unwrap()).unwrap()
    }

    /// Waits until the first view has this state.
    async fn wait_for(&self, state: &str) -> Json {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let (status, text) = self.send(Role::Read, "GET", "/v1/views", "").await;
            let listing: Json = serde_json::from_str(&text).unwrap();
            assert_eq!(status, 200, "{listing}");
            if listing["views"][0]["state"] == state {
                return listing;
            }
            assert!(Instant::now() < end, "{listing}");
            sleep(Duration::from_millis(50)).await;
        }
    }

    fn has_page(&self, id: &Id) -> bool {
        Shelf::open(&self.dir.join("views")).unwrap().read(id).is_ok()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_token_with_the_right_publishes_and_its_views_end_with_it() {
    let server = start().await;
    let preview = json!({ "act": "preview", "draft": draft() });
    for role in [Role::Read, Role::Write] {
        let (status, answer) = server.act(role, &preview).await;
        assert_eq!((status, &answer["error"]["code"]), (403, &json!("forbidden")), "{role:?}");
    }
    let id = server.publish(Role::Admin).await;
    let listing = server.wait_for("shown").await;
    assert_eq!(listing["views"][0]["by"], "Admin");
    assert_eq!(listing["can_publish"], false, "the list is for the token that asks");
    assert!(server.has_page(&id));
    let (status, _) = server.act(Role::Read, &json!({ "act": "stop", "id": id })).await;
    assert_eq!((status, server.has_page(&id)), (403, true));
    let (status, _) = server.act(Role::Admin, &json!({ "act": "remove", "id": id })).await;
    assert_eq!((status, server.has_page(&id)), (200, false));

    // The owner permits one token by its name, and takes the right away again.
    let db = server.dir.join("shop.honk");
    let permit = |off| users::Command::Publish {
        at: users::At::file(db.clone()),
        name: "Write".into(),
        off,
    };
    users::run(permit(false)).unwrap();
    let id = server.publish(Role::Write).await;
    server.wait_for("shown").await;
    users::run(permit(true)).unwrap();
    server.wait_for("stopped").await;
    // The list knows it first, and the page goes right after it.
    let end = Instant::now() + Duration::from_secs(5);
    while server.has_page(&id) {
        assert!(Instant::now() < end, "the page is still there");
        sleep(Duration::from_millis(10)).await;
    }
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_token_with_a_role_sees_no_live_view() {
    let server = start().await;
    let role = honk_core::Role { name: "clerk".into(), rule: "read items".into() };
    server.db.change(move |writer| writer.set_roles(vec![role.clone()])).unwrap();
    let db = server.dir.join("shop.honk");
    let secret = users::add_app(&db, "ada", Role::Write, Some("clerk"), None).unwrap();
    let permit =
        users::Command::Publish { at: users::At::file(db), name: "ada".into(), off: false };
    assert!(users::run(permit).is_err());
    let head = format!("Authorization: Bearer {secret}\r\n");
    for (method, body) in [("GET", ""), (POST, "{\"act\":\"stop\",\"id\":\"\"}")] {
        let request = request(method, "/v1/views", &head, body);
        assert_eq!(exchange(server.connect().await, request).await.0, 403, "{method}");
    }
    server.stop().await;
}
