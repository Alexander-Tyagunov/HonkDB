//! Live views through the web server.

use super::*;

/// WEB-23
#[tokio::test(flavor = "multi_thread")]
async fn only_publishing_a_live_view_needs_a_recent_password() {
    let web = Web::start().await;
    let anna = web.sign_in("anna").await;
    // In a test, a password is recent for 5 seconds.
    web.hands.at(Duration::from_secs(5));
    let code = async |act: &str, id: Option<&str>| {
        let act = json!({ "act": act, "id": id });
        let answer = web.call(&anna, "/api/views-change", &act).await;
        (answer.status, answer.json()["error"]["code"].as_str().unwrap().to_owned())
    };
    // The database server of this test makes no live views, so this answer comes from it.
    let passed_on = (409, "no_views".to_owned());
    for id in [None, Some(LABEL)] {
        assert_eq!(code("publish", id).await, (403, "password_needed".into()), "{id:?}");
    }
    for act in ["preview", "stop", "remove"] {
        assert_eq!(code(act, Some(LABEL)).await, passed_on, "{act}");
    }
    let confirm = json!({ "password": PASSWORD });
    assert_eq!(web.call(&anna, "/api/confirm", &confirm).await.status, 200);
    assert_eq!(code("publish", None).await, passed_on);
}
