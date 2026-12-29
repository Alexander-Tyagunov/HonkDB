//! What Google's program does for a person who has only an account: it lists the projects and the computers, makes a key for `ssh` when
//! there is none, and has Google accept it.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::thread;

use serde::Deserialize;
use serde_json::Value as Json;

use super::{Google, Signing, find, sign_in};
use crate::cloud::{Account, Project, Server, is_project};
use crate::errors::DETAILS;
use crate::keys;
use crate::place::{Place, Proxy};
use crate::program;
use crate::text::shown;

/// The most projects of the list.
const MOST_PROJECTS: usize = 1000;
/// The mark of a server for HonkDB: `packaging/cloud/create-gcp.sh` and `docs/deploy-gcp.md` give it this label.
const LABEL: &str = "honkdb";
/// The disk for the data has this name on each server of our guide and our script since version 0.4.0.
const DISK: &str = "honk-data";

/// A computer in Google Cloud.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Machine {
    /// Its name there.
    pub name: String,
    /// Its project and its zone.
    pub google: Google,
}

#[derive(Deserialize)]
struct Listed {
    #[serde(rename = "projectId")]
    id: String,
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
struct Instance {
    name: String,
    /// The name or the address of the zone.
    zone: String,
    status: String,
    #[serde(default)]
    labels: BTreeMap<String, String>,
    #[serde(default)]
    disks: Vec<Disk>,
}

#[derive(Deserialize)]
struct Disk {
    #[serde(rename = "deviceName", default)]
    name: String,
}

impl Machine {
    /// The machine of a connection through the tunnel of Google.
    pub fn of(place: &Place) -> Option<Self> {
        let (Some(ssh), Some(Proxy::Google(google))) = (place.way().0, place.proxy()) else {
            return None;
        };
        let name = ssh.rsplit('@').next()?.split(':').next()?.to_owned();
        Some(Self { name, google: google.clone() })
    }

    /// The machine of a place for which Google must accept a key first, because the person gave no user or no key.
    pub fn without_key(place: &Place) -> Option<Self> {
        let (ssh, key, _) = place.way();
        let needs_key = !ssh?.contains('@') || key.is_none();
        Self::of(place).filter(|_| needs_key)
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

/// The account and its projects. Without an account, or with `is_new`, Google first asks the person in the browser.
///
/// Each start of Google's program takes about a second, so the two questions go out at the same time.
pub fn account(signing: &Signing, is_new: bool) -> Result<Account, String> {
    let program = find()?;
    if is_new {
        sign_in(signing)?;
    }
    if let Some(account) = look(&program)? {
        return Ok(account);
    }
    sign_in(signing)?;
    look(&program)?
        .ok_or_else(|| "Google's program gcloud has no active account. Sign in again.".into())
}

/// `None` without an account.
fn look(program: &Path) -> Result<Option<Account>, String> {
    thread::scope(|scope| {
        let projects = scope.spawn(|| projects(program));
        // Without an account, the projects are only an error.
        let Some(name) = name(program)? else { return Ok(None) };
        let projects = projects.join().map_err(|_| "The search for your projects stopped.")??;
        let is_cut = projects.len() >= MOST_PROJECTS;
        Ok(Some(Account { name, projects, is_cut }))
    })
}

fn projects(program: &Path) -> Result<Vec<Project>, String> {
    let limit = format!("--limit={MOST_PROJECTS}");
    let words = ["projects", "list", "--format=json(projectId,name)", &limit];
    let all: Vec<Listed> = read(&run(program, &words, &Signing::default())?)?;
    let all = all.into_iter().filter(|one| is_project(&one.id));
    Ok(all.map(|Listed { id, name }| Project { name: shown(name.trim()), id }).collect())
}

fn name(program: &Path) -> Result<Option<String>, String> {
    let words = ["auth", "list", "--format=json(account,status)"];
    let all: Vec<Json> = read(&run(program, &words, &Signing::default())?)?;
    let active = all.iter().find(|one| one["status"] == "ACTIVE");
    Ok(active.and_then(|one| one["account"].as_str()).map(shown))
}

/// The computers of a project that run. This is one question to Google, and it goes to no computer.
pub fn servers(project: &str, signing: &Signing) -> Result<Vec<Server>, String> {
    if !is_project(project) {
        return Err("Write the ID of the project as Google shows it.".into());
    }
    let of_project = format!("--project={project}");
    let form = "--format=json(name,zone,status,labels,disks[].deviceName)";
    let words = ["compute", "instances", "list", form, &of_project];
    let all: Vec<Instance> = read(&run(&find()?, &words, signing)?)?;
    let running = all.into_iter().filter(|one| one.status == "RUNNING");
    let all = running.filter_map(|Instance { name, zone, labels, disks, .. }| {
        // `…/zones/ZONE`, or only the name of the zone.
        let zone = zone.rsplit('/').next().unwrap_or_default().to_owned();
        let google = Google { project: project.to_owned(), zone };
        let machine = Machine { name, google };
        let has_honk = labels.contains_key(LABEL) || disks.iter().any(|disk| disk.name == DISK);
        machine.is_possible().then_some(Server {
            name: machine.name,
            proxy: Proxy::Google(machine.google),
            has_honk,
        })
    });
    Ok(all.collect())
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
    // This makes the key, has Google accept it, and waits until the computer knows it. Only that computer knows the name
    // of the person there.
    let answer = run(&program, &[&words[..], &["--command=whoami"]].concat(), signing)?;
    if let Some(user) = answer.lines().map(str::trim).rfind(|line| !line.is_empty())
        && is_user(user)
    {
        return Ok((user.to_owned(), key));
    }
    // A computer without that program. This connects to nothing.
    let command = run(&program, &[&words[..], &["--dry-run"]].concat(), signing)?;
    let user = user_in(&command).ok_or(
        "Google's program gcloud did not say who you are at this server. Update it, and try again.",
    )?;
    Ok((user, key))
}

/// The user in the command for `ssh` that Google's program would start. It names the computer by its number.
fn user_in(command: &str) -> Option<String> {
    let mut users = command.split_whitespace().filter_map(|word| {
        let (user, computer) = word.trim_matches('"').split_once('@')?;
        computer.starts_with("compute.").then_some(user)
    });
    users.next().filter(|user| is_user(user)).map(str::to_owned)
}

/// The name goes into a command.
fn is_user(name: &str) -> bool {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
    (1..=100).contains(&name.len()) && !name.starts_with('-') && name.chars().all(is_plain)
}

fn read<'a, T: Deserialize<'a>>(text: &'a str) -> Result<T, String> {
    serde_json::from_str(text).map_err(|_| {
        "Google's program gcloud gave an answer that this app does not know. Update it, and try again."
            .to_owned()
    })
}

/// Runs Google's program to its end. `signing` can stop it.
fn run(program: &Path, words: &[impl AsRef<OsStr>], signing: &Signing) -> Result<String, String> {
    let mut command = program::hidden(program);
    command.args(words).arg("--quiet");
    // Its reports about its use and its look for a newer version take time.
    command.envs(super::QUICK);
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
    let words = super::advice(&text).unwrap_or("Google's program gcloud stopped. Try again.");
    Err(format!("{words}{DETAILS}{}", shown(&text)))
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
