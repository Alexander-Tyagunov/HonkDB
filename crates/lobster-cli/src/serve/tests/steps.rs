//! Compares the users of a server with a small model of the rules, after each of many random steps.
//!
//! The model is a list and some plain rules. It shares no code with the program. Each step is a request
//! of somebody: an admin, a person, an app, or somebody with a key that stopped. After each step, the
//! complete list and each key that ever existed must be as in the model.

use std::collections::BTreeMap;

use lobster_core::{Date, NoteRight};

use super::people::{ask, join, sign};
use super::*;
use crate::ring::keys::Keys;
use crate::users::orders::list;
use crate::users::people::setup;

const STEPS: usize = 1500;
const NAMES: [&str; 6] = ["ada", "bo", "cy", "Bo", "di", "ed"];
/// Two times "admin", because most rules are about it.
const ROLES: [&str; 6] = ["read", "write", "admin", "admin", "backup", "own"];
const KNOWLEDGE: [&str; 3] = ["none", "use", "add"];

struct Rng(u64);

impl Rng {
    fn below(&mut self, end: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 >> 11).unwrap() % end
    }

    fn one<T: Copy>(&mut self, all: &[T]) -> T {
        all[self.below(all.len())]
    }

    /// `true` in one of `times`.
    fn is(&mut self, times: usize) -> bool {
        self.below(times) == 0
    }
}

/// A user in the model. A key is a number.
#[derive(Clone, Debug)]
struct Person {
    name: String,
    is_person: bool,
    role: &'static str,
    knowledge: &'static str,
    publish: bool,
    days: Option<u16>,
    /// With the name of the computer. An app has one key and an empty name.
    keys: Vec<(usize, String)>,
    /// The number of the one-time password, and the key that used it.
    invitation: Option<(usize, Option<usize>)>,
}

/// Why the model refuses an order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Why {
    Mistake,
    /// An app would be an admin without an end.
    EndlessApp,
    /// Nobody could manage the users.
    LastAdmin,
    /// A user with this name was removed before.
    OldName,
}

#[derive(Clone, Default)]
struct Model {
    users: Vec<Person>,
    removed: Vec<String>,
    keys: usize,
    passwords: usize,
}

fn fits(role: &str, knowledge: &str) -> bool {
    matches!((role, knowledge), (_, "none") | ("read", "use") | ("write" | "admin", "use" | "add"))
}

fn known<const N: usize>(all: [&'static str; N], text: &Json) -> &'static str {
    all.into_iter().find(|one| text == one).unwrap()
}

impl Model {
    fn place(&self, name: &str) -> Option<usize> {
        self.users.iter().position(|user| user.name.to_lowercase() == name.to_lowercase())
    }

    fn owner(&self, key: usize) -> Option<&Person> {
        self.users.iter().find(|user| user.keys.iter().any(|(own, _)| *own == key))
    }

    /// Somebody can always manage the users, and an app never for ever.
    fn check(&self, had_admin: bool) -> Result<(), Why> {
        let is_endless =
            |user: &Person| !user.is_person && user.role == "admin" && user.days.is_none();
        if self.users.iter().any(is_endless) {
            return Err(Why::EndlessApp);
        }
        if had_admin && !self.has_admin() { Err(Why::LastAdmin) } else { Ok(()) }
    }

    fn has_admin(&self) -> bool {
        self.users.iter().any(|user| {
            let can_join = matches!(user.invitation, Some((_, None)));
            let is_admin = user.is_person && user.role == "admin" && user.days.is_none();
            is_admin && (can_join || !user.keys.is_empty())
        })
    }

    /// Runs an order.
    fn after(&self, order: &Json) -> Result<Self, Why> {
        let mut new = self.clone();
        let name = order["name"].as_str().unwrap();
        let days = order["days"].as_u64().map(|days| days.try_into().unwrap());
        if order["op"] == "add" {
            new.add(order, name, days)?;
        } else {
            let place = new.place(name).ok_or(Why::Mistake)?;
            let (key, password) = (new.keys, new.passwords);
            let user = &mut new.users[place];
            match order["op"].as_str().unwrap() {
                "change" => user.change(order, days).ok_or(Why::Mistake)?,
                "token" if !user.is_person => {
                    user.keys = vec![(key, String::new())];
                    new.keys += 1;
                }
                "invite" if user.is_person => {
                    user.invitation = Some((password, None));
                    if order["end_others"] == true {
                        user.keys.clear();
                    }
                    new.passwords += 1;
                }
                "forget" if user.is_person => {
                    let place = user.keys.iter().position(|(_, one)| order["computer"] == *one);
                    let place = place.ok_or(Why::Mistake)?;
                    user.keys.remove(place);
                }
                "remove" => {
                    let gone = new.users.remove(place);
                    new.removed.push(gone.name.to_lowercase());
                }
                _ => return Err(Why::Mistake),
            }
        }
        new.check(self.has_admin())?;
        Ok(new)
    }

    fn add(&mut self, order: &Json, name: &str, days: Option<u16>) -> Result<(), Why> {
        let (small, is_person) = (name.to_lowercase(), order["person"] == true);
        let (role, knowledge) =
            (known(ROLES, &order["role"]), known(KNOWLEDGE, &order["knowledge"]));
        if self.place(name).is_some() || !fits(role, knowledge) {
            return Err(Why::Mistake);
        }
        if order["again"] != true && self.removed.contains(&small) {
            return Err(Why::OldName);
        }
        self.removed.retain(|old| *old != small);
        let (mut keys, mut invitation) = (Vec::new(), None);
        if is_person {
            invitation = Some((self.passwords, None));
            self.passwords += 1;
        } else {
            keys.push((self.keys, String::new()));
            self.keys += 1;
        }
        let (name, publish) = (name.into(), false);
        self.users.push(Person {
            name,
            is_person,
            role,
            knowledge,
            publish,
            days,
            keys,
            invitation,
        });
        Ok(())
    }

    /// What `/v1/join` answers for a key and a one-time password.
    fn join(&mut self, key: usize, password: usize, computer: &str) -> u16 {
        let has_it =
            |user: &&mut Person| user.invitation.is_some_and(|(number, _)| number == password);
        let Some(user) = self.users.iter_mut().find(has_it) else { return 401 };
        if user.invitation.unwrap().1.is_some() {
            return 409;
        }
        if user.keys.iter().any(|(_, one)| one == computer) {
            return 400;
        }
        user.keys.push((key, computer.into()));
        user.invitation = Some((password, Some(key)));
        200
    }

    /// The list, as the program must show it.
    fn shown(&self) -> Json {
        let day = |days: u16| {
            let day = i64::from(Date::today().days()) + i64::from(days);
            Date::from_days(day).unwrap().to_string()
        };
        let user = |user: &Person| {
            let is_own = user.role == "own";
            let computers = user.keys.iter().map(|(_, name)| name).filter(|name| !name.is_empty());
            json!({
                "name": user.name,
                "person": user.is_person,
                "role": (!is_own).then_some(user.role),
                "database_role": is_own.then_some(user.role),
                "knowledge": user.knowledge,
                "publish": user.publish,
                "last_day": user.days.map(day),
                "computers": computers.collect::<Vec<_>>(),
                "can_join": matches!(user.invitation, Some((_, None))),
            })
        };
        self.users.iter().map(user).collect()
    }
}

impl Person {
    fn change(&mut self, order: &Json, days: Option<u16>) -> Option<()> {
        let parts = ["role", "knowledge", "days", "publish"];
        let has_part = parts.iter().any(|part| !order[part].is_null());
        let no_end = order["no_end"] == true;
        if !has_part && !no_end || no_end && days.is_some() {
            return None;
        }
        if !order["role"].is_null() {
            self.role = known(ROLES, &order["role"]);
            // A smaller role takes a right away that it cannot have.
            if !fits(self.role, self.knowledge) {
                self.knowledge = "none";
            }
        }
        if !order["knowledge"].is_null() {
            self.knowledge = known(KNOWLEDGE, &order["knowledge"]);
        }
        self.publish &= self.role != "own";
        if order["publish"] == true && self.role == "own" || !fits(self.role, self.knowledge) {
            return None;
        }
        self.publish = order["publish"].as_bool().unwrap_or(self.publish);
        self.days = if no_end { None } else { days.or(self.days) };
        Some(())
    }
}

/// A random order. Many of them have a mistake.
fn order(random: &mut Rng) -> Json {
    let name = random.one(&NAMES);
    let role = random.one(&ROLES);
    let maybe = |random: &mut Rng, value: Json| if random.is(2) { value } else { Json::Null };
    let days = json!(random.below(90) + 1);
    match random.below(12) {
        0..=3 => json!({
            "op": "add",
            "name": name,
            "person": random.is(2),
            "role": role,
            "knowledge": KNOWLEDGE[random.below(4).saturating_sub(1)],
            "days": maybe(random, days),
            "again": !random.is(4),
        }),
        4..=6 => {
            let knowledge = json!(random.one(&KNOWLEDGE));
            let publish = json!(random.is(2));
            json!({
                "op": "change",
                "name": name,
                "role": maybe(random, role.into()),
                "knowledge": maybe(random, knowledge),
                "days": maybe(random, days),
                "no_end": random.is(4),
                "publish": maybe(random, publish),
            })
        }
        7 => json!({ "op": "token", "name": name }),
        8 => json!({ "op": "invite", "name": name, "end_others": random.is(3) }),
        9 => json!({ "op": "forget", "name": name, "computer": random.one(&["a", "b"]) }),
        _ => json!({ "op": "remove", "name": name }),
    }
}

/// Compares the status. After many wrong secrets, the server can also say that the client must wait.
fn check(status: u16, right: u16, details: &Json) -> u16 {
    let is_wait = status == 429 && right == 401;
    assert!(status == right || is_wait, "{status} is not {right}: {details}");
    right
}

/// The program and the model, and all secrets that ever existed.
struct Both {
    server: Server,
    model: Model,
    /// An app has only the first key.
    keys: Vec<Keys>,
    passwords: Vec<String>,
    refused: BTreeMap<Why, usize>,
}

impl Both {
    /// The complete list and the rights of each key must be equal.
    fn compare(&self, step: usize) {
        let path = self.server.dir.join("shop.lobster");
        let mut shown = serde_json::to_value(list(&path).unwrap()).unwrap();
        for user in shown.as_array_mut().unwrap() {
            let user = user.as_object_mut().unwrap();
            user.remove("used");
            let open = user.remove("can_join_until").is_some_and(|until| !until.is_null());
            user.insert("can_join".into(), open.into());
            for computer in user["computers"].as_array_mut().unwrap() {
                *computer = computer["name"].take();
            }
        }
        assert_eq!(shown, self.model.shown(), "step {step}");
        let users = Users::of(&path);
        for (number, key) in self.keys.iter().enumerate() {
            let found = users.find(&key.token).unwrap();
            let owner = self.model.owner(number);
            assert_eq!(found.is_some(), owner.is_some(), "step {step}, key {number}");
            let (Some(found), Some(owner)) = (found, owner) else { continue };
            let notes = match (owner.role, owner.knowledge) {
                ("admin", _) | (_, "add") => NoteRight::Write,
                (_, "use") => NoteRight::Read,
                _ => NoteRight::None,
            };
            let role = if owner.role == "own" { "write" } else { owner.role };
            assert_eq!(found.name, owner.name);
            assert_eq!(serde_json::to_value(found.role).unwrap(), role, "step {step}");
            assert_eq!(found.only.is_some(), owner.role == "own", "step {step}");
            assert_eq!(found.sight().notes, notes, "step {step}");
            assert_eq!(found.confirm.is_some(), owner.is_person, "step {step}");
        }
    }

    /// Somebody sends an order, with or without a signature.
    async fn order(&mut self, order: &Json, actor: usize, signs: bool) -> u16 {
        let body = order.to_string();
        let user = self.model.owner(actor);
        let can_sign = user.is_some_and(|user| user.is_person);
        let head = if signs && can_sign {
            sign(&self.server, &self.keys[actor], "/v1/users", &body).await
        } else {
            String::new()
        };
        let token = &self.keys[actor].token;
        let (status, answer) = ask(&self.server, token, "/v1/users", &head, &body).await;
        let right = match user {
            None => 401,
            Some(user) if user.is_person && user.role == "admin" && signs => {
                match self.model.after(order) {
                    Err(why) => {
                        *self.refused.entry(why).or_default() += 1;
                        400
                    }
                    Ok(new) => {
                        self.model = new;
                        200
                    }
                }
            }
            Some(_) => 403,
        };
        let status = check(status, right, &json!([order, actor, answer]));
        if let Some(token) = answer["token"].as_str() {
            let token = zeroize::Zeroizing::new(token.to_owned());
            self.keys.push(Keys { token, ..Keys::new().unwrap() });
        }
        self.passwords.extend(answer["password"].as_str().map(str::to_owned));
        assert_eq!(
            (self.keys.len(), self.passwords.len()),
            (self.model.keys, self.model.passwords)
        );
        status
    }

    async fn join(&mut self, password: usize, computer: &str) -> u16 {
        let keys = Keys::new().unwrap();
        let right = self.model.join(self.keys.len(), password, computer);
        let (status, answer) = join(&self.server, &keys, &self.passwords[password], computer).await;
        let status = check(status, right, &answer);
        self.keys.push(keys);
        self.model.keys += 1;
        status
    }

    async fn renew(&mut self, actor: usize) -> u16 {
        let keys = Keys::new().unwrap();
        let body = serde_json::to_string(&keys.public().unwrap()).unwrap();
        let old = &self.keys[actor];
        let (new, user) = (self.keys.len(), self.model.owner(actor));
        let (right, head) = match user {
            None => (401, String::new()),
            Some(user) if !user.is_person => (403, String::new()),
            Some(_) => (200, sign(&self.server, old, "/v1/renew", &body).await),
        };
        let (status, answer) = ask(&self.server, &old.token, "/v1/renew", &head, &body).await;
        let status = check(status, right, &answer);
        if status == 200 {
            let all = self.model.users.iter_mut().flat_map(|user| &mut user.keys);
            all.filter(|(key, _)| *key == actor).for_each(|(key, _)| *key = new);
        }
        self.keys.push(keys);
        self.model.keys += 1;
        status
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_users_are_as_in_the_model_after_each_step() {
    let mut random = Rng(0x9E37_79B9_7F4A_7C15);
    let mut counts = BTreeMap::<String, usize>::new();
    let mut limits = Limits::new(256 << 20);
    limits.rate = 0;
    let dir = new_dir();
    let db = Database::create(dir.join("shop.lobster")).unwrap();
    let server = Server::start_within(dir, db, None, limits).await;
    server.set_roles(json!([{ "name": "own", "rule": "read items" }]));
    let path = server.dir.join("shop.lobster");
    fs::remove_file(server.dir.join("shop.lobster.users")).unwrap();
    let (_, password) = setup(&path, "ada").unwrap();
    let first = Person {
        name: "ada".into(),
        is_person: true,
        role: "admin",
        knowledge: "none",
        publish: false,
        days: None,
        keys: Vec::new(),
        invitation: Some((0, None)),
    };
    let model = Model { users: vec![first], passwords: 1, ..Model::default() };
    let mut both = Both {
        server,
        model,
        keys: Vec::new(),
        passwords: vec![password],
        refused: BTreeMap::new(),
    };
    assert_eq!(both.join(0, "a").await, 200);
    for step in 0..STEPS {
        // Most of the time, somebody whose key works.
        let live: Vec<_> =
            (0..both.keys.len()).filter(|key| both.model.owner(*key).is_some()).collect();
        let admins = live.iter().copied().filter(|key| {
            both.model.owner(*key).is_some_and(|user| user.is_person && user.role == "admin")
        });
        let admins: Vec<_> = admins.collect();
        let actor = match random.below(60) {
            0 => random.below(both.keys.len()),
            1..=12 if !live.is_empty() => random.one(&live),
            _ if !admins.is_empty() => random.one(&admins),
            // Nobody has a computer now, so the last admin joins again.
            _ => {
                let open = both.model.users.iter().find_map(|user| match user.invitation {
                    Some((number, None)) if user.role == "admin" => Some(number),
                    _ => None,
                });
                let status = both.join(open.expect("somebody can always come back"), "c").await;
                assert_eq!(status, 200);
                continue;
            }
        };
        let (what, status) = match random.below(10) {
            0..=5 => {
                let order = order(&mut random);
                let signs = !random.is(8);
                let status = both.order(&order, actor, signs).await;
                (order["op"].as_str().unwrap().to_owned(), status)
            }
            6..=8 => {
                // Often one of the newest one-time passwords, which nobody used yet.
                let number = both.passwords.len() - 1 - random.below(both.passwords.len().min(4));
                ("join".into(), both.join(number, random.one(&["a", "b"])).await)
            }
            _ => ("renew".into(), both.renew(actor).await),
        };
        *counts.entry(format!("{what} {status}")).or_default() += 1;
        both.compare(step);
    }
    // The steps are worth something only when each kind really happened.
    for kind in ["add", "change", "token", "invite", "forget", "remove"] {
        for status in [200, 400, 403] {
            assert!(
                counts.contains_key(&format!("{kind} {status}")),
                "{kind} {status}: {counts:?}"
            );
        }
    }
    for why in [Why::EndlessApp, Why::LastAdmin, Why::OldName] {
        let times = both.refused.get(&why).copied().unwrap_or_default();
        assert!(times >= 5, "{why:?}: {times}");
    }
    for kind in ["join 200", "join 400", "join 401", "join 409", "renew 200", "renew 403"] {
        assert!(counts.contains_key(kind), "{kind}: {counts:?}");
    }
    both.server.stop().await;
}
