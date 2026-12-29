//! A server on Google Cloud without a public address. A false `gcloud` has the account and the machines.

use std::env;
use std::fs;
use std::process::Command;

use super::remote::Remote;
use super::*;
use crate::known::List;
use crate::test_dir::TestDir;
use eframe::egui::accesskit::Role;

/// The least size of the window in `main.rs`.
const SMALLEST: Vec2 = Vec2::new(900.0, 560.0);

/// The false program says what the real one says, and writes each of its commands to a file.
const GCLOUD: &str = r#"#!/bin/sh
echo "$*" >> "$GOOGLE/words"
case "$*$(cat "$GOOGLE/one" 2>/dev/null)" in
"compute instances list --project=shop-1 "*one) echo '[{"name":"honk-1","status":"RUNNING","zone":"us-central1-a"}]'; exit ;;
esac
case "$*" in
"auth list "*) if [ -e "$GOOGLE/account" ]
    then echo '[{"account":"anna@example.com","status":"ACTIVE"}]'; else echo '[]'; fi ;;
"auth login "*) touch "$GOOGLE/account" ;;
"projects list "*) echo '[{"projectId":"shop-1"},{"projectId":"empty"}]' ;;
"compute instances list --project=shop-1 "*) echo '[{"name":"honk-1","status":"RUNNING",
    "zone":"https://www.googleapis.com/compute/v1/projects/shop-1/zones/us-central1-a"},
    {"name":"other","status":"RUNNING","zone":"europe-west1-b"},
    {"name":"old","status":"TERMINATED","zone":"europe-west1-b"}]' ;;
"compute ssh honk-1 "*" --dry-run --quiet") echo 'ssh -t -i /x/google_compute_engine anna_example_com@compute.42' ;;
"compute ssh honk-1 "*) echo 'Updating project ssh metadata...' >&2
    [ -e "$GOOGLE/account" ] || { echo 'ERROR: run: $ gcloud auth login' >&2; exit 1; } ;;
*) echo "ERROR: (gcloud) the API is not enabled" >&2; exit 1 ;;
esac
"#;

/// The environment belongs to the complete process, so the test runs in one of its own.
#[test]
fn a_tunnel_needs_only_an_account_or_three_names() {
    let dir = TestDir::new("app-tunnel");
    let (bin, ssh) = (dir.join("bin"), dir.join(".ssh"));
    fs::create_dir(&bin).unwrap();
    fs::create_dir(ssh).unwrap();
    remote::shop::program(&bin.join("gcloud"), GCLOUD);
    let path = format!("{}:{}", bin.display(), env::var("PATH").unwrap());
    let output = Command::new(env::current_exe().unwrap())
        .args(["--exact", "tests::tunnel::the_steps", "--ignored", "--nocapture"])
        .envs([("HOME", dir.as_os_str()), ("GOOGLE", dir.as_os_str()), ("PATH", path.as_ref())])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout) + String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success() && text.contains("1 passed"), "{text}");
}

#[test]
#[ignore = "a_tunnel_needs_only_an_account_or_three_names starts it with a false gcloud"]
fn the_steps() {
    let google = PathBuf::from(env::var_os("GOOGLE").unwrap());
    let words = || fs::read_to_string(google.join("words")).unwrap_or_default();
    let mut remote = Remote::with_options("app-tunnel-far", &[]);
    let file = remote.shop.dir.join("databases.json");
    let pictures = env::var_os("HONK_PICTURES").map(PathBuf::from);
    let take = |remote: &mut Remote, name: &str| {
        if let Some(folder) = &pictures {
            picture(&mut remote.shop.ui, false, &folder.join(name));
        }
    };
    let option = "Google Cloud tunnel";

    // With typed names, and a token.
    remote.restart(&file);
    remote.click("Connect to a cloud database");
    remote.click("Connect through SSH");
    assert!(!remote.shop.has("Project ID"), "each other server needs none of this");
    remote.click(option);
    assert!(!remote.shop.has("Project ID"), "the account fills them in");
    remote.click("Connect");
    remote.wait("Sign in with Google above and select your server.");
    remote.click("Enter by hand");
    take(&mut remote, "tunnel-1-fields.png");
    remote.write("Name of the machine", "honk-1");
    remote.write("Project ID", "shop-1");
    remote.write("Zone", "us-central1-a");
    remote.write("Token", &remote.token("write"));
    remote.click("Connect");
    remote.wait("Google accepts an SSH key of this computer");
    assert!(!remote.shop.has("The database gets a new user"), "the person has a token");
    assert_eq!(words(), "", "nothing changed yet");
    // Without an account, the way out is a button.
    remote.click("Connect");
    remote.wait("Sign in to Google");
    assert!(remote.shop.has("You are not signed in to Google") && !remote.shop.has("gcloud auth"));
    take(&mut remote, "tunnel-2-no-account.png");
    remote.click("Sign in to Google");
    while !google.join("account").exists() {
        std::thread::sleep(Duration::from_millis(5));
        remote.shop.ui.run_steps(2);
    }
    remote.shop.ui.run_steps(30);
    remote.click("Connect");
    remote.far.connect();
    remote.wait("orders");
    let ssh = fs::read_to_string(remote.far.dir.join("words")).unwrap();
    assert!(
        ssh.contains("anna_example_com@honk-1") && ssh.contains("--zone=us-central1-a"),
        "{ssh}"
    );
    let count = words().lines().count();

    // After the next start, one click opens it, and Google changes nothing more.
    remote.restart(&file);
    remote.next_ssh();
    remote.click("honk-1");
    remote.far.connect();
    remote.wait("orders");
    assert_eq!(words().lines().count(), count);
    assert_eq!(List::at(file.clone()).read().unwrap().len(), 1);

    // The list of the account fills the fields.
    remote.restart(&file);
    remote.click("Connect to a cloud database");
    remote.click("Connect through SSH");
    remote.click(option);
    remote.click("Sign in with Google and select your server");
    remote.wait("Signed in as anna@example.com");
    take(&mut remote, "tunnel-3-list.png");
    assert!(remote.shop.has("other") && !remote.shop.has("old"));
    remote.click("Connect");
    remote.wait("Select your server above.");
    remote.shop.ui.get_by_role_and_label(Role::RadioButton, "honk-1").click();
    remote.shop.ui.run_steps(3);
    assert!(remote.shop.has_input("honk-1"), "the connection has the name of the machine");
    remote.click("Enter by hand");
    assert!(["shop-1", "us-central1-a"].iter().all(|text| remote.shop.has_input(text)));
    remote.click("Enter by hand");
    take(&mut remote, "tunnel-4-filled.png");
    remote.click("Connect");
    remote.wait("The database gets a new user");
    take(&mut remote, "tunnel-5-what-will-change.png");

    // The only machine is selected at once, so only Connect is left. In the smallest window, all of it is visible.
    fs::write(google.join("one"), "one").unwrap();
    remote.restart(&file);
    remote.shop.ui.set_size(SMALLEST);
    remote.shop.ui.run_steps(30);
    take(&mut remote, "tunnel-6-start.png");
    remote.click("Connect to a cloud database");
    remote.click("Connect through SSH");
    remote.click(option);
    remote.click("Sign in with Google and select your server");
    remote.wait("Signed in as anna@example.com");
    take(&mut remote, "tunnel-7-only-one.png");
    let window = remote.shop.ui.ctx.content_rect();
    for (role, label) in [(Role::RadioButton, "honk-1"), (Role::Button, "Connect")] {
        let part = remote.shop.ui.get_by_role_and_label(role, label).rect();
        assert!(window.contains_rect(part), "{label}: {part}");
    }
    remote.click("Connect");
    remote.wait("The database gets a new user");
}
