//! What Google's program does for a person who has only an account: it lists the computers, makes a key for `ssh` when
//! there is none, and has Google accept it.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::thread;

use serde::Deserialize;
use serde_json::Value as Json;

use super::{Google, Signing, find, sign_in};
use crate::keys;
use crate::place::{Place, Proxy};
use crate::program;
use crate::text::shown;

/// The most projects that the app asks for their computers.
const MOST_PROJECTS: usize = 100;
/// So many programs run at one time.
const AT_ONE_TIME: usize = 8;

/// A computer in Google Cloud.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Machine {
    /// Its name there.
    pub name: String,
    /// Its project and its zone.
    pub google: Google,
}

/// What the account can see.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Machines {
    /// The name of the account.
    pub account: String,
    /// The computers that run.
    pub all: Vec<Machine>,
}

#[derive(Deserialize)]
struct Project {
    #[serde(rename = "projectId")]
    id: String,
}

#[derive(Deserialize)]
struct Instance {
    name: String,
    /// The name or the address of the zone.
    zone: String,
    status: String,
}

impl Machine {
    /// The machine of a place for which Google must accept a key first, because the person gave no user or no key.
    pub fn without_key(place: &Place) -> Option<Self> {
        let (ssh, key, _) = place.way();
        let (ssh, Proxy::Google(google)) = (ssh?, place.proxy()?) else { return None };
        let name = ssh.rsplit('@').next()?.split(':').next()?.to_owned();
        let needs_key = !ssh.contains('@') || key.is_none();
        needs_key.then(|| Self { name, google: google.clone() })
    }

    /// The names go into a command, so nothing in them can begin another word or an option.
    pub fn is_possible(&self) -> bool {
        let is_plain = |c: char| c.is_ascii_alphanumeric() || c == '-';
        let Self { name, google } = self;
        (1..=63).contains(&name.len())
            && name.chars().all(is_plain)
            && [name, &google.project, &google.zone].iter().all(|name| !name.starts_with('-'))
            && google.is_possible()
    }
}

/// Lists the computers of the account. Without an account, or with `is_new`, Google first asks the person in the
/// browser.
pub fn machines(signing: &Signing, is_new: bool) -> Result<Machines, String> {
    let program = find()?;
    let mut name = if is_new { None } else { account(&program)? };
    if name.is_none() {
        sign_in(signing)?;
        name = account(&program)?;
    }
    let account = name.ok_or("Google's program gcloud has no active account. Sign in again.")?;
    let limit = format!("--limit={MOST_PROJECTS}");
    let words = ["projects", "list", "--format=json(projectId)", &limit];
    let projects: Vec<Project> = read(&run(&program, &words, &Signing::default())?)?;
    let mut result = Machines { account, ..Machines::default() };
    let (mut error, mut has_answer) = (None, false);
    for some in projects.chunks(AT_ONE_TIME) {
        let answers: Vec<_> = thread::scope(|scope| {
            let program = &program;
            let start = |project: &'_ Project| {
                let id = project.id.clone();
                scope.spawn(move || instances(program, &id))
            };
            let all: Vec<_> = some.iter().map(start).collect();
            all.into_iter().filter_map(|one| one.join().ok()).collect()
        });
        for answer in answers {
            match answer {
                Ok(all) => {
                    has_answer = true;
                    result.all.extend(all);
                }
                // Many projects have no computers, and refuse the question.
                Err(text) => error = Some(text),
            }
        }
    }
    match error {
        Some(error) if !has_answer => Err(error),
        _ => Ok(result),
    }
}

fn account(program: &Path) -> Result<Option<String>, String> {
    let words = ["auth", "list", "--format=json(account,status)"];
    let all: Vec<Json> = read(&run(program, &words, &Signing::default())?)?;
    let active = all.iter().find(|one| one["status"] == "ACTIVE");
    Ok(active.and_then(|one| one["account"].as_str()).map(shown))
}

fn instances(program: &Path, project: &str) -> Result<Vec<Machine>, String> {
    let of_project = format!("--project={project}");
    let words = ["compute", "instances", "list", &of_project, "--format=json(name,zone,status)"];
    let all: Vec<Instance> = read(&run(program, &words, &Signing::default())?)?;
    let running = all.into_iter().filter(|one| one.status == "RUNNING");
    let all = running.map(|Instance { name, zone, .. }| {
        let zone = zone.rsplit('/').next().unwrap_or_default().to_owned();
        Machine { name, google: Google { project: project.to_owned(), zone } }
    });
    Ok(all.filter(Machine::is_possible).collect())
}

/// Makes the key of Google's program when there is none, has Google accept it for this computer, and returns the name of
/// the person there and the key. It changes the project or the account of Google, which gets the public key.
pub fn accept_key(machine: &Machine, signing: &Signing) -> Result<(String, PathBuf), String> {
    if !machine.is_possible() {
        return Err(
            "Write the names of the machine, its project and its zone as Google shows them.".into(),
        );
    }
    let program = find()?;
    let key = keys::folder().ok_or("This computer has no home folder for the key.")?;
    let key = key.join(keys::GOOGLE);
    let Machine { name, google: Google { project, zone } } = machine;
    let (project, zone) = (format!("--project={project}"), format!("--zone={zone}"));
    let words = ["compute", "ssh", name, "--tunnel-through-iap", &project, &zone];
    // Only Google knows the name of the person at the other computer. This makes the key too, and connects to nothing.
    let command = run(&program, &[&words[..], &["--dry-run"]].concat(), signing)?;
    let user = user_in(&command).ok_or(
        "Google's program gcloud did not say who you are at this server. Update it, and try again.",
    )?;
    // The first connection has Google accept the key, and waits until the computer knows it.
    run(&program, &[&words[..], &["--command=true"]].concat(), signing)?;
    Ok((user, key))
}

/// The user in the command for `ssh` that Google's program would start. It names the computer by its number.
fn user_in(command: &str) -> Option<String> {
    let mut users = command.split_whitespace().filter_map(|word| {
        let (user, computer) = word.trim_matches('"').split_once('@')?;
        computer.starts_with("compute.").then_some(user)
    });
    let user = users.next()?;
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
    (!user.is_empty() && !user.starts_with('-') && user.chars().all(is_plain))
        .then(|| user.to_owned())
}

fn read<'a, T: Deserialize<'a>>(text: &'a str) -> Result<T, String> {
    serde_json::from_str(text).map_err(|_| {
        "Google's program gcloud gave an answer that this app does not know. Update it, and try again."
            .to_owned()
    })
}

/// Runs Google's program to its end. `signing` can stop it.
fn run(program: &Path, words: &[impl AsRef<OsStr>], signing: &Signing) -> Result<String, String> {
    let mut command = program::quiet(program);
    command.args(words).arg("--quiet");
    // It must never switch on a service of a project by itself.
    command.env("CLOUDSDK_CORE_SHOULD_PROMPT_TO_ENABLE_API", "false");
    let (is_good, output, errors) = signing.run(command)?;
    if is_good {
        return Ok(output);
    }
    // From the first error on. The lines before it are only news.
    let errors: Vec<_> = errors.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    let start = errors.iter().position(|line| line.starts_with("ERROR:"));
    let start = start.unwrap_or(errors.len().saturating_sub(4));
    let text: String = errors[start..].join(" ").chars().take(700).collect();
    Err(format!("Google's program gcloud stopped. {}", shown(&text)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_user_comes_only_from_the_computer_of_google() {
        let line = "/usr/bin/ssh -t -i /home/a/.ssh/google_compute_engine -o \"ProxyCommand x@y z\" -o \
                    HostKeyAlias=compute.42 anna_example_com@compute.42 -- true";
        assert_eq!(user_in(line).as_deref(), Some("anna_example_com"));
        for wrong in ["", "ssh a@b", "ssh -oX@compute.1", "ssh a;b@compute.1", "ssh @compute.1"] {
            assert_eq!(user_in(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn no_name_becomes_an_option_or_a_command() {
        let google = Google { project: "shop-1".into(), zone: "us-central1-a".into() };
        let machine = Machine { name: "honkdb".into(), google };
        assert!(machine.is_possible());
        for wrong in ["", "-x", "a b", "a;b", "a@b", "$(x)", "a\nb", "a/b"] {
            assert!(!Machine { name: wrong.into(), ..machine.clone() }.is_possible(), "{wrong}");
            let google = Google { project: wrong.into(), ..machine.google.clone() };
            assert!(!Machine { google, ..machine.clone() }.is_possible(), "{wrong}");
        }
    }
}
