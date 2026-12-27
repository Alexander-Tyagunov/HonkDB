//! `/v1/views`: the live views of the database, for people who see all of its records.
//!
//! The pages themselves never go through this server, see [`crate::views`].

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use lobster_core::Database;
use lobster_views::{
    Draft, Event, Id, Listing, Maker, Options, Publish, Running, Shelf, Views, origin,
};
use serde::Deserialize;
use serde_json::json;

use super::api::App;
use super::errors::{Code, parse};
use super::limits::Kind;
use super::request::Ready;
use super::route::{Reply, Step};
use crate::log;
use crate::mcp::Client;
use crate::token::{Role, Tokens};

/// The usual address of `lobster views serve`.
const LOCAL: &str = "http://127.0.0.1:7720";

/// Where the finished pages go.
#[derive(clap::Args)]
#[group(id = "live_views")]
pub struct Args {
    /// Make the pages of live views, and put them into this folder for lobster views serve. An admin
    /// token publishes them, or a token from lobster token publish
    #[arg(long = "views", value_name = "DIR")]
    pub(super) folder: Option<PathBuf>,
    /// The address where readers find the live views, for example <https://views.example.com>. The apps
    /// show the links with it
    #[arg(long = "views-address", value_name = "ADDRESS", requires = "folder", value_parser = address)]
    pub(super) address: Option<String>,
}

fn address(text: &str) -> Result<String, String> {
    origin(text).map_err(|error| error.to_string())
}

/// The live views of a server that makes them.
pub struct Board {
    maker: Arc<Maker>,
    address: Option<String>,
    /// The command for the port of the owner at this computer, in `lobster panel`. All clients are this
    /// owner.
    command: Option<String>,
    _running: Running,
}

impl Board {
    /// The views of `lobster serve`. A problem here must not stop the database, so it is only in the
    /// log.
    pub fn open(args: Args, db: &Database, path: &Path, memory: usize) -> Option<Self> {
        let Args { folder, address } = args;
        let shelf = Shelf::open(&folder?);
        let tokens = Tokens::of(path);
        let can_publish = move |name: &str| tokens.can_publish(name);
        let board = shelf.and_then(|shelf| Self::new(db, path, shelf, memory, can_publish));
        let board =
            board.inspect_err(|error| log::error(&format!("live views are off: {error:#}")));
        Some(Self { address, ..board.ok()? })
    }

    /// The views of `lobster panel`, with their pages in a private folder beside the database.
    pub fn of_owner(db: &Database, path: &Path, memory: usize) -> Option<Self> {
        let folder = lobster_views::folder(path);
        let shelf = Shelf::make(&folder);
        let board = shelf.and_then(|shelf| Self::new(db, path, shelf, memory, |_| Ok(true)));
        let board =
            board.inspect_err(|error| log::error(&format!("live views are off: {error:#}")));
        // A quote ends the text for the shell, and starts it again after a quote with a sign before it.
        let quoted = folder.display().to_string().replace('\'', r"'\''");
        let command = Some(format!("lobster views serve --from '{quoted}'"));
        Some(Self { address: Some(LOCAL.to_owned()), command, ..board.ok()? })
    }

    fn new(
        db: &Database,
        path: &Path,
        shelf: Shelf,
        memory: usize,
        can_publish: impl Fn(&str) -> Result<bool> + Send + Sync + 'static,
    ) -> Result<Self> {
        let log = |event: Event<'_>| match event {
            Event::Stopped(id) => tell("stopped, because its token cannot publish", id, None),
            // The reason can have a name of the database, so only the list has it.
            Event::Failed(id) => tell("has no numbers", id, None),
            Event::Problem(text) => log::error(text),
        };
        let options = Options { memory, can_publish: Box::new(can_publish), log: Box::new(log) };
        let maker = Arc::new(Maker::new(db.clone(), Views::of(path), shelf, options)?);
        let running = maker.start().context("cannot start the work on live views")?;
        Ok(Self { maker, address: None, command: None, _running: running })
    }
}

fn tell(what: &str, id: &Id, token: Option<&str>) {
    let id = id.to_string();
    log::line(&json!({ "event": "live view", "what": what, "view": id, "token": token }));
}

/// What a person does with the views.
#[derive(Deserialize)]
#[serde(tag = "act", rename_all = "snake_case")]
enum Act {
    /// Reads the numbers that would go out.
    Preview {
        draft: Draft,
    },
    Publish(Publish),
    Stop {
        id: Id,
    },
    Remove {
        id: Id,
    },
}

impl App {
    /// A client with a role of the database sees only some records, and a view has numbers of all.
    pub(super) async fn list_views(self: &Arc<Self>, client: &Client) -> Step<Reply> {
        refuse_role(client)?;
        let can_publish = self.can_publish(client);
        self.blocking((), move |app| {
            let Some(board) = &app.views else {
                return Ok(Reply::json(json!(Listing::default()).to_string()));
            };
            let views = board.maker.list().map_err(|error| {
                log::error(&format!("cannot read the live views: {error:#}"));
                Reply::error(Code::INTERNAL, "the server cannot read its live views, see its log")
            })?;
            let address = board.address.clone();
            let command = board.command.clone();
            let listing = Listing { is_on: true, can_publish, address, command, views };
            Ok(Reply::json(json!(listing).to_string()))
        })
        .await
    }

    pub(super) async fn change_views(self: Arc<Self>, ready: Ready) -> Step<Reply> {
        let Ready { body, held, user: Some(user), client: Some(client), .. } = ready else {
            return Err(Reply::crashed());
        };
        refuse_role(&client)?;
        if self.views.is_none() {
            let message = "this server makes no live views: start it with --views";
            return Err(Reply::error(Code::NO_VIEWS, message));
        }
        if !self.can_publish(&client) {
            let message = "this token cannot publish live views";
            let hint =
                "the owner can permit it at the computer of the server: lobster token publish";
            return Err(Reply::error(Code::FORBIDDEN, message).hint(hint));
        }
        let act: Act = parse(&body)?;
        let place = self.limits.take(&user, Kind::Queries, 1).await.ok_or_else(Reply::busy)?;
        let app = Arc::clone(&self);
        let work = move || {
            let _held = (held, place);
            let Some(board) = &app.views else { return Err(Reply::crashed()) };
            let answer = board.act(act, &client.author.name);
            let refused = |error| Reply::error(Code::INVALID_REQUEST, &format!("{error:#}"));
            answer.map(|answer| Reply::json(answer.to_string())).map_err(refused)
        };
        self.limits.pool.run(work).await.unwrap_or_else(|| Err(Reply::crashed()))
    }

    fn can_publish(&self, client: &Client) -> bool {
        let is_of_owner = self.views.as_ref().is_some_and(Board::is_of_owner);
        let is_permitted = client.token.as_ref().is_some_and(|token| token.can_publish());
        client.author.access.is_none() && (is_of_owner || is_permitted)
    }
}

impl Board {
    fn is_of_owner(&self) -> bool {
        self.command.is_some()
    }

    fn act(&self, act: Act, token: &str) -> Result<serde_json::Value> {
        let maker = &self.maker;
        let (what, id) = match act {
            Act::Preview { draft } => return Ok(json!(maker.preview(draft)?)),
            Act::Publish(publish) => {
                let by = (!self.is_of_owner()).then(|| token.to_owned());
                ("published", maker.publish(publish, by)?)
            }
            Act::Stop { id } => {
                maker.stop(&id)?;
                ("stopped", id)
            }
            Act::Remove { id } => {
                maker.remove(&id)?;
                ("removed", id)
            }
        };
        tell(what, &id, Some(token));
        Ok(json!({ "id": id }))
    }
}

fn refuse_role(client: &Client) -> Step<()> {
    if client.author.access.is_none() && client.role >= Role::Read {
        return Ok(());
    }
    let message = "a token with a role of the database cannot use live views, because they show \
                   numbers of all records";
    Err(Reply::error(Code::FORBIDDEN, message))
}
