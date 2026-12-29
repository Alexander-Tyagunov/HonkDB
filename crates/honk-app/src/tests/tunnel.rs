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

/// The false program says what the real one says, and writes each of its commands to a file. The file `mode` selects what
/// the account has.
const GCLOUD: &str = r#"#!/bin/sh
echo "$*" >> "$GOOGLE/words"
mode=$(cat "$GOOGLE/mode" 2>/dev/null)
machine() { printf '{"name":"%s","status":"RUNNING","zone":"https://www.googleapis.com/compute/v1/projects/p/zones/%s"%s}' "$@"; }
label=',"labels":{"honkdb":"server","team":"x"}'
disk=',"disks":[{"deviceName":"persistent-disk-0"},{"deviceName":"honk-data"}]'
case "$*" in
"auth list "*) if [ -e "$GOOGLE/account" ]
    then echo '[{"account":"anna@example.com","status":"ACTIVE"}]'; else echo '[]'; fi ;;
"auth login "*) touch "$GOOGLE/account" ;;
"projects list "*) [ -e "$GOOGLE/account" ] || { echo 'ERROR: run: $ gcloud auth login' >&2; exit 1; }
    case $mode in
    none) echo '[]' ;;
    one|long) echo '[{"projectId":"shop-1","name":"My shop"}]' ;;
    many) printf '[{"projectId":"shop-1","name":"My shop"}'
        for i in $(seq 40); do printf ',{"projectId":"customer-%s-4711","name":"Customer %s"}' "$i" "$i"; done; echo ']' ;;
    *) echo '[{"projectId":"shop-1","name":"My shop"},{"projectId":"empty","name":"empty"}]' ;;
    esac ;;
"compute instances list "*--project=empty*) echo '[]' ;;
"compute instances list "*--project=shop-1*)
    [ -e "$GOOGLE/account" ] || { echo 'ERROR: run: $ gcloud auth login' >&2; exit 1; }
    while [ -e "$GOOGLE/slow" ]; do sleep 0.05; done
    case $mode in
    long) echo "[$(machine "$LONG" northamerica-northeast1-a)]" ;;
    plain) echo "[$(machine web us-central1-a),$(machine mail us-central1-a)]" ;;
    many) printf '[%s,%s' "$(machine honk-1 us-central1-a "$label")" "$(machine honk-2 europe-west1-b "$disk")"
        for i in $(seq 30); do printf ',%s' "$(machine "worker-$i" us-central1-a)"; done; echo ']' ;;
    *) echo "[$(machine other europe-west1-b),$(machine honk-1 us-central1-a "$label"),
        {\"name\":\"old\",\"status\":\"TERMINATED\",\"zone\":\"europe-west1-b\",\"labels\":{\"honkdb\":\"x\"}}]" ;;
    esac ;;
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
    let option = "Log in via cloud provider";

    // Without an account, Google asks for the sign-in, and then the projects are there.
    remote.restart(&file);
    remote.click("Connect to a cloud database");
    take(&mut remote, "1-ways.png");
    remote.click(option);
    remote.wait("Select your project:");
    assert!(google.join("account").exists());
    remote.all_in_window(&["Google Cloud", "anna@example.com", "My shop", "Look again"]);
    assert!(!words().contains("instances list"), "no project is selected");
    take(&mut remote, "2-projects.png");
    remote.click("Connect");
    remote.wait("Select your project above.");

    // A project without a machine says so, and the way back is there.
    remote.shop.ui.get_by_role_and_label(Role::RadioButton, "empty").click();
    remote.wait("No machine runs in this project.");
    remote.all_in_window(&["Change the project", "Select a project with a machine that runs."]);
    take(&mut remote, "3-empty-project.png");
    remote.click("Change the project");
    remote.shop.ui.get_by_role_and_label(Role::RadioButton, "My shop").click();
    // Only one machine has the mark of HonkDB, so it is selected, and the other one is one click away.
    remote.wait("Ready to connect");
    // Nothing is left to do, and the changes are there before the click.
    for text in ["Ready to connect", "Google accepts an SSH key", "The database gets a new user"] {
        assert!(remote.shop.has(text), "{text}");
    }
    for text in ["Select your", "Project ID", "Token"] {
        assert!(!remote.shop.has(text), "{text}");
    }
    assert!(!words().contains("compute ssh"), "nothing changed yet");
    assert!(remote.shop.has_input("honk-1") && remote.shop.has("Red"), "its name is there");
    take(&mut remote, "4-ready.png");
    remote.click("Change the database");
    remote.wait("Select your database above.");
    let other = |remote: &Remote| {
        remote.shop.ui.query_by_role_and_label(Role::RadioButton, "other").is_some()
    };
    assert!(!other(&remote) && !remote.shop.has("old"));
    remote.click("Other machines (1)");
    assert!(other(&remote));
    take(&mut remote, "5-other-machines.png");
    remote.shop.ui.get_by_role_and_label(Role::RadioButton, "honk-1").click();
    remote.wait("Ready to connect");
    remote.click("Advanced");
    remote.write("Token", &remote.token("write"));
    assert!(!remote.shop.has("The database gets a new user"), "the person has a token");
    take(&mut remote, "6-advanced.png");
    remote.click("Advanced");

    // When the account ends, the way out is a button.
    fs::remove_file(google.join("account")).unwrap();
    remote.click("Connect");
    remote.wait("Sign in to Google");
    assert!(remote.shop.has("You are not signed in to Google") && !remote.shop.has("gcloud auth"));
    // Only the sign-in stands out: the step is open again, the server stays, and Connect does nothing.
    assert!(remote.shop.has("Sign in to Google.") && !remote.shop.has("Ready to connect"));
    assert!(!remote.shop.has("anna@example.com") && remote.shop.has("Change the database"));
    let count = words().lines().count();
    remote.click("Connect");
    assert!(!remote.shop.has("Connecting") && words().lines().count() == count);
    take(&mut remote, "7-no-account.png");
    remote.click("Sign in to Google");
    while !google.join("account").exists() {
        std::thread::sleep(Duration::from_millis(5));
        remote.shop.ui.run_steps(2);
    }
    remote.wait("Ready to connect");
    assert!(remote.shop.has("anna@example.com"));
    remote.click("Connect");
    remote.wait("Sign in to the server through Google");
    take(&mut remote, "8-connecting.png");
    remote.let_ssh_go();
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
    remote.all_in_window(&["Another file", "Ready to connect", "Cancel"]);
    let save = remote.shop.ui.get_by_role_and_label(Role::Button, "Save").rect();
    assert!(remote.shop.ui.ctx.content_rect().contains_rect(save));
    take(&mut remote, "9-edit.png");

    // After the next start, one click opens it, and Google changes nothing more.
    remote.restart(&file);
    remote.next_ssh();
    remote.click("honk-1");
    remote.let_ssh_go();
    remote.wait("orders");
    assert_eq!(words().lines().count(), count);
    assert_eq!(List::at(file.clone()).read().unwrap().len(), 1);

    // The project of the last time is there at once, and nobody asks about another one. In the smallest window, all that
    // counts is visible, in both themes.
    let before = words().lines().count();
    remote.restart(&file);
    remote.shop.ui.set_size(SMALLEST);
    remote.shop.ui.run_steps(30);
    remote.click("Connect to a cloud database");
    take(&mut remote, "10-small-ways.png");
    remote.click(option);
    remote.wait("Ready to connect");
    remote.wait("anna@example.com");
    let new: Vec<_> = words().lines().skip(before).map(str::to_owned).collect();
    assert_eq!(new.len(), 3, "{new:?}");
    take(&mut remote, "11-small-ready.png");
    remote.all_in_window(&["honk-1", "Ready to connect", "The database gets a new user"]);
    // An earlier name does not go to another way.
    remote.click("Another way to connect");
    remote.click("SSH");
    assert!(!remote.shop.has_input("honk-1"));
    remote.click("Another way to connect");

    // Many projects and machines have a field for a part of the name.
    fs::write(google.join("mode"), "many").unwrap();
    remote.click(option);
    remote.click("Use another account");
    remote.wait("Select your project:");
    take(&mut remote, "12-many-projects.png");
    remote.write("Find a project", "SHOP");
    assert!(!remote.shop.has("Customer 1"));
    remote.shop.ui.get_by_role_and_label(Role::RadioButton, "My shop").click();
    remote.wait("Select your database:");
    assert!(remote.shop.has("honk-2") && remote.shop.has("Other machines (30)"));
    take(&mut remote, "13-many-machines.png");
    remote.write("Find a machine", "worker-17");
    remote.shop.ui.run_steps(30);
    assert!(remote.shop.has("worker-17") && !remote.shop.has("honk-2"));
    take(&mut remote, "14-find-a-machine.png");
    // Without a mark, all machines are in one list.
    fs::write(google.join("mode"), "plain").unwrap();
    remote.click("Look again");
    remote.wait("Google does not say which machine has HonkDB.");
    assert!(remote.shop.has("mail") && !remote.shop.has("Other machines"));
    take(&mut remote, "15-no-mark.png");
    // The page shows the machines before the account is there again.
    remote.wait("anna@example.com");
    fs::write(google.join("mode"), "none").unwrap();
    remote.click("Use another account");
    remote.wait("This account sees no project.");
    remote.all_in_window(&["Use an account with a project.", "Use another account"]);
    take(&mut remote, "16-no-projects.png");

    // The longest name in each state: while the search runs, selected, on the way, and with an error.
    fs::write(google.join("mode"), "long").unwrap();
    fs::write(google.join("slow"), "").unwrap();
    let programs = remote.shop.ui.state().programs.clone();
    let app = App::new(None).with_list(List::at(file.clone()));
    remote.shop.ui = harness(app, Theme::Dark);
    remote.shop.ui.state_mut().programs = programs;
    remote.shop.ui.set_size(SMALLEST);
    remote.shop.ui.run_steps(5);
    remote.click("Connect to a cloud database");
    remote.click(option);
    remote.wait("anna@example.com");
    take(&mut remote, "17-small-looking.png");
    remote.all_in_window(&["Looking for the databases", "My shop", "Connect", "Cancel"]);
    fs::remove_file(google.join("slow")).unwrap();
    remote.wait("Ready to connect");
    take(&mut remote, "18-small-long.png");
    remote.all_in_window(&[LONG, "Ready to connect", "Connect", "Cancel"]);
    remote.click("Connect");
    // The words for a person come first, and the text of Google's program is closed.
    remote.wait("turn on the Compute Engine API");
    assert!(!remote.shop.has("API is not enabled"));
    remote.click("Details");
    remote.shop.ui.run_steps(30);
    assert!(remote.shop.has("API is not enabled"));
    remote.click("Details");
    take(&mut remote, "19-small-error.png");
    remote.all_in_window(&["Connect", "Cancel"]);

    // Without a list, three names are enough.
    remote.shop.ui.set_size(Vec2::new(1200.0, 820.0));
    remote.shop.ui.run_steps(30);
    remote.click("Change the database");
    remote.click("Enter the names by hand");
    remote.change("Name of the machine", " ");
    remote.wait("Write the name of the machine.");
    assert!(remote.shop.has_input("shop-1") && remote.shop.has_input("northamerica-northeast1-a"));
    take(&mut remote, "20-by-hand.png");

    // Each other way has only its own fields.
    remote.click("Another way to connect");
    for (way, first, name) in [
        ("SSH", "SSH host", "21-ssh.png"),
        ("Address and token", "Host", "22-address.png"),
        ("Another tunnel", "Command", "23-command.png"),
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
    let usual = ["/usr/local/bin", "/opt/homebrew/bin", "/usr/bin", "/snap/bin"].map(PathBuf::from);
    if env::split_paths(&path).chain(usual).any(|dir| dir.join("gcloud").is_file()) {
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
    take(&mut remote, "24-no-gcloud.png");
}
