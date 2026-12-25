//! Clients of a memory, for its tests.

#![allow(dead_code, reason = "not all test files use all of it")]

use lobster_core::{
    Access, Database, Error, ErrorCode, Field, NewNote, Recall, Recalled, Result, Role, SavedNote,
    Type,
};

use crate::common::TestDb;

/// A client: its name, its role in the database, and if it is the owner.
#[derive(Clone, Copy)]
pub struct Client(pub &'static str, pub Option<&'static str>, pub bool);

pub const OWNER: Client = Client("alex", None, true);
pub const AGENT: Client = Client("agent", None, false);
pub const SHOP: Client = Client("shop", Some("sales"), false);
pub const SHOP2: Client = Client("shop2", Some("sales"), false);
pub const GUEST: Client = Client("guest", Some("guest"), false);

impl Client {
    pub fn access(self) -> Option<Access> {
        self.1.map(|role| Access { role: role.into(), user: self.0.into() })
    }

    pub fn change<T: Send + 'static>(
        self,
        db: &Database,
        mut change: impl FnMut(&mut lobster_core::Writer<'_>) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        db.change(move |writer| {
            writer.sign(self.0, None);
            if let Some(access) = self.access() {
                writer.limit_to(&access)?;
            }
            if !self.2 {
                writer.keep_roles();
            }
            change(writer)
        })
    }

    pub fn remember(self, db: &Database, note: NewNote) -> Result<SavedNote> {
        self.change(db, move |writer| writer.remember(&note, self.2))
    }

    pub fn forget(self, db: &Database, id: u64) -> Result<()> {
        self.change(db, move |writer| writer.forget(id, None, self.2))
    }

    #[allow(clippy::needless_pass_by_value, reason = "it makes the calls short")]
    pub fn recall(self, db: &Database, wanted: Recall) -> Recalled {
        db.read_as(self.access().as_ref()).unwrap().recall(&wanted).unwrap()
    }

    pub fn topics(self, db: &Database, wanted: Recall) -> Vec<String> {
        self.recall(db, wanted).notes.into_iter().map(|note| note.topic).collect()
    }
}

pub fn code<T: std::fmt::Debug>(result: Result<T>) -> ErrorCode {
    match result.unwrap_err() {
        Error::Input(input) => input.code,
        other => panic!("{other}"),
    }
}

pub fn note(topic: &str, text: &str) -> NewNote {
    NewNote { topic: topic.into(), text: text.into(), ..NewNote::default() }
}

pub fn about(collection: &str, topic: &str, text: &str) -> NewNote {
    NewNote { about: Some(collection.into()), ..note(topic, text) }
}

pub fn ask(text: &str) -> Recall {
    Recall { text: Some(text.into()), ..Recall::default() }
}

pub fn everything() -> Recall {
    Recall { limit: Some(50), from_others: true, ..Recall::default() }
}

/// Two collections, a memory, and two roles that see only `orders`.
pub fn shop(name: &str) -> TestDb {
    let test = TestDb::new(name);
    let mut writer = test.db.write().unwrap();
    for name in ["orders", "salaries"] {
        writer.create_collection(name, vec![Field::new("total", Type::Decimal)]).unwrap();
    }
    writer.create_memory(None).unwrap();
    let role = |name: &str, rule: &str| Role { name: name.into(), rule: rule.into() };
    let roles = vec![
        role("sales", "read orders; write memories"),
        role("guest", "read orders, memories"),
        role("blind", "read orders"),
    ];
    writer.set_roles(roles).unwrap();
    writer.commit().unwrap();
    test.db
        .change(|writer| writer.set_history(Some(lobster_core::History { days: None })))
        .unwrap();
    test
}
