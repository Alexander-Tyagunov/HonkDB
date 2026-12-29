//! `/v1/views`: the live views of the database, for people who see all of its records.
//!
//! The pages themselves never go through this server, see [`crate::views`].

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use honk_core::Database;
use honk_views::{Act, Event, Listing, Maker, Options, Running, Shelf, Views, origin};
use serde_json::json;

use super::api::App;
use super::errors::{Code, parse};
use super::limits::Kind;
use super::request::Ready;
use super::route::{Reply, Step};
use crate::log;
use crate::mcp::Client;
use crate::users::{Role, Users};

/// The usual address of `honk views serve`.
const LOCAL: &str = "http://127.0.0.1:7720";

/// Where the finished pages go.
#[derive(clap::Args)]
#[group(id = "live_views")]
pub struct Args {
    /// Make the pages of live views, and put them into this folder for honk views serve. An admin
    /// token publishes them, or a token from honk user publish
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
    /// The command for the port of the owner at this computer, in `honk web-view`. All clients are this
    /// owner.
    command: Option<String>,
    _running: Running,
}

impl Board {
    /// The views of `honk serve`. A problem here must not stop the database, so it is only in the
    /// log.
    pub fn open(args: Args, db: &Database, path: &Path, memory: usize) -> Option<Self> {
        let Args { folder, address } = args;
        let shelf = Shelf::open(&folder?);
        let users = Users::of(path);
        let can_publish = move |name: &str| users.can_publish(name);
        let board = shelf.and_then(|shelf| Self::new(db, path, shelf, memory, can_publish));
        let board =
            board.inspect_err(|error| log::error(&format!("live views are off: {error:#}")));
        Some(Self { address, ..board.ok()? })
    }

    /// The live views of `honk web-view`, with their pages in a private folder beside the database.
    pub fn of_owner(db: &Database, path: &Path, memory: usize) -> Option<Self> {
        let folder = honk_views::folder(path);
        let shelf = Shelf::make(&folder);
        let board = shelf.and_then(|shelf| Self::new(db, path, shelf, memory, |_| Ok(true)));
        let board =
            board.inspect_err(|error| log::error(&format!("live views are off: {error:#}")));
        // A quote ends the text for the shell, and starts it again after a quote with a sign before it.
        #[cfg(unix)]
        let quoted = format!("'{}'", folder.display().to_string().replace('\'', r"'\''"));
        #[cfg(windows)]
        let quoted = quoted_for_windows(&folder.display().to_string());
        let command = Some(format!("honk views serve --from {quoted}"));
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
            Event::Stopped(id) => {
                tell("stopped, because its token cannot publish", &json!(id), None);
            }
            // The reason can have a name of the database, so only the list has it.
            Event::Failed(id) => tell("has no numbers", &json!(id), None),
            Event::Problem(text) => log::error(text),
        };
        let options = Options { memory, can_publish: Box::new(can_publish), log: Box::new(log) };
        let maker = Arc::new(Maker::new(db.clone(), Views::of(path), shelf, options)?);
        let running = maker.start().context("cannot start the work on live views")?;
        Ok(Self { maker, address: None, command: None, _running: running })
    }
}

fn tell(what: &str, id: &serde_json::Value, token: Option<&str>) {
    log::line(&json!({ "event": "live view", "what": what, "view": id, "token": token }));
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
            let hint = "the owner can permit it at the computer of the server: honk user publish";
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
        client.author.sight.access.is_none() && (is_of_owner || is_permitted)
    }
}

impl Board {
    fn is_of_owner(&self) -> bool {
        self.command.is_some()
    }

    fn act(&self, act: Act, token: &str) -> Result<serde_json::Value> {
        let what = match &act {
            Act::Preview { .. } => None,
            Act::Publish(_) => Some("published"),
            Act::Stop { .. } => Some("stopped"),
            Act::Remove { .. } => Some("removed"),
        };
        let answer = self.maker.act(act, (!self.is_of_owner()).then(|| token.to_owned()))?;
        if let Some(what) = what {
            tell(what, &answer["id"], Some(token));
        }
        Ok(answer)
    }
}

/// A path for the shells of Windows. The old one knows only double quotes. In these, PowerShell runs `$(...)`,
/// and it ends a text also at the typographic quotes. No path has a normal double quote.
#[cfg(any(windows, test))]
fn quoted_for_windows(path: &str) -> String {
    let is_quote = |sign: char| matches!(sign, '\'' | '\u{2018}'..='\u{201b}');
    if !path.contains(|sign: char| matches!(sign, '$' | '`' | '\u{201c}'..='\u{201f}')) {
        return format!("\"{path}\"");
    }
    let inner = path.chars().flat_map(|sign| [sign].repeat(1 + usize::from(is_quote(sign))));
    format!("'{}'", inner.collect::<String>())
}

#[cfg(test)]
#[test]
fn a_folder_cannot_run_a_command_in_powershell() {
    assert_eq!(quoted_for_windows(r"C:\my data's"), r#""C:\my data's""#);
    assert_eq!(quoted_for_windows(r"C:\$(calc)'s"), r"'C:\$(calc)''s'");
    assert_eq!(
        quoted_for_windows("C:\\\u{201d};calc\u{2019}"),
        "'C:\\\u{201d};calc\u{2019}\u{2019}'"
    );
}

fn refuse_role(client: &Client) -> Step<()> {
    if client.author.sight.access.is_none() && client.role.permits(Role::Read) {
        return Ok(());
    }
    let message = "a token with a role of the database cannot use live views, because they show \
                   numbers of all records";
    Err(Reply::error(Code::FORBIDDEN, message))
}
