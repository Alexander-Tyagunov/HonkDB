//! `honk connection`, and the commands with `saved:NAME`. On the other systems, the tokens go to the store of the person.

#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::fs;

use common::shop::{Shop, text};

#[test]
fn a_connection_is_saved_one_time_and_then_has_only_a_name() {
    let shop = Shop::new("connection", &[]);
    let port = shop.address.rsplit_once(':').unwrap().1;
    let run = |args: &[&str]| {
        let mut command = shop.command(args);
        // No store of the system, so the secrets are in the folder of the test.
        command.env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent");
        let output = command.env("XDG_CONFIG_HOME", shop.dir.join("config")).output().unwrap();
        (output.status.success(), text(&output.stdout), text(&output.stderr))
    };
    let add = |name: &str, token: &str| {
        run(&[
            "connection",
            "add",
            name,
            "--host",
            "127.0.0.1",
            "--port",
            port,
            "--token-file",
            token,
        ])
    };
    let file = |name: &str| fs::read_to_string(shop.dir.join("config/HonkDB").join(name));
    let wrong = shop.dir.join("wrong");
    common::shop::private(&wrong, b"hnk_wrong\n");
    assert!(!add("my shop", wrong.to_str().unwrap()).0);
    assert!(file("connections.json").is_err(), "only a connection that worked is saved");

    let (is_good, _, note) = add("my shop", "write");
    assert!(is_good && note.contains("without encryption"), "{note}");
    assert!(!add("my shop", "write").0 && !add("another name", "write").0);
    let token = fs::read_to_string(shop.dir.join("write")).unwrap();
    for name in ["databases.json", "connections.json", "labels.json"] {
        assert!(!file(name).unwrap().contains(token.trim()), "{name}");
    }
    let (_, list, _) = run(&["connection", "list"]);
    assert_eq!(list, format!("my shop  Local   127.0.0.1, port {port}\n"));
    let (_, list, _) = run(&["connection", "list", "--json"]);
    let list = serde_json::from_str::<serde_json::Value>(&list).unwrap();
    let port = port.parse::<u16>().unwrap();
    assert_eq!(
        list,
        serde_json::json!({
            "name": "my shop", "address": "saved:my shop", "where": "Local", "host": "127.0.0.1", "port": port,
        })
    );

    let query = |place: &str| run(&["query", place, "orders | select name"]);
    assert!(query("saved:my shop").1.contains("Cy"), "{:?}", query("saved:my shop"));
    assert!(query("saved:other").2.contains("there is no saved connection other"));
    // The token is only for the saved address.
    let (is_good, _, error) = run(&["query", "saved:my shop", "orders", "--server-port", "1"]);
    assert!(!is_good && !error.is_empty());

    assert!(run(&["connection", "remove", "my shop"]).0);
    assert!(!query("saved:my shop").0);
    assert_eq!(file("credentials.json").unwrap().trim(), "{}");
    assert!(!shop.dir.join("words").exists(), "no ssh");
}
