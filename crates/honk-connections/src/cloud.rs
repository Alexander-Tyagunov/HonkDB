//! The clouds where a person signs in and selects a database, in the same steps for each one: the account, its projects,
//! and the servers of one project. The app and the web interface know only these steps.
//!
//! A new cloud gets a value in [`Provider`]. Then the compiler shows each place that needs its part: the words of its
//! screens, its program, and its [`Proxy`], which carries the account, the project and the region of a server. These go
//! into the name of the connection, of its secret and of its key in `known_hosts`, so two servers never share one.
//!
//! A search only reads what the cloud lists. It connects to no server and changes nothing.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::google::{self, Google, Machine, Signing};
use crate::known::{Known, List, lock, read_text, write};
use crate::place::{Place, Proxy};

/// A cloud that works.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    /// Google Cloud, with the Identity-Aware Proxy.
    Google,
}

/// The account of a person, and what it can see.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Account {
    /// The name of the account.
    pub name: String,
    /// The projects, in the order of their names.
    pub projects: Vec<Project>,
    /// There are more projects than the app asks for.
    pub is_cut: bool,
}

/// What an account divides its servers into.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Project {
    /// The name in the commands. Nothing in it can begin another word.
    pub id: String,
    /// The name for a person. Others in the project can write it, so it is only a text.
    pub name: String,
}

/// A computer that can have a database.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Server {
    /// Its name in the cloud.
    pub name: String,
    /// The way to it.
    pub proxy: Proxy,
    /// It has the mark of a server that our guide or our script made, or this computer has a connection to it. This is
    /// only a hint: others in the project can write the mark, and it does not say that HonkDB runs.
    pub has_honk: bool,
}

impl Server {
    /// What tells it from another one with the same name in this project.
    pub fn zone(&self) -> &str {
        match &self.proxy {
            Proxy::Google(google) => &google.zone,
            Proxy::Command(_) => "",
        }
    }
}

impl Provider {
    /// All that a person can select.
    pub const ALL: [Self; 1] = [Self::Google];

    /// Its name for a person.
    pub fn name(self) -> &'static str {
        match self {
            Self::Google => "Google Cloud",
        }
    }

    /// The cloud of a connection.
    pub fn of(place: &Place) -> Option<Self> {
        match place.proxy()? {
            Proxy::Google(_) => Some(Self::Google),
            Proxy::Command(_) => None,
        }
    }

    /// The account with its projects. Without an account, or with `is_new`, the cloud first asks the person in the
    /// browser.
    pub fn account(self, signing: &Signing, is_new: bool) -> Result<Account, String> {
        let mut account = match self {
            Self::Google => google::account(signing, is_new)?,
        };
        account.projects.sort_by_cached_key(|one| (one.name.to_lowercase(), one.id.clone()));
        Ok(account)
    }

    /// The servers of one project that run. First come the ones with HonkDB, and each part is in the order of the names.
    pub fn servers(
        self,
        project: &str,
        list: &List,
        signing: &Signing,
    ) -> Result<Vec<Server>, String> {
        let mut all = match self {
            Self::Google => google::servers(project, signing)?,
        };
        mark(&mut all, &list.read().unwrap_or_default());
        all.sort_by(|a, b| (!a.has_honk, &a.name, a.zone()).cmp(&(!b.has_honk, &b.name, b.zone())));
        Ok(all)
    }
}

/// A saved connection worked at least one time, so its server has HonkDB.
fn mark(servers: &mut [Server], saved: &[Known]) {
    let saved = saved.iter().filter_map(|known| match known {
        Known::Cloud(place) => Machine::of(place),
        Known::File(_) => None,
    });
    let saved: Vec<_> = saved.collect();
    for server in servers {
        let is_saved = |machine: &Machine| {
            machine.name == server.name && server.proxy == Proxy::Google(machine.google.clone())
        };
        server.has_honk |= saved.iter().any(is_saved);
    }
}

/// The only server that a person can mean, so that nobody has to click on it.
pub fn only(servers: &[Server]) -> Option<&Server> {
    match servers {
        [one] => Some(one),
        [one, next, ..] if one.has_honk && !next.has_honk => Some(one),
        _ => None,
    }
}

/// The last project of each cloud, for the next form. It is in a file of its own next to the list of the databases, and
/// version 0.4.0 does not look at it. Without it, the person only selects the project again, so no error matters.
pub struct Last(Option<PathBuf>);

impl Last {
    /// The file next to this list.
    pub fn of(list: &List) -> Self {
        Self(list.beside("projects.json"))
    }

    fn all(&self) -> BTreeMap<Provider, String> {
        let text = self.0.as_deref().and_then(|path| read_text(path).ok().flatten());
        text.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
    }

    /// The project from the last time.
    pub fn read(&self, provider: Provider) -> Option<String> {
        self.all().remove(&provider).filter(|project| is_project(project))
    }

    /// Keeps the project that the person selected.
    pub fn save(&self, provider: Provider, project: &str) {
        let Some(path) = &self.0 else { return };
        // Another window can save the project of another cloud.
        let Ok(_lock) = lock(path) else { return };
        let mut all = self.all();
        if all.insert(provider, project.to_owned()).as_deref() != Some(project)
            && let Ok(text) = serde_json::to_vec_pretty(&all)
        {
            let _ = write(path, &text);
        }
    }
}

/// Whether a command can take this name.
pub(crate) fn is_project(id: &str) -> bool {
    let google = Google { project: id.to_owned(), zone: "a".into() };
    google.is_possible() && !id.starts_with('-')
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use std::fs;

    use super::*;
    use crate::place::{Net, Ssh};
    use crate::test_dir::TestDir;

    fn google(project: &str) -> Google {
        Google { project: project.into(), zone: "us-central1-a".into() }
    }

    fn server(name: &str, has_honk: bool) -> Server {
        Server { name: name.into(), proxy: Proxy::Google(google("shop")), has_honk }
    }

    #[test]
    fn a_server_with_a_saved_connection_has_honk() {
        let saved = |name: &str, project: &str| {
            let ssh = Some(Ssh {
                host: format!("anna@{name}:22"),
                key: None,
                proxy: Some(Proxy::Google(google(project))),
                settings: Some(false),
            });
            let net = Some(Net { ssh, proof: None });
            Known::Cloud(Place {
                host: "localhost".into(),
                port: 7600,
                cert: None,
                login: None,
                net,
            })
        };
        let mut all = ["one", "two", "three"].map(|name| server(name, false));
        // The same name in another project is another server.
        mark(
            &mut all,
            &[saved("one", "shop"), saved("two", "other"), Known::File("/three".into())],
        );
        assert_eq!(all.map(|one| one.has_honk), [true, false, false]);
    }

    #[test]
    fn only_a_server_without_a_doubt_needs_no_click() {
        let of = |marks: &[bool]| {
            let all: Vec<_> = marks.iter().map(|mark| server("a", *mark)).collect();
            only(&all).is_some()
        };
        for (marks, expected) in [
            (&[][..], false),
            (&[false], true),
            (&[true], true),
            (&[true, false, false], true),
            (&[true, true], false),
            (&[true, true, false], false),
            (&[false, false], false),
        ] {
            assert_eq!(of(marks), expected, "{marks:?}");
        }
    }

    #[test]
    fn the_last_project_stays_and_a_damaged_file_only_forgets_it() {
        let dir = TestDir::new("app-last-project");
        let list = List::at(dir.join("app/databases.json"));
        let last = Last::of(&list);
        assert_eq!(last.read(Provider::Google), None);
        last.save(Provider::Google, "shop-1");
        assert_eq!(Last::of(&list).read(Provider::Google).as_deref(), Some("shop-1"));
        for wrong in ["{", r#"{"google":"--x"}"#, r#"{"google":"a b"}"#, r#"{"other":"a"}"#, "[]"] {
            fs::write(dir.join("app/projects.json"), wrong).unwrap();
            assert_eq!(last.read(Provider::Google), None, "{wrong}");
        }
        last.save(Provider::Google, "shop-2");
        assert_eq!(last.read(Provider::Google).as_deref(), Some("shop-2"));
    }
}
