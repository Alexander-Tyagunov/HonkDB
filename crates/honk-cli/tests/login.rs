//! The key ring of a person: joining, the commands that use it, and new keys. See `common/typed.rs`.

#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

mod common;

use std::fs;
use std::process::Output;

use common::secure::Secure;
use common::shop::{HOST, text};
use common::typed::RING;

fn good(output: &Output) -> String {
    assert!(output.status.success(), "{output:?}");
    text(&output.stdout)
}

fn bad(output: &Output) -> String {
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    text(&output.stderr)
}

const NEW_ROLE: [&str; 5] = ["role", HOST, "sales", "read orders", "--yes"];

#[test]
fn a_person_joins_one_time_and_one_password_does_the_rest() {
    let home = Secure::new("login");
    let shop = &home.shop;
    // Nobody joins without the certificate, and nobody gives a one-time password as an argument.
    let output = shop.command(&["login", "add", HOST]).output().unwrap();
    assert!(text(&output.stderr).contains("--server-cert"), "{output:?}");
    let password = text(&shop.finish(&["user", "setup", "db"]));
    let password = password.trim();
    let add = ["login", "add", HOST, "--computer", "laptop", "--server-cert"];
    let wrong = home.types(&[&add[..], &["other-cert"]].concat(), &[RING, RING, password]);
    assert!(bad(&wrong).contains("not the one of --server-cert"), "{wrong:?}");
    let list = good(&home.types(&["login", "list"], &[]));
    assert!(list.contains("did not finish"), "{list}");

    // The one-time password did not go to the wrong server, so it still works.
    let mistyped = home.types(&[&add[..], &["cert"]].concat(), &[RING, "0000"]);
    assert!(bad(&mistyped).contains("wrong or too old"), "{mistyped:?}");
    let joined = home.types(&[&add[..], &["cert", "--name", "ada"]].concat(), &[RING, password]);
    assert!(good(&joined).contains("can work as ada now"), "{joined:?}");
    let list = good(&home.types(&["login", "list"], &[]));
    assert_eq!(list, format!("{HOST} port 7600  ada  computer laptop\n"));

    let rows = home.types(&["query", HOST, "orders | agg count()"], &[RING]);
    assert!(good(&rows).contains("[[\"3\"]]"), "{rows:?}");
    assert!(good(&home.types(&NEW_ROLE, &[RING])).contains("sales: read orders"));
    let trigger = "on insert do update orders where id = 1 set name = \"x\"";
    let set = home.types(&["trigger", HOST, "orders", "x", trigger], &[RING]);
    assert!(good(&set).contains("orders x: "), "{set:?}");
    let set = ["schedule", HOST, "x", "every day at 09:00 do delete orders where id = 1"];
    assert!(good(&home.types(&set, &[RING])).contains("x: every day"));
    fs::write(
        shop.dir.join("roles.json"),
        r#"{"changes": [{"op": "set_role", "name": "own", "rule": "read orders", "expected": null}]}"#,
    )
    .unwrap();
    let apply = ["schema", "apply", HOST, "--file", "roles.json", "--yes"];
    assert!(good(&home.types(&apply, &[RING])).contains("\"committed\":true"));

    // Wrong passwords, names and certificates stop before the server gets a request.
    let wrong = home.types(&["query", HOST, "orders"], &["not the password"]);
    assert!(bad(&wrong).contains("password of the key ring is wrong"), "{wrong:?}");
    let _ = fs::remove_file(shop.dir.join("words"));
    for (more, reason) in [
        (["--login", "bo"], "no user with this name for"),
        (["--server-cert", "other-cert"], "another certificate"),
        (["--server-port", "7601"], "no terminal"),
    ] {
        let args = [&["query", HOST, "orders"], &more[..]].concat();
        let output = if reason == "no terminal" {
            shop.command(&[&args[..], &["--login", "ada"]].concat()).output().unwrap()
        } else {
            shop.command(&args).output().unwrap()
        };
        let said = bad(&output);
        let reason = if reason == "no terminal" { "no user with this name for" } else { reason };
        assert!(said.contains(reason), "{said}");
        assert!(!shop.dir.join("words").exists(), "ssh did not start");
    }
    // The process of each of several databases gets the name of the user too.
    shop.finish(&["new", "file"]);
    let output = shop.command(&["web-view", "file", HOST, "--login", "bo"]).output().unwrap();
    assert!(bad(&output).contains("no user with this name for"), "{output:?}");
    // The token of an app still works, and cannot give rights.
    let app = home
        .types(&[&NEW_ROLE[..], &["--token-file", "admin", "--server-cert", "cert"]].concat(), &[]);
    assert!(bad(&app).contains("need the signature of a person"), "{app:?}");

    // No secret is on the disk or in an output.
    let ring = fs::read_to_string(shop.dir.join(".honk/ring/keys")).unwrap();
    assert!(!ring.contains("hnk_") && !ring.contains("marker") && !ring.contains("PRIVATE"));
}

#[test]
fn an_admin_manages_the_users_of_a_server_from_another_computer() {
    let home = Secure::new("login-users");
    let shop = &home.shop;
    home.join_admin();
    let user =
        |args: &[&str]| home.types(&[&["user", args[0], HOST], &args[1..]].concat(), &[RING]);
    let password = good(&user(&["add", "bo", "--person", "--role", "write"]));
    let token = good(&user(&["add", "site", "--role", "read"]));
    common::shop::private(&shop.dir.join("site"), token.as_bytes());
    let with = ["--token-file", "site", "--server-cert", "cert"];
    let ask = [&["query", HOST, "orders | agg count()"], &with[..]].concat();
    assert!(good(&shop.run(&ask)).contains("[[\"3\"]]"));
    let changed = good(&user(&["change", "site", "--role", "write", "--knowledge", "use"]));
    assert!(changed.contains("site  write") && changed.contains("can use notes"), "{changed}");
    let list = good(&user(&["list"]));
    for part in ["ada  admin  person", "computer laptop", "bo  write  person", "one-time password"]
    {
        assert!(list.contains(part), "{part}: {list}");
    }
    assert_eq!(list, text(&shop.finish(&["user", "list", "db"])), "as on the server");
    let last = bad(&user(&["remove", "ada"]));
    assert!(last.contains("last person who is an admin"), "{last}");
    assert!(good(&user(&["remove", "site"])).contains("removed site"));
    assert!(bad(&shop.run(&ask)).contains("does not accept this token"));

    // Two users for one server in one ring.
    let add = ["login", "add", HOST, "--computer", "phone", "--server-cert", "cert"];
    good(&home.types(&add, &[RING, password.trim()]));
    let output = shop.command(&["query", HOST, "orders"]).output().unwrap();
    assert!(bad(&output).contains("Use --login: ada, bo"), "{output:?}");
    let as_bo = |args: &[&str]| home.types(&[args, &["--login", "bo"]].concat(), &[RING]);
    good(&as_bo(&["query", HOST, "orders"]));
    assert!(bad(&as_bo(&["user", "list", HOST])).contains("role admin"));
    assert!(bad(&as_bo(&NEW_ROLE)).contains("cannot see the roles"));
    // A token cannot manage the users.
    let args = ["user", "add", HOST, "x", "--token-file", "admin", "--server-cert", "cert"];
    assert!(bad(&shop.run(&args)).contains("needs the signature"));

    let used = home.types(&add, &[RING, password.trim()]);
    assert!(bad(&used).contains("another computer used this one-time password"), "{used:?}");
    let remove = ["login", "remove", HOST, "--login", "bo"];
    assert!(good(&home.types(&remove, &[])).contains("removed"));
    assert!(bad(&as_bo(&["query", HOST, "orders"])).contains("no user with this name"));
}

/// B6 and S3 of the review: an old copy of the ring with its old password must stop to work.
#[test]
fn a_new_password_ends_the_keys_of_an_old_copy() {
    let home = Secure::new("login-password");
    let shop = &home.shop;
    home.join_admin();
    let ring = shop.dir.join(".honk/ring/keys");
    let copy = fs::read(&ring).unwrap();
    let new = "marker of the ring 2";
    let ask = ["query", HOST, "orders | agg count()"];
    let changed = home.types(&["login", "password"], &[RING, new, new]);
    assert!(good(&changed).contains("7600: new keys"), "{changed:?}");
    good(&home.types(&ask, &[new]));
    good(&home.types(&NEW_ROLE, &[new]));
    assert!(bad(&home.types(&ask, &[RING])).contains("is wrong"));
    let now = fs::read(&ring).unwrap();
    fs::write(&ring, copy).unwrap();
    assert!(bad(&home.types(&ask, &[RING])).contains("does not accept"));
    fs::write(&ring, now).unwrap();

    good(&home.types(&["login", "renew"], &[new]));
    good(&home.types(&ask, &[new]));
    let certificate = ["login", "certificate", HOST, "--server-cert"];
    good(&home.types(&[&certificate[..], &["other-cert"]].concat(), &[new]));
    assert!(bad(&home.types(&ask, &[new])).contains("of the key ring"));

    // This server does not answer for the ring any more. The command says so, and keeps the keys.
    let third = "marker of the ring 3";
    let changed = home.types(&["login", "password"], &[new, third, third]);
    assert!(bad(&changed).contains("still accept the old keys: ssh://"), "{changed:?}");
    good(&home.types(&[&certificate[..], &["cert"]].concat(), &[third]));
    let list = good(&home.types(&["login", "list"], &[]));
    assert!(list.contains("needs new keys"), "{list}");
    let done = home.types(&["login", "renew"], &[third]);
    assert!(good(&done).contains("new keys"), "{done:?}");
    good(&home.types(&ask, &[third]));
    let list = good(&home.types(&["login", "list"], &[]));
    assert!(!list.contains("needs new keys"), "{list}");
}

#[test]
fn a_server_on_this_computer_needs_a_certificate_or_a_socket() {
    let home = Secure::with("login-here", &["--socket", "run"]);
    let shop = &home.shop;
    let tls = format!("https://{}", shop.address);
    let password = text(&shop.finish(&["user", "setup", "db"]));
    let http = ["login", "add", &format!("http://{}", shop.address)];
    assert!(bad(&home.types(&http, &[])).contains("nothing proves the server"));
    let add = ["login", "add", &tls, "--computer", "a"];
    assert!(bad(&home.types(&add, &[])).contains("needs --server-cert FILE"));
    let ask = ["query", &tls, "orders | agg count()"];
    assert!(bad(&home.types(&ask, &[])).contains("https:// needs --server-cert"));
    let add = [&add[..], &["--server-cert", "cert"]].concat();
    good(&home.types(&add, &[RING, RING, password.trim()]));
    good(&home.types(&ask, &[RING]));
    good(&home.types(&["role", &tls, "sales", "read orders", "--yes"], &[RING]));

    // The address of the socket is another entry, with the same user and another computer.
    let password = text(&shop.finish(&["user", "invite", "db", "honk"]));
    let add = ["login", "add", "unix:run", "--computer", "b"];
    let wrong = [&add[..], &["--server-cert", "cert"]].concat();
    assert!(bad(&home.types(&wrong, &[])).contains("a socket has no certificate"));
    good(&home.types(&add, &[RING, password.trim()]));
    let list = good(&home.types(&["login", "list"], &[]));
    // On macOS, `/tmp` is a link.
    let dir = fs::canonicalize(&*shop.dir).unwrap();
    assert!(list.contains(&format!("unix:{}/run  honk  computer b", dir.display())), "{list}");
    good(&home.types(&["user", "add", "unix:run", "bo", "--person"], &[RING]));
    let renewed = good(&home.types(&["login", "renew"], &[RING]));
    assert_eq!(renewed.matches(": new keys").count(), 2, "{renewed}");
    good(&home.types(&ask, &[RING]));
    good(&home.types(&["query", "unix:run", "orders"], &[RING]));
}

#[test]
fn the_shell_signs_in_as_the_user_in_the_address() {
    let home = Secure::with("login-shell", &["--socket", "run"]);
    let shop = &home.shop;
    let tls = format!("https://{}", shop.address);
    let join = |name: &str, password: &str, answers: &[&str]| {
        let add = ["login", "add", &tls, "--computer", name, "--server-cert", "cert"];
        good(&home.types(&add, &[answers, &[password.trim()]].concat()));
    };
    join("a", &text(&shop.finish(&["user", "setup", "db"])), &[RING, RING]);
    let add = ["user", "add", "db", "bo", "--person", "--role", "read"];
    join("b", &text(&shop.finish(&add)), &[RING]);

    let named = |name: &str| format!("https://{name}@{}", shop.address);
    let shell = |args: &[&str], lines: &str| {
        let lines = format!("{lines}.quit\n");
        home.types_lines(&[&["shell"], args].concat(), &[RING], &lines)
    };
    let make = ".create tasks title: string\ninsert tasks { title: \"call\" }\ntasks\n";
    let admin = good(&shell(&[&named("honk")], make));
    assert!(admin.contains(&format!("Connected to {} as honk.", shop.address)), "{admin}");
    assert!(admin.contains("made the collection tasks") && admin.contains("1 rows"), "{admin}");
    let reader = good(&shell(&[&named("bo")], make));
    assert!(reader.contains(" as bo.") && reader.contains("1 rows"), "{reader}");
    assert_eq!(reader.matches("error: ").count(), 2, "{reader}");
    let same = shell(&[&tls, "--login", "bo"], "");
    assert!(good(&same).contains(" as bo."));

    // All of these stop before a question, so before a request too.
    let http = format!("http://{}", shop.address);
    let secret = format!("https://honk:hidden@{}", shop.address);
    for (args, reason) in [
        (&[tls.as_str()][..], "Use --login: honk, bo"),
        (&[&named("eve")], "no user with this name for"),
        (&[&named("honk"), "--login", "bo"], "has the user already"),
        (&[&named("honk"), "--token-file", "admin"], "has the user already"),
        (&[&http, "--login", "honk"], "sign in over http://"),
        (&[&http.replace("//", "//honk@")], "sign in over http://"),
        (&[&secret], "must not have a password"),
    ] {
        let error = bad(&home.types(&[&["shell"][..], args].concat(), &[]));
        assert!(
            error.contains(reason) && !error.contains("hidden") && !error.contains("eve"),
            "{args:?}: {error}"
        );
    }
    let add = ["login", "add", &named("eve"), "--server-cert", "cert"];
    assert!(bad(&home.types(&add, &[])).contains("without a user"));

    // The server decides at each request, and not only at the sign-in.
    shop.finish(&["user", "remove", "db", "bo"]);
    let removed = shell(&[&named("bo")], "tasks\n");
    assert!(bad(&removed).contains("honk login add"), "{removed:?}");
}
