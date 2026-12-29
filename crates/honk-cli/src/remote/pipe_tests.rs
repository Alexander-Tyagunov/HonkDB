#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::thread;

use super::*;
use crate::test_dir::TestDir;
use crate::web::identity::Server;

/// It connects as `ssh -W` does, and writes its number to a file.
const SSH: &str = r#"#!/bin/bash
cd "$(dirname "$0")"
for word in "$@"; do [ "$word" = -V ] && exit 0; done
echo $$ >> started
while [ "$1" != -W ]; do shift; done
exec 3<>"/dev/tcp/${2%:*}/${2##*:}" || exit 255
cat <&3 & reader=$!
cat <&0 >&3 & writer=$!
trap 'kill $reader $writer; exit 255' TERM
# Bash of macOS has no `wait -n`.
while kill -0 $reader && kill -0 $writer; do sleep 0.02; done 2>/dev/null
kill $reader $writer 2>/dev/null
exit 0
"#;

fn program(dir: &Path, text: &str) -> PathBuf {
    let path = dir.join("ssh");
    fs::write(&path, text).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// A server that answers each request with its path, and closes a connection after `/close`.
fn server() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for stream in listener.incoming() {
            thread::spawn(|| talk(stream.unwrap()));
        }
    });
    port
}

fn talk(mut stream: TcpStream) {
    loop {
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            if stream.read_exact(&mut byte).is_err() {
                return;
            }
            head.push(byte[0]);
        }
        let head = String::from_utf8(head).unwrap();
        let path = head.split(' ').nth(1).unwrap();
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{path}", path.len()).unwrap();
        if path == "/close" {
            return;
        }
    }
}

fn open(program: PathBuf, port: u16) -> Result<Arc<Way>> {
    let host = Host::read(Path::new("ssh://anna@db:2222")).unwrap().unwrap();
    Way::open(program, Route::new(host, port), None, false)
}

fn started(dir: &Path) -> Vec<u32> {
    let text = fs::read_to_string(dir.join("started")).unwrap_or_default();
    text.lines().map(|line| line.parse().unwrap()).collect()
}

/// macOS has no `/proc`. A process that ended and waits for its parent has the state `Z`.
fn is_running(process: u32) -> bool {
    let process = process.to_string();
    let state = std::process::Command::new("ps").args(["-o", "stat=", "-p", &process]).output();
    let state = String::from_utf8(state.unwrap().stdout).unwrap();
    !state.trim().is_empty() && !state.trim().starts_with('Z')
}

fn wait_until(mut is_there: impl FnMut() -> bool) {
    let start = Instant::now();
    while !is_there() {
        assert!(start.elapsed() < Duration::from_secs(10), "it did not happen");
        thread::sleep(Duration::from_millis(20));
    }
}

async fn ask(stream: &mut Stream, path: &str) -> String {
    let text = format!("GET {path} HTTP/1.1\r\n\r\n");
    stream.write_all(text.as_bytes()).await.unwrap();
    let mut answer = vec![0; 37 + path.len().to_string().len() + path.len()];
    stream.read_exact(&mut answer).await.unwrap();
    String::from_utf8(answer).unwrap()
}

/// The runtime of a command is not the one of the connections.
fn run<T>(work: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(work)
}

#[test]
fn each_connection_has_its_own_ssh_which_ends_with_it() {
    let dir = TestDir::new("pipe");
    let way = open(program(&dir, SSH), server()).unwrap();
    run(async {
        // The first one is there already.
        let mut first = way.connect().await.unwrap();
        assert_eq!(started(&dir).len(), 1);
        assert!(is_running(started(&dir)[0]));
        assert!(ask(&mut first, "/one").await.ends_with("/one"));
        assert!(ask(&mut first, "/two").await.ends_with("/two"));
        let mut second = Server::piped(Arc::clone(&way)).connect().await.unwrap();
        assert!(ask(&mut second, "/three").await.ends_with("/three"));
        assert!(ask(&mut first, "/four").await.ends_with("/four"));
    });
    let all = started(&dir);
    assert_eq!(all.len(), 2);
    wait_until(|| !all.iter().any(|process| is_running(*process)));
    // A connection that was closed here, or by the server, is not a broken way.
    run(async {
        let mut last = way.connect().await.unwrap();
        ask(&mut last, "/close").await;
        assert_eq!(last.read(&mut [0]).await.unwrap(), 0);
    });
    assert!(!way.is_over());
}

#[test]
fn a_broken_connection_ends_the_way() {
    let dir = TestDir::new("pipe");
    let way = open(program(&dir, SSH), server()).unwrap();
    run(async {
        let mut stream = way.connect().await.unwrap();
        let process = started(&dir)[0].to_string();
        assert!(std::process::Command::new("kill").arg(&process).status().unwrap().success());
        assert_eq!(stream.read(&mut [0]).await.unwrap(), 0);
        // The reason is there when the end of the connection is.
        assert!(way.is_over());
        way.end().await;
        assert!(way.connect().await.is_err());
    });
    assert_eq!(started(&dir).len(), 1);
}

#[test]
fn the_end_of_the_way_ends_each_ssh() {
    let dir = TestDir::new("pipe");
    let way = open(program(&dir, SSH), server()).unwrap();
    let stream = run(way.connect()).unwrap();
    let second = run(way.connect()).unwrap();
    drop(way);
    let all = started(&dir);
    assert_eq!(all.len(), 2);
    wait_until(|| !all.iter().any(|process| is_running(*process)));
    drop((stream, second));
}

#[test]
fn without_an_answer_there_is_no_connection() {
    let dir = TestDir::new("pipe");
    // Nothing is at the port.
    let free = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let ssh = program(&dir, SSH);
    let error = open(ssh.clone(), free).err().unwrap();
    assert!(format!("{error:#}").contains("there is no connection to port"), "{error:#}");
    // `ssh` refuses the other computer.
    let refuses = program(&dir, "#!/bin/sh\nexit 255\n");
    assert!(open(refuses, server()).is_err());
    // It refuses the person, so the server never saw a byte.
    let text = "#!/bin/sh\necho 'anna@db: Permission denied (publickey,password).' >&2\nexit 255\n";
    let error = open(program(&dir, text), server()).err().unwrap();
    assert!(format!("{error:#}").contains("did not accept this SSH user"), "{error:#}");
    // Another program is there.
    let other = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = other.local_addr().unwrap().port();
    thread::spawn(move || other.accept().unwrap().0.write_all(b"SSH-2.0-x\r\n\r\n"));
    let error = open(program(&dir, SSH), port).err().unwrap();
    assert!(format!("{error:#}").contains("is not honk serve"), "{error:#}");
}

#[test]
fn the_address_is_the_last_argument_and_nothing_can_open_a_port() {
    let host = Host::read(Path::new("ssh://anna@db:2222")).unwrap().unwrap();
    let all = arguments(&Route::new(host.clone(), 7600), false, true).unwrap();
    let end = ["-W", "127.0.0.1:7600", "-p", "2222", "--", "anna@db"];
    assert_eq!(all[all.len() - 6..], end);
    for option in ["ClearAllForwardings=yes", "StrictHostKeyChecking=yes", "BatchMode=yes", NEW] {
        assert!(all.contains(&option.into()), "{option}");
    }
    for option in FIXED {
        assert!(all.contains(&option.into()), "{option}");
    }
    let all = arguments(&Route::new(host, 7600), true, false).unwrap();
    assert!(all.contains(&"StrictHostKeyChecking=ask".into()) && !all.contains(&NEW.into()));
}

/// Needs `sshd` and `ssh-keygen`: `cargo test -p honk-cli a_real_sshd -- --ignored`
#[test]
#[ignore = "needs an SSH server"]
fn a_real_sshd_connects_and_a_changed_key_stops() {
    let dir = TestDir::new("pipe");
    let run_it = |program: &str, words: &[&str]| {
        let output = std::process::Command::new(program).args(words).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let path = |name: &str| dir.join(name).to_str().unwrap().to_owned();
    for key in ["host", "other", "person"] {
        run_it("ssh-keygen", &["-q", "-t", "ed25519", "-N", "", "-f", &path(key)]);
    }
    fs::copy(dir.join("person.pub"), dir.join("allowed")).unwrap();
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let settings = format!(
        "Port {port}\nListenAddress 127.0.0.1\nHostKey {}\nAuthorizedKeysFile {}\nStrictModes no\n\
         PidFile none\nUsePAM no\nPasswordAuthentication no\n",
        path("host"),
        path("allowed")
    );
    fs::write(dir.join("sshd_config"), settings).unwrap();
    let mut sshd = std::process::Command::new("/usr/sbin/sshd")
        .args(["-D", "-e", "-f", &path("sshd_config")])
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    wait_until(|| TcpStream::connect(("127.0.0.1", port)).is_ok());
    let trust = |key: &str| {
        let key = fs::read_to_string(dir.join(format!("{key}.pub"))).unwrap();
        fs::write(dir.join("known"), format!("db {key}")).unwrap();
    };
    let user = run_it("id", &["-un"]);
    // A forwarding of the configuration must not open a port.
    let opened = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let settings = format!(
        "Host db\nHostName 127.0.0.1\nHostKeyAlias db\nPort {port}\nUser {}\nIdentityFile {}\n\
         IdentityAgent none\nIdentitiesOnly yes\nUserKnownHostsFile {}\nLocalForward {opened} localhost:1\n",
        user.trim(),
        path("person"),
        path("known")
    );
    fs::write(dir.join("config"), settings).unwrap();
    let wrapper = format!(
        "#!/bin/sh\necho $$ >> {}\nexec ssh -F {} \"$@\"\n",
        path("started"),
        path("config")
    );
    let ssh = program(&dir, &wrapper);
    let open = |port| {
        let host = Host::read(Path::new("ssh://db")).unwrap().unwrap();
        Way::open(ssh.clone(), Route::new(host, port), None, false)
    };

    trust("host");
    let way = open(server()).unwrap();
    assert!(TcpStream::connect(("127.0.0.1", opened)).is_err());
    run(async {
        let mut all = Vec::new();
        // More than `sshd` takes at one time without a limit here.
        let start = Instant::now();
        let work = (0..20).map(|_| way.connect());
        for stream in futures_all(work).await {
            all.push(stream.unwrap());
        }
        eprintln!("20 connections in {:?}", start.elapsed());
        for stream in &mut all {
            assert!(ask(stream, "/x").await.ends_with("/x"));
        }
        // The server closes, and this is no broken way.
        ask(&mut all[0], "/close").await;
        assert_eq!(all[0].read(&mut [0]).await.unwrap(), 0);
        assert!(!way.is_over());
    });
    let all = started(&dir);
    wait_until(|| !all.iter().any(|process| is_running(*process)));
    // The port of the server is closed.
    let free = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    assert!(open(free).is_err());
    // Somebody else answers in the place of the computer.
    trust("other");
    assert!(open(server()).is_err());
    assert!(run(way.connect()).is_err());
    sshd.kill().unwrap();
    sshd.wait().unwrap();
}

async fn futures_all<T>(all: impl Iterator<Item = impl Future<Output = T>>) -> Vec<T> {
    let mut all: Vec<_> = all.map(|work| (Box::pin(work), None)).collect();
    std::future::poll_fn(|context| {
        let mut is_done = true;
        for (work, result) in &mut all {
            if result.is_none() {
                match work.as_mut().poll(context) {
                    std::task::Poll::Ready(value) => *result = Some(value),
                    std::task::Poll::Pending => is_done = false,
                }
            }
        }
        if is_done { std::task::Poll::Ready(()) } else { std::task::Poll::Pending }
    })
    .await;
    all.into_iter().filter_map(|(_, result)| result).collect()
}
