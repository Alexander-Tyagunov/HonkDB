//! People: the first admin, the one-time passwords and the computers.

use super::*;
use crate::ring::keys::Keys;
use crate::users::orders::{Order, list};
use crate::users::people::*;

fn join_as(db: &Path, password: &str, name: Option<&str>, computer: &str) -> (Keys, Joined) {
    let keys = Keys::new().unwrap();
    let joined = join(db, &keys.joining(password, name, computer).unwrap()).unwrap();
    (keys, joined)
}

fn name(joined: &Joined) -> &str {
    let Joined::Yes { user, .. } = joined else { panic!("{joined:?}") };
    &user.name
}

#[test]
fn the_first_admin_selects_a_name_and_has_no_end() {
    let (_dir, db) = file();
    let (first, old) = setup(&db, FIRST).unwrap();
    assert_eq!(first, "honk");
    // The password got lost, so the owner makes a new one.
    let (first, password) = setup(&db, "other").unwrap();
    assert_eq!(first, "honk", "it is the same person");
    assert_eq!(join_as(&db, &old, None, "laptop").1, Joined::Unknown);
    assert!(!fs::read_to_string(path(&db)).unwrap().contains(&password));
    // A person writes it in another way.
    let typed = format!(" {} ", password.to_uppercase().replace('-', " ").replace('0', "O"));
    let (keys, joined) = join_as(&db, &typed, Some("anna"), "laptop");
    assert_eq!(name(&joined), "anna");
    let user = Users::of(&db).find(&keys.token).unwrap().unwrap();
    assert_eq!((user.name.as_str(), user.role, user.last_day), ("anna", Role::Admin, None));
    // Records can have the old name, so nobody gets it without a question.
    let error = add_app(&db, "Honk", Role::Read, None, None).unwrap_err().to_string();
    assert!(error.contains("there was a user 'Honk'"), "{error}");
    let error = setup(&db, "bo").unwrap_err().to_string();
    assert!(error.contains("'anna' is an admin already"), "{error}");
    // Only the first one can select a name.
    let password = invite(&db, "anna", false).unwrap();
    let (_, joined) = join_as(&db, &password, Some("bo"), "phone");
    assert!(matches!(joined, Joined::Refused(_)));
    assert_eq!(name(&join_as(&db, &password, None, "phone").1), "anna", "it still works");
}

#[test]
fn a_mistake_in_a_request_to_join_uses_nothing_up() {
    let (_dir, db) = file();
    let app = add_app(&db, "app", Role::Read, None, None).unwrap();
    remove(&db, "app").unwrap();
    let other = add_app(&db, "other", Role::Read, None, None).unwrap();
    let (_, password) = setup(&db, FIRST).unwrap();
    let keys = Keys::new().unwrap();
    let good = keys.joining(&password, None, "laptop").unwrap();
    let with = |change: fn(&mut Joining, &str)| {
        let mut joining = good.clone();
        change(&mut joining, &hash(&other));
        joining
    };
    let wrong = [
        with(|joining, _| joining.confirm_key.clone_from(&joining.key_sha256)),
        with(|joining, _| joining.key_sha256 = "0".repeat(63)),
        with(|joining, _| joining.confirm_key = "A".repeat(64)),
        with(|joining, other| joining.key_sha256 = other.into()),
        with(|joining, other| joining.confirm_key = other.into()),
        with(|joining, _| joining.computer = "a\nb".into()),
        with(|joining, _| joining.name = Some("other".into())),
        // A role could give the records of the removed user.
        with(|joining, _| joining.name = Some("APP".into())),
    ];
    let before = fs::read(path(&db)).unwrap();
    for (i, wrong) in wrong.iter().enumerate() {
        assert!(matches!(join(&db, wrong).unwrap(), Joined::Refused(_)), "{i}");
        assert_eq!(fs::read(path(&db)).unwrap(), before);
    }
    assert!(Users::of(&db).find(&app).unwrap().is_none());
    assert!(matches!(join(&db, &good).unwrap(), Joined::Yes { is_new: true, .. }));
    assert!(matches!(join(&db, &good).unwrap(), Joined::Yes { is_new: false, .. }));
    // The same first key with another second one is another computer.
    let half = with(|joining, _| joining.confirm_key = "0".repeat(64));
    assert_eq!(join(&db, &half).unwrap(), Joined::Used);
}

#[test]
fn many_computers_at_one_time_use_a_password_one_time() {
    let (_dir, db) = file();
    let (_, password) = setup(&db, FIRST).unwrap();
    let joined: Vec<_> = std::thread::scope(|scope| {
        let one = |i: usize| {
            let (db, password) = (&db, &password);
            scope.spawn(move || join_as(db, password, None, &format!("c{i}")).1)
        };
        let all: Vec<_> = (0..8).map(one).collect();
        all.into_iter().map(|one| one.join().unwrap()).collect()
    });
    let count = |is: fn(&&Joined) -> bool| joined.iter().filter(is).count();
    assert_eq!(count(|one| matches!(one, Joined::Yes { is_new: true, .. })), 1);
    assert_eq!(count(|one| **one == Joined::Used), 7);
    assert_eq!(list(&db).unwrap()[0].computers.len(), 1);
}

#[test]
fn one_admin_stays_for_ever() {
    let (_dir, db) = file();
    // A database with only apps needs none.
    add_app(&db, "app", Role::Admin, None, Some(1)).unwrap();
    remove(&db, "app").unwrap();
    let (_, password) = setup(&db, FIRST).unwrap();
    let (keys, _) = join_as(&db, &password, None, "laptop");
    let change = |role: Option<&str>, days: Option<u16>| Order::Change {
        name: FIRST.into(),
        role: role.map(Into::into),
        knowledge: None,
        days,
        no_end: false,
        publish: None,
    };
    let orders = [
        Order::Remove { name: FIRST.into() },
        Order::Forget { name: FIRST.into(), computer: "laptop".into() },
        change(Some("write"), None),
        change(None, Some(5)),
    ];
    let refused = |order: &Order| {
        let error = order.run(&db).unwrap_err().to_string();
        assert!(error.contains("the last person who is an admin"), "{order:?}: {error}");
    };
    orders.iter().for_each(refused);
    // An admin with an end does not count.
    let rights = rights(Role::Admin, Knowledge::None);
    let new =
        |name, days| New { name, is_person: true, rights: rights.clone(), days, again: false };
    add(&db, new("bo", Some(30))).unwrap();
    orders.iter().for_each(refused);
    assert!(Users::of(&db).find(&keys.token).unwrap().is_some());
    // After a loss, the owner stops the computer and invites the person again.
    let password = invite(&db, FIRST, true).unwrap();
    assert!(Users::of(&db).find(&keys.token).unwrap().is_none());
    assert!(matches!(join_as(&db, &password, None, "new").1, Joined::Yes { .. }));
    add(&db, new("cleo", None)).unwrap();
    orders[0].run(&db).unwrap();
    assert_eq!(list(&db).unwrap().len(), 2);
}

#[test]
fn a_computer_that_nobody_uses_must_join_again() {
    let (_dir, db) = file();
    let (_, password) = setup(&db, FIRST).unwrap();
    let (keys, _) = join_as(&db, &password, None, "laptop");
    let app = add_app(&db, "app", Role::Read, None, None).unwrap();
    let users = Users::of(&db);
    let used = |days: i32| {
        change(&db, |file| {
            file.users.iter_mut().for_each(|user| user.keys[0].used = today() - days);
            Ok(())
        })
        .unwrap();
        users.find(&keys.token).unwrap().is_some()
    };
    assert!(used(COMPUTER_DAYS));
    assert!(!used(COMPUTER_DAYS + 1));
    assert!(list(&db).unwrap()[0].computers[0].has_ended);
    assert!(users.find(&app).unwrap().is_some(), "an app has its own last day");
}

#[test]
fn a_file_that_mixes_people_and_apps_refuses_all() {
    let (_dir, db) = file();
    let secret = add_app(&db, "app", Role::Read, None, None).unwrap();
    let (_, password) = setup(&db, FIRST).unwrap();
    join_as(&db, &password, None, "laptop");
    let good: serde_json::Value = serde_json::from_slice(&fs::read(path(&db)).unwrap()).unwrap();
    let changes: [fn(&mut serde_json::Value); 4] = [
        |file| file["users"][0]["person"] = true.into(),
        |file| file["users"][1]["person"] = false.into(),
        |file| file["users"][0]["invitation"] = file["users"][1]["invitation"].clone(),
        |file| {
            file["users"][0]["keys"][0]["computer"] =
                file["users"][1]["keys"][0]["computer"].clone();
        },
    ];
    for change in changes {
        let mut file = good.clone();
        change(&mut file);
        fs::write(path(&db), file.to_string()).unwrap();
        assert!(Users::of(&db).find(&secret).is_err());
    }
}
