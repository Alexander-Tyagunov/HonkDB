//! WEB-21: who can start the web app, and what a file process checks before it reads a file.
//!
//! `tests/users.sh` runs the program itself as root and with the rights of Linux, in a container.

use std::process::ExitCode;

use rustix::io::Errno;
use rustix::process::{Resource, Rlimit};

use super::*;
use crate::web::files::{Work, run_with};
use crate::web::limits::{Stop, System, limit_with};
use crate::web::user::{Process, check_process_of, check_users, read_status};
use crate::web::{Args, run_after};

const WORKS: [Work; 2] = [Work::Read, Work::Write];
const FREE: Rlimit = Rlimit { current: None, maximum: None };

/// A system that only remembers the limits, so the other tests in this process continue. `change` can
/// refuse a limit, or give the one that the system keeps.
fn limit_in_memory(
    work: Work,
    change: impl Fn(Resource, Rlimit) -> rustix::io::Result<Rlimit>,
) -> (Result<(), Stop>, Vec<(Resource, Rlimit)>) {
    let kept = Mutex::new(Vec::<(Resource, Rlimit)>::new());
    let set = |resource: Resource, limit: Rlimit| -> rustix::io::Result<()> {
        let limit = change(resource, limit)?;
        let mut kept = kept.lock().unwrap();
        kept.retain(|(of, _)| *of != resource);
        kept.push((resource, limit));
        Ok(())
    };
    let get = |resource: Resource| {
        let kept = kept.lock().unwrap();
        kept.iter().find(|(of, _)| *of == resource).map_or(FREE, |(_, limit)| *limit)
    };
    let result = limit_with(work, &System { set: &set, get: &get });
    (result, kept.into_inner().unwrap())
}

#[test]
fn root_cannot_start_the_web_app() {
    // The real, the effective and the saved user, and the user for files.
    for place in 0..4 {
        let mut users = [501; 4];
        users[place] = 0;
        let error = check_users(&users).unwrap_err().to_string();
        assert_eq!(error, "Don't run this command as root. Start it as a normal user.");
        let process = Process { users: users.to_vec(), has_rights: false };
        assert_eq!(check_process_of(Some(process)), Err(Stop::Root), "{users:?}");
    }
    check_users(&[501; 4]).unwrap();
}

/// Each start here has an error of its own too. Root hears only about root, so that look is the first.
#[test]
fn root_hears_it_before_the_program_opens_anything() {
    let dir = new_dir();
    let db = dir.join("shop.lobster");
    let web = |listen: &str| Args {
        db: db.clone(),
        socket: Some(dir.join("run")),
        server: None,
        server_cert: None,
        listen: listen.parse().unwrap(),
        tls_cert: Some(dir.join("cert")),
        tls_key: Some(dir.join("key")),
    };
    let is_refused = |result: anyhow::Result<()>| {
        let error = format!("{:#}", result.unwrap_err());
        error == "Don't run this command as root. Start it as a normal user."
    };
    // The first address is open to other computers, and the second one needs the certificate.
    for listen in ["0.0.0.0:7700", "127.0.0.1:0"] {
        assert!(is_refused(run_after(|| check_users(&[0, 0]), web(listen))), "{listen}");
        assert!(!is_refused(run_after(|| check_users(&[501, 501]), web(listen))), "{listen}");
    }
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
}

#[test]
fn a_file_process_with_any_or_unknown_rights_stops() {
    let status = |users: &str, [effective, permitted, ambient]: [&str; 3]| {
        format!(
            "Name:\tlobster\nUid:\t{users}\nGid:\t0\t0\t0\t0\nCapInh:\t0000000000000000\n\
             CapPrm:\t{permitted}\nCapEff:\t{effective}\nCapBnd:\t000001ffffffffff\nCapAmb:\t{ambient}\n"
        )
    };
    let check = |status: &str| check_process_of(read_status(status));
    let (user, none) = ("501\t501\t501\t501", "0000000000000000");
    let good = status(user, [none; 3]);
    assert_eq!(check(&good), Ok(()));
    assert_eq!(check(&status("501\t501\t0\t501", [none; 3])), Err(Stop::Root));

    // The first one lets a program open a port below 1024, and the last one is CAP_SYS_RESOURCE.
    for right in ["0000000000000400", "0000000000200000", "0000000001000000"] {
        for place in 0..3 {
            let mut rights = [none; 3];
            rights[place] = right;
            assert_eq!(check(&status(user, rights)), Err(Stop::Rights), "{rights:?}");
        }
    }

    for line in ["Uid:", "CapEff:", "CapPrm:", "CapAmb:"] {
        assert_eq!(check(&good.replace(line, "Other:")), Err(Stop::UnknownRights), "{line}");
    }
    for users in ["", "501", "501\t501\t501", "501\t501\t501\tx"] {
        assert_eq!(check(&status(users, [none; 3])), Err(Stop::UnknownRights), "{users}");
    }
    assert_eq!(check(&status(user, [none, none, "x"])), Err(Stop::UnknownRights));
}

#[test]
fn a_refused_or_changed_limit_stops_the_file_process() {
    let resources = [Resource::Core, Resource::Cpu, Resource::Nproc, Resource::Fsize, Resource::As];
    for work in WORKS {
        // This system keeps each limit and follows none.
        assert_eq!(limit_in_memory(work, |_, limit| Ok(limit)).0, Err(Stop::Ignored));
        for one in resources {
            let refuse = |of: Resource, limit| if of == one { Err(Errno::PERM) } else { Ok(limit) };
            assert_eq!(limit_in_memory(work, refuse).0, Err(Stop::Refused), "{one:?}");
            let forget = |of: Resource, limit| Ok(if of == one { FREE } else { limit });
            assert_eq!(limit_in_memory(work, forget).0, Err(Stop::Different), "{one:?}");
            let round = |of: Resource, limit: Rlimit| {
                let current = limit.current.map(|most| most + u64::from(of == one));
                Ok(Rlimit { current, ..limit })
            };
            assert_eq!(limit_in_memory(work, round).0, Err(Stop::Different), "{one:?}");
        }
    }
}

/// The first limit for the processor tells the reason of the end, and the second one is for a process
/// that goes on.
#[test]
fn a_file_process_has_two_limits_for_the_processor() {
    for work in WORKS {
        let (_, kept) = limit_in_memory(work, |_, limit| Ok(limit));
        let limit = kept.iter().find(|(of, _)| *of == Resource::Cpu).unwrap().1;
        assert_eq!(limit, Rlimit { current: Some(60), maximum: Some(62) }, "{work:?}");
    }
}

#[test]
fn each_reason_ends_the_file_process_with_its_own_code() {
    for stop in Stop::ALL {
        for work in WORKS {
            // The input of a test can stay open, so a process that reads it would not come back.
            let code = run_with(work, |_| Err(stop));
            assert_eq!(format!("{code:?}"), format!("{:?}", ExitCode::from(stop.code())));
        }
        assert_eq!(Stop::of(Some(stop.code().into())), Some(stop));
    }
    for code in [None, Some(0), Some(1), Some(101)] {
        assert_eq!(Stop::of(code), None);
    }
}

/// The person hears that the server has a problem, and not that the file is bad.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_process_that_stops_itself_saves_nothing() {
    let dir = new_dir();
    let (program, code) = (dir.join("program"), dir.join("code"));
    let script = format!("#!/bin/sh\nread code < '{}'\nexit \"$code\"\n", code.display());
    fs::write(&program, script).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
    let web = Web::start_with(program).await;
    let anna = web.sign_in("anna").await;
    for stop in Stop::ALL {
        fs::write(&code, format!("{}\n", stop.code())).unwrap();
        for act in ["look", "check", "save"] {
            let answer = web.import(&anna, act, Some("into items"), "name\na\n").await;
            assert_eq!(answer.status, 500, "{stop:?}, {act}: {}", answer.body);
            assert!(answer.body.contains("Its log has the reason."), "{}", answer.body);
        }
    }
    assert_eq!(web.rows(&anna, "items").await, json!([]));
}
