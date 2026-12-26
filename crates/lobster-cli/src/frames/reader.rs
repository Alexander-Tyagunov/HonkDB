//! The only way from the frames to the database server.
//!
//! A role can get a right to write between two checks of its token. So this module has no function
//! that sends a write: [`Read`] names the three requests that exist, and no other file of the frames
//! uses [`Upstream`].

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Result, anyhow, bail, ensure};
use hyper::StatusCode;
use lobster_core::{Date, QueryResult, Zone};
use lobster_plot::MAX_ROWS;
use serde::Deserialize;
use serde::de::{DeserializeOwned, IgnoredAny};
use serde_json::Value as Json;

use super::clock::{Clock, Moment};
use super::kept::Formulas;
use super::trouble::{Costly, Trouble, is_silence};
use crate::names;
use crate::web::builds::{Place, Reading};
use crate::web::files::Schema;
use crate::web::identity::Server;
use crate::web::memory::{Full, Room};
use crate::web::plot_data::{self, Ask, Rows};
use crate::web::route::Reply;
use crate::web::secret::ServerToken;
use crate::web::upstream::{Answer, Call, Slow, Upstream};

/// The requests of the frames.
#[derive(Clone, Copy)]
enum Read {
    Info,
    Schema,
    Query,
}

impl Read {
    fn call(self) -> Call {
        match self {
            Self::Info => Call::Info,
            Self::Schema => Call::Schema,
            Self::Query => Call::Query,
        }
    }
}

/// What the token of a frame can do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rights {
    pub database_role: String,
    /// In UTC, as days after 1970-01-01.
    pub last_day: i32,
}

/// What the server told about a token.
pub struct Told {
    pub rights: Rights,
    pub schema: Schema,
    /// The computed fields of each collection.
    pub formulas: HashMap<String, Formulas>,
    /// It changes with the collections, the fields and the rules of the role, and with each start of
    /// the server. It comes from the content, so it is the old one again when a change is undone.
    pub version: String,
    /// The role reads only some records of a collection.
    pub is_filtered: bool,
}

type MayGo = Box<dyn Fn() -> bool + Send + Sync>;

/// Reads the database with the token of one frame.
pub struct Reader {
    to: Upstream,
    token: ServerToken,
    reading: Reading,
    may_go: MayGo,
    clock: Arc<Clock>,
}

impl Reader {
    /// `may_go` runs directly before each request. When it returns `false`, nothing goes out.
    pub fn new(
        socket: &Path,
        token: ServerToken,
        reading: Reading,
        may_go: MayGo,
        clock: Arc<Clock>,
    ) -> Result<Self> {
        let to = Upstream::new(Server::socket(socket.to_owned())?);
        Ok(Self { to, token, reading, may_go, clock })
    }

    pub fn now(&self) -> Moment {
        self.clock.now()
    }

    async fn send(&self, room: Room<'_>, read: Read, body: &[u8]) -> Result<Answer, Trouble> {
        let sent = self.to.send(read.call(), &self.token, body, room, &*self.may_go).await;
        let answer = match sent {
            Ok(Some(answer)) => answer,
            Ok(None) => return Err(Trouble::Refused(anyhow!("the frame changed or stopped"))),
            // The server did its work, or it is still at it.
            Err(error) if error.is::<Full>() || error.is::<Slow>() => {
                return Err(Trouble::Later(Costly(error.to_string()).into()));
            }
            Err(error) if is_silence(&error) => return Err(Trouble::Later(error)),
            Err(error) => return Err(Trouble::Refused(error)),
        };
        if answer.status == StatusCode::OK {
            Ok(answer)
        } else {
            Err(Trouble::of_answer(answer.status, &answer.body))
        }
    }

    /// Asks the server what the token can do. It is an error when the token can write, or when the
    /// answer does not say clearly that it cannot.
    pub async fn rights(&self) -> Result<Told, Trouble> {
        let room = self.reading.memory.room(0);
        let info = self.send(room, Read::Info, b"").await?;
        let schema = self.send(room, Read::Schema, b"").await?;
        // Both answers keep their memory until they are open.
        let work = move || rights(&info.body, &schema.body).map_err(Trouble::Refused);
        let told = tokio::task::spawn_blocking(work).await;
        told.map_err(|_| Trouble::Later(anyhow!("the work on an answer stopped")))?
    }

    /// Gives the place of the rows back, see [`Reading::pause`].
    pub fn pause(&self) {
        self.reading.pause();
    }

    /// The place of the rows, for the work on them.
    pub async fn place(&self) -> Result<Place, Trouble> {
        self.reading.place().await.map_err(busy)
    }

    /// Runs a query. An answer that is cut off has `truncated` in its numbers.
    pub async fn rows(&self, query: &str, zone: Zone, most: usize) -> Result<QueryResult, Trouble> {
        let body = plot_data::body(query, most);
        self.reading.pause();
        let answer = self.send(self.reading.room(), Read::Query, body.as_bytes()).await?;
        let Answer { body, held, .. } = answer;
        let work = move || {
            let rows = serde_json::from_slice::<Rows>(&body).map_err(anyhow::Error::from);
            rows.and_then(|rows| rows.result(zone)).map_err(Trouble::Refused)
        };
        self.reading.open(held, work).await.map_err(busy)?
    }
}

/// The error of [`Reading`] is an answer of the web app.
fn busy(_: Reply) -> Trouble {
    Trouble::Later(anyhow!("this program is busy"))
}

impl Ask for Reader {
    type Error = Trouble;

    async fn ask(&self, query: &str, zone: Zone) -> Result<QueryResult, Trouble> {
        self.rows(query, zone, MAX_ROWS).await
    }

    async fn work<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, Trouble> {
        self.reading.lend(work).await.map_err(busy)
    }
}

/// `/v1/info`. A name that this program does not know could be a new right, so it is an error.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code, reason = "each part must be there, also when nothing reads it")]
struct Info {
    name: String,
    version: String,
    /// The commit of the source of the server. It gives no right.
    commit: IgnoredAny,
    api: String,
    instance: IgnoredAny,
    token: Token,
    idempotency: IgnoredAny,
    request_check: IgnoredAny,
    load_create: IgnoredAny,
    load_refs: IgnoredAny,
    /// It tells which changes of the structure the server knows, and gives no right. An older server
    /// does not have it, and a later one can have more texts. Another form is an error.
    #[serde(default)]
    schema_changes: Vec<String>,
    /// The server knows the operations for notes. It gives no right.
    #[serde(default)]
    memory: bool,
    limits: IgnoredAny,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code, reason = "each part must be there, also when nothing reads it")]
struct Token {
    name: String,
    role: String,
    database_role: Json,
    can: Json,
    last_day: Json,
}

/// `/v1/schema` with the same rule.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code, reason = "each part must be there, also when nothing reads it")]
struct Structure {
    version: String,
    zone: String,
    caller: Caller,
    collections: Vec<Part>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Caller {
    name: String,
    role: String,
    database_role: Json,
    /// The token can save and remove notes. `collections` does not show this for a role.
    #[serde(default)]
    can_remember: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code, reason = "each part must be there, also when nothing reads it")]
struct Part {
    name: String,
    access: String,
    /// The notes of people and agents.
    #[serde(default)]
    memory: bool,
    is_filtered: bool,
    count: IgnoredAny,
    fields: Vec<Field>,
    computed: Vec<Computed>,
    checks: IgnoredAny,
    unique_together: IgnoredAny,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code, reason = "each part must be there, also when nothing reads it")]
struct Field {
    name: String,
    #[serde(rename = "type")]
    ty: String,
    indexed: bool,
    required: bool,
    unique: bool,
    #[serde(default)]
    choices: IgnoredAny,
    #[serde(default)]
    default: IgnoredAny,
    #[serde(default)]
    default_expression: IgnoredAny,
    #[serde(default)]
    auto: IgnoredAny,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code, reason = "each part must be there, also when nothing reads it")]
struct Computed {
    name: String,
    #[serde(rename = "type")]
    ty: String,
    expression: String,
}

/// Reads an answer in which each part must be known.
fn read_known<T: DeserializeOwned>(answer: &[u8]) -> Result<T> {
    serde_json::from_slice(answer).map_err(|error| {
        let text = error.to_string();
        // The rest of the text is a list of all known parts.
        let Some(part) = text.strip_prefix("unknown field ") else { return error.into() };
        let part = part.split(',').next().unwrap_or_default();
        anyhow!(
            "update the program for frames, lobster frames, and start it again. The data has no \
             fault: the database server tells the new part {part}, which this program does not know. \
             It could be a right to write, so the frame shows nothing"
        )
    })
}

/// Decides from two answers of the server if the token can only read.
///
/// `/v1/schema` has each collection that the role can write, with `write` as its access. A client
/// with a role of the database cannot change the structure, the triggers or the roles. The server
/// tells this only in its known version, so another version is an error too.
fn rights(info: &[u8], schema: &[u8]) -> Result<Told> {
    names::check(info)?;
    names::check(schema)?;
    let Info { name, version, api, token, .. } = read_known(info)?;
    ensure!(name == "lobsterdb" && api == "1", "this is not a server of LobsterDB");
    ensure!(
        version == env!("CARGO_PKG_VERSION"),
        "the server has the version {version}, and this program {}. Use the same version for both",
        env!("CARGO_PKG_VERSION")
    );
    ensure!(token.can.is_null(), "the token has rights that this program does not know");
    // A token with a role of the database has the role `write`, and the other role limits it.
    ensure!(
        ["read", "write"].contains(&token.role.as_str()),
        "a frame cannot use a token with the role {}",
        token.role
    );
    let Some(role) = token.database_role.as_str() else {
        bail!(
            "the token has no role of the database. Make one that can only read what the frame shows"
        );
    };
    let Some(last_day) = token.last_day.as_str() else {
        bail!("the token has no last day. Make one that ends");
    };
    let last_day: Date =
        last_day.parse().map_err(|()| anyhow!("the token has an unknown last day"))?;

    let Structure { version, caller, collections, .. } = read_known(schema)?;
    ensure!(
        caller.name == token.name
            && caller.role == token.role
            && caller.database_role == token.database_role,
        "the server gave two different answers about the token"
    );
    if let Some(part) = collections.iter().find(|part| part.access != "read") {
        bail!(
            "the role {role} can write to {}. A frame needs a role that can only read",
            part.name
        );
    }
    ensure!(
        !caller.can_remember,
        "the role {role} can save notes. A frame needs a role that can only read"
    );
    // The access of the notes is always `read`, also for a token that can write them.
    if let Some(part) = collections.iter().find(|part| part.memory) {
        bail!(
            "the role {role} can use the notes in {}. A frame needs a role without them",
            part.name
        );
    }
    let rights = Rights { database_role: role.to_owned(), last_day: last_day.days() };
    let is_filtered = collections.iter().any(|part| part.is_filtered);
    let formulas = collections.into_iter().map(|part| {
        let own = part.computed.into_iter().map(|field| (field.name, field.expression));
        (part.name, own.collect())
    });
    let formulas = formulas.collect();
    // The checks above read all fields. A frame that does not use a field needs only its place there.
    let schema = serde_json::from_slice::<Schema>(schema)?.without_unknown_types();
    Ok(Told { rights, schema, formulas, version, is_filtered })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use serde_json::json;

    use super::*;

    fn info() -> Json {
        json!({
            "name": "lobsterdb", "version": env!("CARGO_PKG_VERSION"), "commit": "", "api": "1",
            "instance": "a",
            "token": {
                "name": "shop", "role": "write", "database_role": "sales", "can": null,
                "last_day": "2999-01-02",
            },
            "idempotency": { "seconds": 86400 }, "request_check": true, "load_create": true,
            "load_refs": true, "limits": {},
        })
    }

    fn schema() -> Json {
        json!({
            "version": "1", "zone": "UTC",
            "caller": { "name": "shop", "role": "write", "database_role": "sales" },
            "collections": [{
                "name": "orders", "access": "read", "is_filtered": false, "count": 3,
                "fields": [{
                    "name": "total", "type": "decimal", "indexed": false, "required": false,
                    "unique": false,
                }],
                "computed": [], "checks": [], "unique_together": [],
            }],
        })
    }

    fn ask(info: &Json, schema: &Json) -> Result<Told> {
        rights(info.to_string().as_bytes(), schema.to_string().as_bytes())
    }

    #[test]
    fn only_a_clear_answer_shows_a_token_that_can_only_read() {
        let Told { rights, version, is_filtered, .. } = ask(&info(), &schema()).unwrap();
        assert_eq!(rights.database_role, "sales");
        assert_eq!(rights.last_day, "2999-01-02".parse::<Date>().unwrap().days());
        assert_eq!((version.as_str(), is_filtered), ("1", false));
        let mut filtered = schema();
        filtered["collections"][0]["is_filtered"] = true.into();
        assert!(ask(&info(), &filtered).unwrap().is_filtered);

        type Change = fn(&mut Json, &mut Json);
        let changes: [(&str, Change); 16] = [
            ("admin", |info, _| info["token"]["role"] = "admin".into()),
            ("a new role", |info, _| info["token"]["role"] = "owner".into()),
            ("no role of the database", |info, _| info["token"]["database_role"] = Json::Null),
            ("no last day", |info, _| info["token"]["last_day"] = Json::Null),
            ("a list of rights", |info, _| info["token"]["can"] = json!(["purge"])),
            ("a new right", |info, _| info["token"]["uploads"] = true.into()),
            ("a new part", |info, _| info["rights"] = json!([])),
            ("another version", |info, _| info["version"] = "99.0.0".into()),
            ("another name", |info, _| info["name"] = "other".into()),
            ("another role", |_, schema| schema["caller"]["database_role"] = "all".into()),
            ("write", |_, schema| schema["collections"][0]["access"] = "write".into()),
            ("a new access", |_, schema| schema["collections"][0]["access"] = "append".into()),
            ("no access", |_, schema| {
                schema["collections"][0].as_object_mut().unwrap().remove("access");
            }),
            ("a right on a field", |_, schema| {
                schema["collections"][0]["fields"][0]["access"] = "write".into();
            }),
            ("a right on a table", |_, schema| schema["collections"][0]["can"] = json!(["files"])),
            ("the history of the owner", |_, schema| schema["history"] = Json::Null),
        ];
        for (name, change) in changes {
            let (mut info, mut schema) = (info(), schema());
            change(&mut info, &mut schema);
            assert!(ask(&info, &schema).is_err(), "{name}");
        }
    }

    #[test]
    fn a_new_field_and_a_new_kind_of_change_do_not_end_a_frame() {
        let (mut info, mut schema) = (info(), schema());
        info["schema_changes"] = json!(["add_fields"]);
        let mut late = schema["collections"][0]["fields"][0].clone();
        (late["name"], late["type"]) = ("late".into(), "a type of tomorrow".into());
        schema["collections"][0]["fields"].as_array_mut().unwrap().push(late.clone());
        let computed = json!({ "name": "c", "type": "a type of tomorrow", "expression": "late" });
        schema["collections"][0]["computed"] = json!([computed]);
        let told = ask(&info, &schema).unwrap().schema;
        assert_eq!(told.collections[0].fields.len(), 1);
        assert!(told.collections[0].computed.is_empty() && told.catalog().is_ok());
        // A frame that uses the computed field still finds its text.
        assert_eq!(ask(&info, &schema).unwrap().formulas["orders"]["c"], "late");

        // A field of this type that says more than this program knows is still an error.
        late["writable_by_roles"] = json!(["sales"]);
        schema["collections"][0]["fields"][1] = late;
        let error = ask(&info, &schema).err().unwrap().to_string();
        assert!(
            error.contains("update the program") && error.contains("writable_by_roles"),
            "{error}"
        );
        info["new_part"] = true.into();
        let error = ask(&info, &schema).err().unwrap().to_string();
        assert!(error.contains("update the program") && error.contains("new_part"), "{error}");
    }

    #[test]
    fn the_kinds_of_changes_are_a_list_of_texts() {
        // An older server does not tell them.
        assert!(info().get("schema_changes").is_none() && ask(&info(), &schema()).is_ok());
        let ask_with = |changes: Json| {
            let mut info = info();
            info["schema_changes"] = changes;
            ask(&info, &schema())
        };
        for changes in [json!([]), json!(["add_fields"]), json!(["add_fields", "rename_field"])] {
            assert!(ask_with(changes.clone()).is_ok(), "{changes}");
        }
        let others =
            [Json::Null, json!(true), json!("add_fields"), json!({ "can": [] }), json!([["a"]])];
        for changes in others {
            assert!(ask_with(changes.clone()).is_err(), "{changes}");
        }
    }

    #[test]
    fn a_role_that_can_use_the_notes_is_not_for_a_frame() {
        let mut info = info();
        info["memory"] = true.into();
        assert!(ask(&info, &schema()).is_ok());
        let mut shown = schema();
        shown["collections"][0]["memory"] = true.into();
        let mut can_save = schema();
        can_save["caller"]["can_remember"] = true.into();
        for (schema, text) in [(shown, "a role without them"), (can_save, "can save notes")] {
            let error = ask(&info, &schema).err().unwrap().to_string();
            assert!(error.contains(text), "{error}");
        }
    }

    #[test]
    fn a_missing_part_and_a_cut_answer_are_errors() {
        for name in ["name", "role", "database_role", "can", "last_day"] {
            let mut info = info();
            info["token"].as_object_mut().unwrap().remove(name);
            assert!(ask(&info, &schema()).is_err(), "{name}");
        }
        let (info, schema) = (info().to_string(), schema().to_string());
        for end in 0..info.len() {
            assert!(rights(&info.as_bytes()[..end], schema.as_bytes()).is_err());
        }
        for end in 0..schema.len() {
            assert!(rights(info.as_bytes(), &schema.as_bytes()[..end]).is_err());
        }
        // The second value could hide the first one.
        let doubled = schema.replace("\"access\":", "\"access\":\"write\",\"access\":");
        assert!(rights(info.as_bytes(), doubled.as_bytes()).is_err());
    }
}
