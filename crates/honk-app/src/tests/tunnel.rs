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
"compute instances list "*--project=shop-1*long) printf '[{"name":"%s","status":"RUNNING","zone":"northamerica-northeast1-a"}]' "$LONG"; exit ;;
"compute instances list "*--project=shop-1*one) echo '[{"name":"honk-1","status":"RUNNING","zone":"us-central1-a"}]'; exit ;;
esac
case "$*" in
"auth list "*) if [ -e "$GOOGLE/account" ]
    then echo '[{"account":"anna@example.com","status":"ACTIVE"}]'; else echo '[]'; fi ;;
"auth login "*) touch "$GOOGLE/account" ;;
"projects list "*) echo '[{"projectId":"shop-1"},{"projectId":"empty"},{"projectId":"slow"}]' ;;
"compute instances list "*--project=slow*) while [ -e "$GOOGLE/slow" ]; do sleep 0.05; done; echo '[]' ;;
"compute instances list "*--project=shop-1*) echo '[{"name":"honk-1","status":"RUNNING",
    "zone":"https://www.googleapis.com/compute/v1/projects/shop-1/zones/us-central1-a"},
    {"name":"other","status":"RUNNING","zone":"europe-west1-b"},
    {"name":"old","status":"TERMINATED","zone":"europe-west1-b"}]' ;;
"compute ssh honk-1 "*) echo 'Updating project ssh metadata...' >&2
    [ -e "$GOOGLE/account" ] || { echo 'ERROR: run: $ gcloud auth login' >&2; exit 1; }
    echo 'Welcome to this server'; echo 'anna_example_com' ;;
*) echo "ERROR: (gcloud) the API is not enabled" >&2; exit 1 ;;
esac
"#;

/// The longest name that Google permits.
const LONG: &str = "a-machine-with-the-longest-name-that-google-cloud-permits-to-it";

/// The environment belongs to the complete process, so the test runs in one of its own.
#[test]
fn a_tunnel_needs_only_an_account() {
    let dir = TestDir::new("app-tunnel");
    let (bin, ssh) = (dir.join("bin"), dir.join(".ssh"));
    fs::create_dir(&bin).unwrap();
    fs::create_dir(ssh).unwrap();
    remote::shop::program(&bin.join("gcloud"), GCLOUD);
    let path = format!("{}:{}", bin.display(), env::var("PATH").unwrap());
    let output = Command::new(env::current_exe().unwrap())
        .args(["--exact", "tests::tunnel::the_steps", "--ignored", "--nocapture"])
        .envs([("HOME", dir.as_os_str()), ("GOOGLE", dir.as_os_str()), ("PATH", path.as_ref())])
        .env("LONG", LONG)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout) + String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success() && text.contains("1 passed"), "{text}");
}

#[test]
#[ignore = "a_tunnel_needs_only_an_account starts it with a false gcloud"]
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
    let option = "Google Cloud";

    // Without an account, Google asks for the sign-in, and then the machines are there.
    remote.restart(&file);
    remote.click("Connect to a cloud database");
    take(&mut remote, "1-ways.png");
    remote.click(option);
    remote.wait("Select your server:");
    assert!(google.join("account").exists() && !remote.shop.has("old"));
    remote.wait("Look again");
    take(&mut remote, "2-list.png");
    remote.click("Connect");
    remote.wait("Select your server above.");
    remote.shop.ui.get_by_role_and_label(Role::RadioButton, "honk-1").click();
    remote.shop.ui.run_steps(30);
    // Nothing is left to do, and the changes are there before the click.
    for text in ["Ready to connect", "Google accepts an SSH key", "The database gets a new user"] {
        assert!(remote.shop.has(text), "{text}");
    }
    assert!(
        !remote.shop.has("Select your server:")
            && !remote.shop.has("Project ID")
            && !remote.shop.has("Token")
    );
    assert!(!words().contains("compute ssh"), "nothing changed yet");
    assert!(remote.shop.has_input("honk-1") && remote.shop.has("Red"), "its name is there");
    take(&mut remote, "3-ready.png");
    remote.click("Advanced");
    remote.write("Token", &remote.token("write"));
    assert!(!remote.shop.has("The database gets a new user"), "the person has a token");
    take(&mut remote, "4-advanced.png");
    remote.click("Advanced");

    // When the account ends, the way out is a button.
    fs::remove_file(google.join("account")).unwrap();
    remote.click("Connect");
    remote.wait("Sign in to Google");
    assert!(remote.shop.has("You are not signed in to Google") && !remote.shop.has("gcloud auth"));
    take(&mut remote, "5-no-account.png");
    remote.click("Sign in to Google");
    while !google.join("account").exists() {
        std::thread::sleep(Duration::from_millis(5));
        remote.shop.ui.run_steps(2);
    }
    remote.shop.ui.run_steps(30);
    remote.click("Connect");
    remote.wait("Sign in to the server through Google");
    take(&mut remote, "6-connecting.png");
    remote.far.connect();
    remote.wait("orders");
    let ssh = fs::read_to_string(remote.far.dir.join("words")).unwrap();
    assert!(
        ssh.contains("anna_example_com@honk-1") && ssh.contains("--zone=us-central1-a"),
        "{ssh}"
    );
    let count = words().lines().count();

    // The form says what took the time, and looks for no machine again.
    remote.click("More for honk-1");
    remote.click("Edit connection");
    remote.wait("Ready to connect");
    remote.click("Advanced");
    assert!(remote.shop.has("The last connection: "));
    assert!(remote.shop.has_input("anna_example_com"));
    remote.all_in_window(&["Another file", "Port", "Save"]);
    take(&mut remote, "7-edit.png");

    // After the next start, one click opens it, and Google changes nothing more.
    remote.restart(&file);
    remote.next_ssh();
    remote.click("honk-1");
    remote.far.connect();
    remote.wait("orders");
    assert_eq!(words().lines().count(), count);
    assert_eq!(List::at(file.clone()).read().unwrap().len(), 1);

    // The only machine is selected at once. In the smallest window, all that counts is visible, in both themes.
    fs::write(google.join("one"), "one").unwrap();
    remote.restart(&file);
    remote.shop.ui.set_size(SMALLEST);
    remote.shop.ui.run_steps(30);
    remote.click("Connect to a cloud database");
    take(&mut remote, "8-small-ways.png");
    remote.click(option);
    remote.wait("Ready to connect");
    take(&mut remote, "9-small-ready.png");
    remote.all_in_window(&["honk-1", "Ready to connect", "The database gets a new user"]);

    // The longest name in each state: while the search runs, selected, on the way, and with an error.
    fs::write(google.join("one"), "long").unwrap();
    fs::write(google.join("slow"), "").unwrap();
    let programs = remote.shop.ui.state().programs.clone();
    let app = App::new(None).with_list(List::at(file.clone()));
    remote.shop.ui = harness(app, Theme::Dark);
    remote.shop.ui.state_mut().programs = programs;
    remote.shop.ui.set_size(SMALLEST);
    remote.shop.ui.run_steps(5);
    remote.click("Connect to a cloud database");
    remote.click(option);
    remote.wait(LONG);
    take(&mut remote, "10-small-looking.png");
    remote.all_in_window(&["Looking for your servers", LONG, "Connect", "Cancel"]);
    fs::remove_file(google.join("slow")).unwrap();
    remote.wait("Ready to connect");
    take(&mut remote, "11-small-long.png");
    remote.all_in_window(&[LONG, "Ready to connect", "Connect", "Cancel"]);
    remote.click("Connect");
    // The words for a person come first, and the text of Google's program is closed.
    remote.wait("turn on the Compute Engine API");
    assert!(!remote.shop.has("API is not enabled"));
    remote.click("Details");
    remote.shop.ui.run_steps(30);
    assert!(remote.shop.has("API is not enabled"));
    remote.click("Details");
    take(&mut remote, "12-small-error.png");
    remote.all_in_window(&["Connect", "Cancel"]);

    // Without a list, three names are enough.
    remote.click("Change the server");
    remote.click("Enter the names by hand");
    remote.change("Name of the machine", " ");
    remote.wait("Write the name of the machine.");
    assert!(remote.shop.has_input("shop-1") && remote.shop.has_input("northamerica-northeast1-a"));
    take(&mut remote, "13-by-hand.png");

    // Each other way has only its own fields.
    remote.click("Another way to connect");
    for (way, first, name) in [
        ("SSH", "SSH host", "14-ssh.png"),
        ("Address and token", "Host", "15-address.png"),
        ("Another tunnel", "Command", "16-command.png"),
    ] {
        remote.click(way);
        assert!(remote.shop.has(first) && !remote.shop.has_input("localhost"));
        remote.all_in_window(&["Connect", "Cancel"]);
        take(&mut remote, name);
        remote.click("Another way to connect");
    }

    // Without Google's program, the way out is its installer. Another one of this computer would do the same work.
    fs::remove_file(google.join("bin/gcloud")).unwrap();
    let path = env::var_os("PATH").unwrap();
    if env::split_paths(&path).any(|dir| dir.join("gcloud").is_file()) {
        return;
    }
    remote.restart(&file);
    remote.shop.ui.set_size(SMALLEST);
    remote.shop.ui.run_steps(5);
    remote.click("Connect to a cloud database");
    remote.click(option);
    remote.wait("Get Google's program");
    assert!(remote.shop.has("Install Google's program, and then look again."));
    remote.all_in_window(&["it is not on this computer", "Get Google's program", "Look again"]);
    take(&mut remote, "17-no-gcloud.png");
}
