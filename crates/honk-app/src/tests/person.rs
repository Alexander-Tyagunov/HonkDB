//! A new person, whose computer knows nothing about the server: no settings of `ssh`, no key and no token.

use std::env;
use std::fs;

use super::*;
use crate::known::List;
use crate::test_dir::TestDir;

/// Run it by hand, as a person whose home folder is empty, with a real server from the package:
/// `HONK_HOST=10.0.0.7 HONK_USER=anna HONK_PASSWORD=x HONK_PICTURES=/tmp/pictures`.
#[test]
#[ignore = "it needs a real server with ssh, and changes its users"]
fn a_new_person_needs_only_an_address() {
    let var = |name: &str| env::var(name).unwrap();
    let folder = PathBuf::from(var("HONK_PICTURES"));
    let dir = TestDir::new("app-new-person");
    let file = dir.join("databases.json");
    let start = || {
        let mut ui = harness(App::new(None).with_list(List::at(file.clone())), Theme::Light);
        ui.state_mut().programs = crate::web_view::Programs {
            honk: remote::program(),
            vault: crate::vault::Vault::File(dir.join("credentials.json")),
            ..Default::default()
        };
        ui.run_steps(5);
        Shop { dir: dir.join("shop"), ui }
    };
    let wait = |shop: &mut Shop, text: &str| {
        let end = Instant::now() + Duration::from_secs(30);
        while !shop.has(text) {
            if Instant::now() > end {
                picture(&mut shop.ui, false, &folder.join("late.png"));
                panic!("{text}");
            }
            std::thread::sleep(Duration::from_millis(5));
            shop.ui.run_steps(2);
        }
        shop.ui.run_steps(30);
    };
    let write = |shop: &mut Shop, label: &str, text: &str| {
        shop.ui.get_by_label(label).focus();
        shop.ui.run_steps(2);
        shop.ui.key_press_modifiers(Modifiers::COMMAND, Key::A);
        shop.ui.run_steps(2);
        shop.ui.get_by_label(label).type_text(text);
        shop.ui.run_steps(5);
    };
    let mut shop = start();
    let mut count = 0;
    let mut take = |shop: &mut Shop, name: &str| {
        count += 1;
        picture(&mut shop.ui, false, &folder.join(format!("{count}-{name}.png")));
    };
    shop.step("Connect to a cloud database");
    take(&mut shop, "empty-form");
    // First the mistake of a person who writes a name.
    write(&mut shop, "Host", "honkdb");
    shop.ui.get_by_label("Connect through SSH").click();
    shop.ui.run_steps(5);
    write(&mut shop, "SSH user", &var("HONK_USER"));
    write(&mut shop, "SSH password", &var("HONK_PASSWORD"));
    shop.step("Connect");
    wait(&mut shop, "Connect to your server");
    shop.step("Connect");
    wait(&mut shop, "Nobody knows a server with this name");
    take(&mut shop, "wrong-name");
    write(&mut shop, "SSH host", &var("HONK_HOST"));
    assert!(!shop.has("Nobody knows a server with this name"));
    take(&mut shop, "filled-form");
    shop.step("Connect");
    wait(&mut shop, "The database gets a new user");
    take(&mut shop, "what-will-change");
    shop.step("Connect");
    wait(&mut shop, "Trust this computer?");
    take(&mut shop, "trust");
    shop.step("Trust and connect");
    wait(&mut shop, "Refresh");
    take(&mut shop, "open");
    drop(shop);
    let list = fs::read_to_string(&file).unwrap();
    assert!(!list.contains("hnk_") && !list.contains(&var("HONK_PASSWORD")));
    let mut shop = start();
    take(&mut shop, "after-a-new-start");
    shop.step(&format!("{}@{}", var("HONK_USER"), var("HONK_HOST")));
    wait(&mut shop, "Refresh");
    take(&mut shop, "open-with-one-click");
}
