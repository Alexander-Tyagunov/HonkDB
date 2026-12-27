//! The same queries as for the server, see `tests/conformance/README.md`.

use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn a_query_means_the_same_in_the_web_app() {
    let cases = include_str!("../../../../../tests/conformance/language.json");
    let cases: Json = serde_json::from_str(cases).unwrap();
    let web = Web::start().await;
    let anna = web.sign_in("anna").await;
    let (data, queries) = cases["cases"].as_array().unwrap().split_first().unwrap();
    // The web app fills no new collection in the request that makes it.
    let changes = data["json"]["changes"].as_array().unwrap().iter();
    let (new, records): (Vec<_>, Vec<_>) =
        changes.partition(|change| change["op"] == "create_collection");
    for changes in [new, records] {
        let made = web.call(&anna, "/api/write", &json!({ "changes": changes })).await;
        assert_eq!(made.status, 200, "{}", made.body);
    }
    for case in queries {
        let (wanted, name) = (&case["answer"], &case["name"]);
        let answer = web.call(&anna, "/api/query", &case["json"]).await;
        assert_eq!(answer.status, wanted["status"], "{name}: {}", answer.body);
        let json = answer.json();
        assert_eq!(json["error"]["code"], wanted["code"], "{name}: {json}");
        for part in ["start", "end"] {
            assert_eq!(json["error"][part], wanted["has"]["error"][part], "{name}: {json}");
        }
        for part in ["columns", "types", "rows"] {
            assert_eq!(json[part], wanted["has"][part], "{name}");
        }
    }
}
