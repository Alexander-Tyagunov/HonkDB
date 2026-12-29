//! The part of the window library that connects the app to the clipboard of the system. The other tests give events to the app
//! without a window, so they pass also when copy and paste never reach another program.

use std::process::Command;

#[test]
fn the_app_has_the_clipboard_of_the_system() {
    // `--target all` would need the libraries of other systems, which a computer without a network does not have.
    let tree = Command::new(env!("CARGO"))
        .args(["tree", "--locked", "--offline", "-p", "honk-app", "-e", "normal"])
        .args(["--prefix", "none", "--format", "{p} [{f}]"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    assert!(tree.status.success(), "{}", String::from_utf8_lossy(&tree.stderr));
    let tree = String::from_utf8(tree.stdout).unwrap();
    let window = tree.lines().find(|line| line.starts_with("egui-winit v")).unwrap();
    let features = window.split_once('[').unwrap().1.trim_end_matches(']');
    assert!(features.split(',').any(|feature| feature == "clipboard"), "{window}");
    assert!(tree.lines().any(|line| line.starts_with("arboard v")), "no library for the clipboard");
}
