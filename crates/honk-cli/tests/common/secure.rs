//! A server with a certificate, and people who join it with a key ring.

#![allow(dead_code, reason = "each test uses a part")]
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::path::PathBuf;
use std::process::Output;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use super::shop::{HOST, Shop, private};
use super::typed::{RING, typed};

/// Also after a failure.
struct End<'e>(&'e AtomicBool);

impl Drop for End<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// A shop whose server has a certificate, and with its first admin.
pub struct Secure {
    pub shop: Shop,
    /// The files with the certificate of the server and of another one.
    pub certs: [PathBuf; 2],
}

impl Secure {
    pub fn new(name: &str) -> Self {
        Self::with(name, &[])
    }

    /// With more options for the server.
    pub fn with(name: &str, more: &[&str]) -> Self {
        let mut shop = Shop::with_orders(name);
        let certs = ["cert", "other-cert"].map(|name| {
            let made = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
            private(&shop.dir.join(name), made.cert.pem().as_bytes());
            let key = made.signing_key.serialize_pem();
            private(&shop.dir.join(format!("{name}-key")), key.as_bytes());
            shop.dir.join(name)
        });
        shop.serve(&[&["--tls-cert", "cert", "--tls-key", "cert-key"], more].concat());
        Self { shop, certs }
    }

    /// A command on the computer of a person, who types the answers.
    pub fn types(&self, args: &[&str], answers: &[&str]) -> Output {
        self.types_lines(args, answers, "")
    }

    /// The same for the shell, which gets the lines after the answers.
    pub fn types_lines(&self, args: &[&str], answers: &[&str], lines: &str) -> Output {
        let command = self.shop.command(args);
        let has_ended = AtomicBool::new(false);
        thread::scope(|scope| {
            // Some commands ask before they start `ssh`, and others never start it.
            scope.spawn(|| {
                while !has_ended.load(Ordering::SeqCst) {
                    if self.shop.dir.join("words").exists() {
                        return self.shop.connect();
                    }
                    thread::sleep(Duration::from_millis(10));
                }
            });
            let _end = End(&has_ended);
            typed(command, answers, lines)
        })
    }

    /// The first admin joins, with a new key ring.
    pub fn join_admin(&self) {
        let password = self.shop.finish(&["user", "setup", "db"]);
        let password = String::from_utf8(password).unwrap();
        let args = ["login", "add", HOST, "--server-cert", "cert", "--computer", "laptop"];
        let answers = [RING, RING, password.trim()];
        let joined = self.types(&[&args[..], &["--name", "ada"]].concat(), &answers);
        assert!(joined.status.success(), "{joined:?}");
    }
}
