//! Where a database is, in one word, for the lists of the app, the web interface and `honk connection`.
//!
//! It comes only from the way to the database, and nobody saves it. So it is right for each connection from before, and
//! a person who gives a name and a color changes nothing about it. It is not a proof: a tunnel or a name can lead to
//! another place.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::known::Known;
use crate::place::{Place, Proxy};

/// Where a database is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Origin {
    /// A file or a server on this computer.
    Local,
    /// Google Cloud.
    GCloud,
    /// Amazon Web Services.
    #[serde(rename = "AWS")]
    Aws,
    /// Microsoft Azure.
    Azure,
    /// Each other server.
    Cloud,
}

/// The ends of the names that only this cloud gives to its computers.
const DOMAINS: [(&str, Origin); 5] = [
    (".amazonaws.com", Origin::Aws),
    (".amazonaws.com.cn", Origin::Aws),
    (".cloudapp.azure.com", Origin::Azure),
    (".cloudapp.net", Origin::Azure),
    (".bc.googleusercontent.com", Origin::GCloud),
];
/// The programs of the clouds.
const PROGRAMS: [(&str, Origin); 3] =
    [("aws", Origin::Aws), ("az", Origin::Azure), ("gcloud", Origin::GCloud)];
/// They only start another program. The guide of AWS has its command in `sh -c "…"`.
const STARTERS: [&str; 9] =
    ["sh", "bash", "zsh", "env", "exec", "cmd", "powershell", "pwsh", "nohup"];

impl Origin {
    /// Looks only at the text of the connection, and asks nobody.
    pub fn of(known: &Known) -> Self {
        match known {
            Known::File(_) => Self::Local,
            Known::Cloud(place) if place.is_here() => Self::Local,
            Known::Cloud(place) => Self::of_place(place),
        }
    }

    fn of_place(place: &Place) -> Self {
        let (ssh, _, to) = place.way();
        // The first computer on the way says where it goes. The one after it can have a name that means nothing here.
        let host = computer(ssh.unwrap_or(to));
        match place.proxy() {
            Some(Proxy::Google(_)) => Self::GCloud,
            Some(Proxy::Command(command)) => {
                of_command(command).or_else(|| of_host(&host)).unwrap_or(Self::Cloud)
            }
            None if is_local(&host) => Self::Local,
            None => of_host(&host).unwrap_or(Self::Cloud),
        }
    }

    /// The word for a person.
    pub fn name(self) -> &'static str {
        match self {
            Self::Local => "Local",
            Self::GCloud => "GCloud",
            Self::Aws => "AWS",
            Self::Azure => "Azure",
            Self::Cloud => "Cloud",
        }
    }
}

/// The name in `USER@HOST:PORT`.
pub(crate) fn computer(address: &str) -> String {
    let host = address.rsplit('@').next().unwrap_or_default();
    let host = match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or_default(),
        // An address of IPv6 has more than one colon.
        None if host.matches(':').count() == 1 => host.split(':').next().unwrap_or_default(),
        None => host,
    };
    host.trim_end_matches('.').to_ascii_lowercase()
}

fn is_local(host: &str) -> bool {
    host == "localhost"
        || host.parse::<std::net::IpAddr>().is_ok_and(|address| address.is_loopback())
}

fn of_host(host: &str) -> Option<Origin> {
    DOMAINS.iter().find(|(end, _)| host.ends_with(end)).map(|(_, origin)| *origin)
}

/// The program that a command starts. A word of the cloud later in the command means nothing.
fn of_command(command: &str) -> Option<Origin> {
    let command = command.trim();
    // A path with a space has quotes around it.
    let quote = command.chars().next().filter(|c| "\"'".contains(*c));
    let (first, rest) = quote
        .and_then(|quote| command[1..].split_once(quote))
        .map_or((None, command), |(first, rest)| (Some(first), rest));
    let rest = rest.split(|c: char| c.is_whitespace() || "\"'".contains(c));
    let mut words = first.into_iter().chain(rest).filter(|word| !word.is_empty()).map(|word| {
        let name = Path::new(word.rsplit(['/', '\\']).next().unwrap_or(word));
        name.file_stem().unwrap_or_default().to_string_lossy().to_ascii_lowercase()
    });
    let is_before = |word: &String| {
        // An option of the shell, or a variable for the program.
        STARTERS.contains(&word.as_str())
            || word.starts_with(['-', '%'])
            || word.contains('=')
            || word == "c"
    };
    let program = words.find(|word| !is_before(word))?;
    PROGRAMS.iter().find(|(name, _)| *name == program).map(|(_, origin)| *origin)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::google::Google;
    use crate::place::{Net, Ssh};

    fn direct(host: &str) -> Place {
        let net = Some(Net { ssh: None, proof: None });
        Place { host: host.into(), port: 7600, cert: None, login: None, net }
    }

    fn through(host: &str, proxy: Option<Proxy>) -> Place {
        let ssh = Some(Ssh { host: host.into(), key: None, proxy, settings: None });
        Place { net: Some(Net { ssh, proof: None }), ..direct("localhost") }
    }

    #[test]
    fn each_way_has_one_word() {
        let google = Google { project: "aws".into(), zone: "az".into() };
        let old = Place { net: None, ..direct("honkdb") };
        let ring = |host: &str| Place { login: Some("anna".into()), net: None, ..direct(host) };
        for (place, origin) in [
            (direct("localhost"), Origin::Local),
            (direct("127.0.0.1"), Origin::Local),
            (direct("::1"), Origin::Local),
            (ring("unix:/run/honk"), Origin::Local),
            (ring("https://127.0.0.1:7600"), Origin::Local),
            (ring("anna@db.example.com"), Origin::Cloud),
            (direct("db.example.com"), Origin::Cloud),
            // Version 0.4.0 saves only this, and it says nothing about the cloud.
            (old, Origin::Cloud),
            // The database at the other computer is `localhost` there, and not here.
            (through("anna@203.0.113.10", None), Origin::Cloud),
            (through("anna@[2001:db8::1]:22", None), Origin::Cloud),
            (through("ubuntu@ec2-1-2-3-4.compute-1.amazonaws.com:22", None), Origin::Aws),
            (direct("DB.westeurope.cloudapp.azure.com."), Origin::Azure),
            (direct("amazonaws.com.example.org"), Origin::Cloud),
            (through("honk-1", Some(Proxy::Google(google))), Origin::GCloud),
        ] {
            assert_eq!(Origin::of(&Known::Cloud(place.clone())), origin, "{}", place.shown());
        }
        assert_eq!(Origin::of(&Known::File("/aws/shop.honk".into())), Origin::Local);
    }

    #[test]
    fn a_command_belongs_to_the_cloud_of_its_program() {
        for (command, origin) in [
            ("aws ssm start-session --target %h", Origin::Aws),
            (
                "sh -c \"aws ssm start-session --target %h --parameters 'portNumber=%p'\"",
                Origin::Aws,
            ),
            ("/usr/local/bin/aws ssm start-session", Origin::Aws),
            (r#""C:\Program Files\Amazon\AWSCLIV2\aws.exe" ssm"#, Origin::Aws),
            (r"C:\aws\aws.exe ssm start-session", Origin::Aws),
            ("env AWS_PROFILE=work aws ssm start-session", Origin::Aws),
            ("az network bastion tunnel --name b", Origin::Azure),
            ("az.cmd ssh vm", Origin::Azure),
            ("gcloud compute start-iap-tunnel %h %p", Origin::GCloud),
            ("nc -X 5 -x aws %h %p", Origin::Cloud),
            ("ssh -W %h:%p aws", Origin::Cloud),
            ("", Origin::Cloud),
        ] {
            let place = through("db", Some(Proxy::Command(command.into())));
            assert_eq!(Origin::of(&Known::Cloud(place)), origin, "{command}");
        }
    }
}
