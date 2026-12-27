//! People: the one-time password with which a computer joins.
//!
//! The server never gets a password that a person made. An admin gives a person a one-time password, and
//! the computer of the person makes two keys. It sends the SHA-256 of the first key, which goes with each
//! request, and the public half of the second one, which signs the changes of rights. Joining uses the
//! one-time password and saves both in one step. When the answer gets lost, the same computer can ask
//! again and gets the same answer.

use anyhow::{Result, bail};
use honk_core::Timestamp;
use zeroize::Zeroize;

use super::*;

/// The letters and digits of a one-time password. Nobody can take one for another: there is no i, l, o
/// and u.
const SIGNS: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";
/// Each one has 5 random bits, so these are 120.
const LENGTH: usize = 24;
/// A one-time password works for this time.
const LIFE: i64 = 24 * 60 * 60;
/// More would make the file of the users large.
const MAX_COMPUTERS: usize = 20;
/// The usual name of the first admin.
pub const FIRST: &str = "honk";

/// The one-time password of a person, without the password itself.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Invitation {
    sha256: String,
    /// The seconds after 1970-01-01.
    until: i64,
    /// The first admin can select a name of their own.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    may_rename: bool,
    /// The hash of the first key of the computer that used it. It stays until the end, so that this
    /// computer gets its answer again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    used_by: Option<String>,
}

impl Invitation {
    /// Returns the one-time password too.
    pub(super) fn new() -> Result<(String, Self)> {
        let text = random::<LENGTH>()?.map(|byte| SIGNS[usize::from(byte % 32)]);
        let groups: Vec<_> = text.chunks(4).map(String::from_utf8_lossy).collect();
        let password = groups.join("-");
        let sha256 = hash(&plain(&password));
        Ok((password, Self { sha256, until: now() + LIFE, may_rename: false, used_by: None }))
    }

    /// Says if somebody can still join with it.
    pub(super) fn is_open(&self) -> bool {
        self.used_by.is_none() && self.is_kept()
    }

    fn is_kept(&self) -> bool {
        now() < self.until
    }

    /// The last day, for the list.
    pub(super) fn until(&self) -> Option<Timestamp> {
        Timestamp::from_micros(self.until.saturating_mul(1_000_000))
    }
}

fn now() -> i64 {
    Timestamp::now().micros().div_euclid(1_000_000)
}

/// The password as the computer made it. A person can write it with large letters, without the lines, or
/// with a letter that looks like a digit.
fn plain(password: &str) -> String {
    let signs = password.chars().filter(|c| *c != '-' && !c.is_whitespace());
    let signs = signs.map(|c| match c.to_ascii_lowercase() {
        'o' => '0',
        'i' | 'l' => '1',
        c => c,
    });
    signs.collect()
}

/// What a computer sends to join.
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Joining {
    /// The one-time password.
    pub password: String,
    /// Another name for the first admin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// How the person calls this computer.
    pub computer: String,
    /// The SHA-256 of the key that goes with each request, as 64 hexadecimal digits.
    pub key_sha256: String,
    /// The public Ed25519 key for the signatures, as 64 hexadecimal digits.
    pub confirm_key: String,
}

/// The new keys of a computer that joined before. The members are as in [`Joining`].
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NewKeys {
    pub key_sha256: String,
    pub confirm_key: String,
}

fn check_keys(key_sha256: &str, confirm_key: &str) -> Result<()> {
    for (what, text) in [("key_sha256", key_sha256), ("confirm_key", confirm_key)] {
        if !is_hash(text) {
            bail!("{what} needs 64 of the characters 0-9 and a-f");
        }
    }
    if key_sha256 == confirm_key {
        bail!("the two keys must be different");
    }
    Ok(())
}

/// The one-time password does not stay in the memory.
impl Drop for Joining {
    fn drop(&mut self) {
        self.password.zeroize();
    }
}

impl Joining {
    fn check(&self) -> Result<()> {
        check_keys(&self.key_sha256, &self.confirm_key)?;
        check_name(&self.computer).map_err(|error| error.context("the name of the computer"))?;
        self.name.as_deref().map_or(Ok(()), check_name)
    }
}

pub(super) fn is_hash(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// What came out of a try to join.
#[derive(Debug, PartialEq, Eq)]
pub enum Joined {
    /// The computer can work as this user.
    Yes {
        user: Box<Signed>,
        /// It did not get this answer before.
        is_new: bool,
    },
    /// Nobody has this one-time password, or it is too old.
    Unknown,
    /// Another computer used it before.
    Used,
    /// The request has a mistake that the person can correct.
    Refused(String),
}

/// Uses a one-time password and saves the keys of a computer, both in one step.
pub fn join(db: &Path, joining: &Joining) -> Result<Joined> {
    let sha256 = hash(&plain(&joining.password));
    let has_it = |user: &User| {
        let own = user.invitation.as_ref().filter(|own| own.sha256 == sha256 && own.is_kept());
        own.is_some() && !user.has_ended()
    };
    // A wrong password does not wait for the lock, and writes nothing.
    if !load(&path(db))?.users.iter().any(has_it) {
        return Ok(Joined::Unknown);
    }
    if let Err(error) = joining.check() {
        return Ok(Joined::Refused(format!("{error:#}")));
    }
    let mut joined = Joined::Unknown;
    let saved = change(db, |file| {
        joined = file.join(joining, has_it)?;
        match joined {
            Joined::Yes { is_new: true, .. } => Ok(()),
            // Nothing changed, so the file stays as it is.
            _ => bail!("nothing to save"),
        }
    });
    match (joined, saved) {
        (Joined::Yes { is_new: true, .. }, Err(error)) => Err(error),
        // The error comes from the file and not from the look at the password.
        (Joined::Unknown, Err(error)) if load(&path(db)).is_err() => Err(error),
        (joined, _) => Ok(joined),
    }
}

const KNOWN: &str = "another user or computer has one of these keys: make new ones";

impl UserFile {
    /// Says if a user has one of these keys already.
    fn knows(&self, keys: [&str; 2]) -> bool {
        self.users.iter().flat_map(|user| &user.keys).any(|key| {
            let confirm = key.computer.as_ref().map(|computer| computer.confirm.as_str());
            keys.contains(&key.sha256.as_str()) || confirm.is_some_and(|own| keys.contains(&own))
        })
    }

    fn join(&mut self, joining: &Joining, has_it: impl Fn(&User) -> bool) -> Result<Joined> {
        let Some(place) = self.users.iter().position(has_it) else { return Ok(Joined::Unknown) };
        let user = &self.users[place];
        let Some(invitation) = &user.invitation else { return Ok(Joined::Unknown) };
        if let Some(by) = &invitation.used_by {
            let is_same = |key: &&Key| {
                let confirm = key.computer.as_ref().map(|computer| &computer.confirm);
                key.sha256 == *by
                    && key.sha256 == joining.key_sha256
                    && confirm == Some(&joining.confirm_key)
            };
            let same = user.keys.iter().find(is_same);
            return Ok(same.map_or(Joined::Used, |key| Joined::Yes {
                user: Box::new(Signed::new(user, key)),
                is_new: false,
            }));
        }
        let refused = |why: String| Ok(Joined::Refused(why));
        if self.knows([&joining.key_sha256, &joining.confirm_key]) {
            return refused(KNOWN.into());
        }
        if user.keys.len() >= MAX_COMPUTERS {
            return refused(format!(
                "a user can have {MAX_COMPUTERS} computers: an admin can remove one with honk \
                 user forget"
            ));
        }
        let is_there =
            |key: &Key| key.computer.as_ref().is_some_and(|one| one.name == joining.computer);
        if user.keys.iter().any(is_there) {
            return refused(format!(
                "this user has a computer with the name '{}': select another name",
                joining.computer
            ));
        }
        let old = user.name.clone();
        let name = joining.name.as_ref().filter(|name| **name != old);
        if let Some(name) = name {
            if !invitation.may_rename {
                return refused(format!(
                    "the name of this user is '{old}'. Only an admin changes it"
                ));
            }
            // Only the case can be different.
            if !name.eq_ignore_ascii_case(&old)
                && let Err(error) = self.take_name(name, false)
            {
                return refused(format!("{error:#}"));
            }
        }
        // This person can have records with the old name, from before a new `honk user setup`.
        if name.is_some_and(|name| !name.eq_ignore_ascii_case(&old)) {
            self.removed.push(old);
        }
        let user = &mut self.users[place];
        if let Some(name) = name {
            user.name.clone_from(name);
        }
        if let Some(invitation) = &mut user.invitation {
            invitation.used_by = Some(joining.key_sha256.clone());
        }
        let key = Key {
            sha256: joining.key_sha256.clone(),
            used: today(),
            computer: Some(Computer {
                name: joining.computer.clone(),
                confirm: joining.confirm_key.clone(),
            }),
        };
        let signed = Box::new(Signed::new(user, &key));
        user.keys.push(key);
        Ok(Joined::Yes { user: signed, is_new: true })
    }
}

/// Makes the first admin and returns the name and the one-time password. An admin who has no computer
/// yet gets a new one.
pub fn setup(db: &Path, name: &str) -> Result<(String, String)> {
    if !db.try_exists()? {
        bail!("there is no database {}", db.display());
    }
    check_name(name)?;
    let (password, mut invitation) = Invitation::new()?;
    invitation.may_rename = true;
    let id = hex(&random::<16>()?);
    let mut shown = name.to_owned();
    change(db, |file| {
        let is_admin = |user: &&mut User| user.person && user.access == Some(Role::Admin);
        let mut admins: Vec<_> = file.users.iter_mut().filter(is_admin).collect();
        if let Some(admin) = admins.iter().find(|admin| !admin.keys.is_empty()) {
            bail!(
                "'{name}' is an admin already. For another computer or a lost password: honk user \
                 invite DB {name}",
                name = admin.name
            );
        }
        if let Some(admin) = admins.first_mut() {
            shown.clone_from(&admin.name);
            admin.invitation = Some(invitation);
            return Ok(());
        }
        file.take_name(name, false)?;
        file.users.push(User {
            id,
            name: name.into(),
            person: true,
            access: Some(Role::Admin),
            role: None,
            knowledge: Knowledge::None,
            publish: false,
            last_day: None,
            keys: Vec::new(),
            invitation: Some(invitation),
        });
        Ok(())
    })?;
    Ok((shown, password))
}

/// Gives a person a new one-time password. With `ends_others`, all computers of the person stop.
pub fn invite(db: &Path, name: &str, ends_others: bool) -> Result<String> {
    let (password, invitation) = Invitation::new()?;
    change(db, |file| {
        let user = file.user(name)?;
        if !user.person {
            bail!("'{name}' is an app. Use honk user token");
        }
        if ends_others {
            user.keys.clear();
        }
        user.invitation = Some(invitation);
        Ok(())
    })?;
    Ok(password)
}

/// Gives the computer behind `old` new keys. The old ones stop with the next request.
pub fn renew(db: &Path, old: &Signed, new: &NewKeys) -> Result<()> {
    check_keys(&new.key_sha256, &new.confirm_key)?;
    change(db, |file| {
        if file.knows([&new.key_sha256, &new.confirm_key]) {
            bail!(KNOWN);
        }
        let user = file.users.iter_mut().find(|user| user.id == old.id);
        let mut keys = user.into_iter().flat_map(|user| &mut user.keys);
        let key = keys.find(|key| key.sha256 == old.sha256);
        // An admin can remove the computer in the time after the look at the token.
        let key = key.context("this computer is not one of the user any more")?;
        let computer = key.computer.as_mut().context("an app has no computer")?;
        computer.confirm.clone_from(&new.confirm_key);
        key.sha256.clone_from(&new.key_sha256);
        key.used = today();
        Ok(())
    })
}

/// Removes one computer of a person. It stops with the next request.
pub fn forget(db: &Path, name: &str, computer: &str) -> Result<()> {
    change(db, |file| {
        let user = file.user(name)?;
        let count = user.keys.len();
        user.keys.retain(|key| key.computer.as_ref().is_none_or(|one| one.name != computer));
        if user.keys.len() == count {
            bail!("'{name}' has no computer '{computer}'. honk user list shows them");
        }
        Ok(())
    })
}
