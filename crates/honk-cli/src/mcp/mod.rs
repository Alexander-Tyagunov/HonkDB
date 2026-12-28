//! The MCP server. An agent gets `describe` and `query`, and `write` only on request of the user.
//!
//! Each call checks the rights again: a client can call a tool that is not in its list. Each answer
//! has a limit, and shows characters that a person cannot see.

mod answer;
mod cite;
mod content;
pub mod docs;
mod memory;
mod picture;
mod quota;
mod split;
pub mod tools;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use honk_core::{Database, Error, Params, QueryOptions, Sight, Snapshot, Timestamp, Zone};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    JsonObject, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value as Json;
use tokio::io::{AsyncRead, AsyncWrite};

use self::answer::{MAX_ANSWER, short};
use self::cite::Cite;
use self::docs::WebAddress;
use self::picture::{Answer, Read, Source};
pub use self::quota::Quota;
use self::split::{Arguments, Sent, unpack};
pub use self::split::{Held, MAX_MESSAGE, MAX_REST, pack, split};

use crate::changes::{self, Author, Changes};
use crate::files::Place;
use crate::lines::{Stop, Unread};
use crate::pool::Pool;
use crate::serve::limits::{Meanings, Turn};
use crate::serve::pictures::Room;
use crate::serve::place::{Disk, full_disk, is_unknown};
use crate::users::{Role, Signed};
use crate::{describe, error_json, history, lines, log, values, visible};

const DEFAULT_ROWS: usize = 100;
/// More rows than this fill the context of an agent and help nobody.
const MAX_ROWS: usize = 1000;
/// The most characters of an error, which can repeat a part of the question.
const MAX_ERROR: usize = 1_000;
const MAX_MEMORY: usize = 256 << 20;
pub const TIMEOUT: Duration = Duration::from_secs(30);
/// The number of calls that run at the same time.
const MAX_CALLS: usize = 4;
/// The number of calls of one client that run or wait at the same time. Over HTTP, the places for
/// queries are a smaller limit.
pub const MAX_WAITING: usize = 32;
const CANCELLED: &str = "the client cancelled this call";
const UNKNOWN: &str = "the disk failed, so the outcome of this write is unknown. HonkDB stops \
                       now. Look at the data before you try again, but only after HonkDB was \
                       started again";
/// For all calls but a write. After a failed commit, they would read the data from before it.
const STOPPED: &str = "the disk failed, so HonkDB stops now. It has to be started again before \
                       anybody can read the data";

#[derive(Clone)]
pub struct Server {
    pub db: Database,
    /// For a client without a token, on the standard input.
    pub allow_writes: bool,
    pub sight: Sight,
    /// For the links in citations.
    pub web: Option<WebAddress>,
    /// For one query.
    pub max_memory: usize,
    /// For one change of the schema, an undo or a purge.
    pub schema_memory: u64,
    pub max_time: Duration,
    pub disk: Disk,
    pub pool: Pool,
    pub quota: Quota,
    /// For a client without a token. A clone is the same turn.
    pub schema_turn: Turn,
    /// The same for the vectors of new notes.
    pub meanings: Meanings,
    /// Only for the standard input. Over HTTP, a [`Room`] has the memory.
    pub unread: Unread,
    /// Set when the outcome of a commit is unknown. Over HTTP, the state of the server also ends it.
    pub stop: Stop,
}

/// The memory for the largest picture that a tool returns.
#[cfg(test)]
pub fn picture_memory() -> usize {
    picture::memory(picture::MAX_PICTURE)
}

/// The client of a request over HTTP.
#[derive(Clone)]
pub struct Client {
    pub author: Author,
    pub role: Role,
    pub token: Option<Arc<Signed>>,
    /// The query of this client stops soon after this is `true`.
    pub cancel: Arc<AtomicBool>,
    /// All requests of a token share it.
    pub schema_turn: Turn,
    pub meanings: Meanings,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct QueryArgs {
    query: String,
    max_rows: Option<usize>,
    zone: Option<String>,
    text_from: Option<usize>,
    #[serde(default)]
    params: JsonObject,
    #[serde(default)]
    cite: bool,
}

/// The values for the names in a query. A local time is in the zone of the query.
pub fn params(json: &JsonObject, zone: Option<Zone>, view: &Snapshot) -> honk_core::Result<Params> {
    if json.is_empty() {
        return Ok(Params::default());
    }
    let zone = zone.map_or_else(|| view.catalog().zone(), Ok)?;
    Ok(Params::from_json(json, zone)?)
}

/// Stops the query when nobody waits for its answer any more.
pub struct StopOnDrop(pub Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        // It is one independent value, so the order of other memory does not matter.
        self.0.store(true, Ordering::Relaxed);
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DescribeArgs {
    collection: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileArgs {
    collection: String,
    #[serde(with = "values::id")]
    id: u64,
    field: String,
    from: Option<usize>,
}

/// Serves the database on the standard input and output, see [`run_on`].
pub fn run(
    db: Database,
    path: PathBuf,
    allow_writes: bool,
    sight: Sight,
    web: Option<WebAddress>,
) -> Result<()> {
    run_on(db, path, allow_writes, sight, web, tokio::io::stdin(), tokio::io::stdout())
}

/// Serves the database until the client closes the connection, or until the outcome of a commit is
/// unknown.
pub fn run_on(
    db: Database,
    path: PathBuf,
    allow_writes: bool,
    sight: Sight,
    web: Option<WebAddress>,
    input: impl AsyncRead + Send + Unpin + 'static,
    output: impl AsyncWrite + Send + Unpin + 'static,
) -> Result<()> {
    // A wrong role must not wait for the first call.
    db.read_for(&sight)?;
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let stop = Stop::default();
    let result: Result<()> = runtime.block_on(async {
        let unread = Unread::default();
        let service = Server {
            db,
            allow_writes,
            sight,
            web,
            max_memory: MAX_MEMORY,
            schema_memory: changes::MAX_MEMORY,
            max_time: TIMEOUT,
            disk: Disk::new(path),
            pool: Pool::new(MAX_CALLS),
            quota: Quota::new(MAX_WAITING),
            schema_turn: Turn::default(),
            meanings: Meanings::default(),
            unread: unread.clone(),
            stop: stop.clone(),
        };
        let (input, output, writer) = lines::checked(input, output, unread, stop.clone());
        let service = service.serve((input, output)).await?;
        service.waiting().await?;
        writer.await?;
        Ok(())
    });
    if !stop.is_set() {
        return result;
    }
    // A thread still waits for the next line of the client. Do not wait for it.
    runtime.shutdown_background();
    log::flush();
    bail!(
        "the disk failed during a commit, so HonkDB stopped. Start it again before you look at \
         the data"
    )
}

impl Server {
    /// The client. Over HTTP, the token decides.
    fn client(&self, context: &RequestContext<RoleServer>) -> Result<Client, ErrorData> {
        if let Some(request) = context.extensions.get::<hyper::http::request::Parts>() {
            let client = request.extensions.get::<Client>().cloned();
            return client.ok_or_else(|| ErrorData::internal_error("a defect, see the log", None));
        }
        let role = if self.allow_writes { Role::Write } else { Role::Read };
        let sight = self.sight.clone();
        let name = sight.access.as_ref().map_or("agent", |access| &access.user).to_owned();
        // An agent never is the owner, so it cannot hide what it did.
        let cancel = Arc::<AtomicBool>::default();
        let author = Author {
            name,
            is_owner: false,
            can_set_rules: false,
            sight,
            stops: vec![Arc::clone(&cancel)],
            has_rights: None,
        };
        let (schema_turn, meanings) = (self.schema_turn.clone(), self.meanings.clone());
        Ok(Client { author, role, token: None, cancel, schema_turn, meanings })
    }

    /// The tools that the client can use, always in the same order.
    fn tools(&self, client: &Client) -> Vec<Tool> {
        let mut list = vec![tools::describe(), tools::query(), tools::read_file(), tools::docs()];
        let has_role = client.author.sight.access.is_some();
        let view = self.db.read_for(&client.author.sight).ok();
        let view = view.as_ref();
        let is_writer = client.role.permits(Role::Write);
        let can_remember = is_writer && view.is_some_and(Snapshot::can_remember);
        if can_remember || view.is_some_and(|view| view.memory().is_some()) {
            list.push(tools::recall());
        }
        if can_remember {
            list.extend([tools::remember(), tools::forget()]);
        }
        let can_write = is_writer && (!has_role || view.is_some_and(Snapshot::can_write));
        // Most databases have no website, so their agents do not read about it.
        if view.is_some_and(content::is_there) {
            list.push(content::read_tool());
            if can_write {
                list.push(content::edit_tool());
            }
        }
        if can_write {
            list.push(tools::write());
        }
        if is_writer && !has_role {
            list.push(tools::history());
        }
        list
    }

    /// A call has no memory for a picture yet, so it gets [`Answer::NeedsMemory`] for one.
    fn read_file(&self, args: JsonObject, sight: Sight) -> Result<Answer, Failure> {
        let FileArgs { collection, id, field, from } = parse(args)?;
        let place = Place { collection, id, field };
        Ok(Read { place, from: from.unwrap_or(0), sight }.answer(&self.db, 0)?)
    }

    fn call(&self, name: &str, sent: Sent, client: Client) -> Result<String, Failure> {
        let Sent { values: args, text } = sent;
        let sight = client.author.sight.clone();
        let view = || self.db.read_for(&sight);
        let turn = client.schema_turn;
        let is_owner = client.author.is_owner;
        let author = (client.role.permits(Role::Write)).then_some(client.author);
        match name {
            "describe" => {
                let args: DescribeArgs = parse(args)?;
                schema(&view()?, args.collection.as_deref(), is_owner)
            }
            "query" => {
                let mut args: QueryArgs = parse(args)?;
                let max_rows = args.max_rows.unwrap_or(DEFAULT_ROWS).min(MAX_ROWS);
                // The patterns of a role need time to build, and this time is a part of the limit.
                let start = Instant::now();
                // Before the data, so that a change in between counts as later.
                let at = Timestamp::now();
                let view = view()?;
                let zone =
                    args.zone.map(|name| Zone::find(&name)).transpose().map_err(Error::from)?;
                let values = params(&args.params, zone, &view)?;
                // The query can run for long, and it needs only the values.
                let sent = args.cite.then(|| std::mem::take(&mut args.params));
                drop(args.params);
                let can_read_history = author.is_some();
                let options = QueryOptions {
                    max_rows,
                    max_memory: self.max_memory,
                    timeout: Some(self.max_time),
                    started: Some(start),
                    can_read_history,
                    zone,
                    params: values,
                    cancel: Some(client.cancel),
                };
                let result = view.query(&args.query, &options)?;
                let from = args.text_from.unwrap_or(0);
                let Some(params) = sent else {
                    return answer::text(&result, from, None).map_err(Failure::tool);
                };
                let change = if can_read_history { view.last_change()? } else { None };
                let cite = Cite { web: self.web.as_ref(), query: &args.query, params, at, change };
                answer::text(&result, from, Some(&cite)).map_err(Failure::tool)
            }
            "docs" => {
                let request: docs::Request = parse(args)?;
                Ok(visible::json(
                    request.answer_for(self.web.as_ref()).map_err(Error::from)?.to_string(),
                ))
            }
            "recall" => memory::recall(&view()?, args),
            "content" => {
                let options = QueryOptions {
                    max_memory: self.max_memory,
                    timeout: Some(self.max_time),
                    cancel: Some(client.cancel),
                    ..QueryOptions::default()
                };
                content::read(&view()?, args, &options)
            }
            "remember" | "forget" => {
                let author = author.ok_or(Failure::UnknownTool)?;
                if name == "forget" {
                    let changes = memory::change(name, args)?;
                    return Ok(answer::saved(changes.save_as(&self.db, author, FORM)?));
                }
                if let Some(reason) = self.disk.refusal(&self.db, 0) {
                    return Err(Failure::tool(reason));
                }
                memory::remember(&self.db, &author, &args, &client.meanings)
            }
            "write" | "edit_content" => match author {
                Some(author) => {
                    let changes = parse::<Changes>(args)?.with_text(text);
                    let mut changes = changes.with_memory(self.schema_memory);
                    if let Some(name) = changes.not_for_agents() {
                        let why = format!("the operation {name} is not for agents: use the others");
                        return Err(Failure::tool(&why));
                    }
                    if !changes.only_remove()
                        && let Some(reason) = self.disk.refusal(&self.db, 0)
                    {
                        return Err(Failure::tool(reason));
                    }
                    let is_busy = "another change of the schema by this client runs: try again";
                    let _turn = match changes.needs_turn() {
                        true => Some(turn.wait().ok_or_else(|| Failure::tool(is_busy))?),
                        false => None,
                    };
                    memory::add_vectors(&mut changes, &self.db, &author, &client.meanings)?;
                    let saved = changes.save_as(&self.db, author, FORM);
                    Ok(answer::saved(saved.map_err(|error| self.failed_write(error))?))
                }
                None => Err(Failure::UnknownTool),
            },
            "history" if author.as_ref().is_some_and(|author| author.sight.access.is_none()) => {
                let request = parse::<history::Request>(args)?;
                Ok(visible::json(request.answer_as(&view()?, FORM, is_owner)?))
            }
            _ => Err(Failure::UnknownTool),
        }
    }

    /// The error of a write. Only the store knows if the write can be there after a new start.
    fn failed_write(&self, error: Error) -> Failure {
        match error {
            Error::Store(error) if is_unknown(&self.db) => {
                log::error(&error.to_string());
                // Before the client has the answer, so that no later call reads the data.
                self.stop.set();
                Failure::tool(UNKNOWN)
            }
            error => error.into(),
        }
    }
}

impl Server {
    /// Reads a file again after there is memory for a picture of this size. In between, the file and the
    /// rights can change, so nothing of the first look counts. `call` ends together with the work.
    async fn picture(
        &self,
        read: Read,
        size: u64,
        source: Source,
        call: impl Send + 'static,
        is_cancelled: Arc<AtomicBool>,
        cancelled: impl Future<Output = ()>,
    ) -> Option<Result<Answer, Failure>> {
        let entry = tokio::select! {
            biased;
            () = cancelled => return Some(Err(Failure::tool(CANCELLED))),
            entry = source.enter(size) => entry,
        };
        let Some((memory, place)) = entry else {
            let message = "too many pictures at the same time: try again when you have the others";
            return Some(Err(Failure::tool(message)));
        };
        let db = self.db.clone();
        let stopped = Arc::clone(&is_cancelled);
        // The work owns the memory, so it stays reserved also when nobody waits any more.
        let work = move || {
            let _held = (call, place);
            let result = if is_cancelled.load(Ordering::Relaxed) {
                Err(Failure::tool(CANCELLED))
            } else if !memory.has_client() {
                Err(Failure::tool("this token is not valid any more"))
            } else {
                read.answer(&db, size).map_err(Failure::from)
            };
            (result, memory)
        };
        let (result, memory) = self.pool.run(work).await?;
        match result {
            // The library throws this answer away, so it must not keep a place.
            Ok(Answer::Picture(_)) if stopped.load(Ordering::Relaxed) => {
                Some(Err(Failure::tool(CANCELLED)))
            }
            result => {
                if matches!(result, Ok(Answer::Picture(_))) {
                    memory.keep();
                }
                Some(result)
            }
        }
    }
}

/// How `write` and `history` show records. The other half is for the characters that get longer.
const FORM: values::Form = values::Form { max: MAX_ANSWER / 2, is_exact: true };

/// Returns the complete schema, or only the names when it is too long.
fn schema(view: &Snapshot, collection: Option<&str>, is_owner: bool) -> Result<String, Failure> {
    if let Some(name) = collection {
        let text = visible::json(describe::collection(view, name)?);
        return Ok(answer::within(text, "the rest of this collection is not shown"));
    }
    let text = visible::json(describe::text(view, is_owner)?);
    if text.len() <= MAX_ANSWER {
        return Ok(text);
    }
    let help = "The schema is long, so these are only the names. Call describe with a collection.";
    let names = visible::json(describe::names(view)?.join("\n"));
    Ok(answer::within(format!("{help}\n{names}\n"), "the other names are not shown"))
}

enum Failure {
    /// The agent can correct this, so it gets the text as a tool result.
    Tool(String),
    UnknownTool,
}

impl Failure {
    fn tool(message: &str) -> Self {
        let text = serde_json::json!({ "error": { "message": message } }).to_string();
        Self::Tool(visible::json(text))
    }
}

impl Failure {
    fn into_result(self) -> CallToolResult {
        let text = match self {
            Self::Tool(text) => text,
            Self::UnknownTool => String::new(),
        };
        CallToolResult::error(vec![ContentBlock::text(text)])
    }
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        match error {
            Error::Input(mut input) => {
                input.message = short(&input.message, MAX_ERROR);
                input.hint = input.hint.map(|hint| short(&hint, MAX_ERROR));
                Self::Tool(visible::json(error_json(&input)))
            }
            // The text can name files, which are for the owner and not for the client.
            other => {
                log::error(&other.to_string());
                Self::tool(
                    full_disk(&other).unwrap_or("the database cannot use its file, see the log"),
                )
            }
        }
    }
}

fn parse<T: DeserializeOwned>(args: JsonObject) -> Result<T, Failure> {
    serde_json::from_value(Json::Object(args))
        .map_err(|error| Failure::tool(&short(&format!("wrong arguments: {error}"), MAX_ERROR)))
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        let mut config = ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_instructions(tools::INSTRUCTIONS);
        config.server_info = Implementation::new("honk", env!("CARGO_PKG_VERSION"));
        config
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(self.tools(&self.client(&context)?)))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        mut context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let (server, client) = (self.clone(), self.client(&context)?);
        let call = match self.quota.start(&client.author.name) {
            Ok(call) => call,
            Err(reason) => return Ok(Failure::tool(&reason).into_result().into()),
        };
        let parts = context.extensions.get::<hyper::http::request::Parts>();
        let is_write = tools::is_write(&request.name);
        let held = parts.and_then(|parts| parts.extensions.get::<Held>()?.take());
        let sent = match parts {
            Some(parts) => parts.extensions.get::<Arguments>().and_then(Arguments::take),
            None => unpack(&mut context.meta),
        };
        let sent = sent.unwrap_or_else(|| Sent {
            values: request.arguments.unwrap_or_default(),
            ..Sent::default()
        });
        let source = match parts {
            Some(parts) => parts.extensions.get::<Room>().cloned().map(Source::Server),
            None => Some(Source::Local(self.unread.clone())),
        };
        let cancel = Arc::clone(&client.cancel);
        let stop = StopOnDrop(Arc::clone(&cancel));
        let cancelled = context.ct.clone().cancelled_owned();
        let is_cancelled = Arc::clone(&cancel);
        // A long query must not stop the protocol loop.
        let work = move || {
            // It counts until the work ends, also when the client does not wait for it.
            let result = if cancel.load(Ordering::Relaxed) {
                Err(Failure::tool(CANCELLED))
            } else if request.name == "read_file" {
                server.read_file(sent.values, client.author.sight)
            } else {
                server.call(&request.name, sent, client).map(Answer::Text)
            };
            // A picture has more work, so its call goes on. It waits for memory, so its place is free.
            drop(held);
            let has_more = matches!(result, Ok(Answer::NeedsMemory(..)));
            (result, has_more.then_some(call))
        };
        // A write can wait for a long one. On the threads for queries, it would stop the reads.
        let call = async {
            let (result, call) = match is_write {
                true => tokio::task::spawn_blocking(work).await.ok()?,
                false => self.pool.run(work).await?,
            };
            match (result, source) {
                (Ok(Answer::NeedsMemory(read, size)), Some(source)) => {
                    self.picture(read, size, source, call, is_cancelled, cancelled).await
                }
                (result, _) => Some(result),
            }
        };
        tokio::pin!(call);
        let result = tokio::select! {
            result = &mut call => result,
            () = context.ct.cancelled() => {
                drop(stop);
                call.await
            }
        };
        let result =
            result.ok_or_else(|| ErrorData::internal_error("a defect, see the log", None))?;
        if !is_write && self.stop.is_set() {
            return Ok(Failure::tool(STOPPED).into_result().into());
        }
        match result {
            Ok(Answer::Text(text)) => {
                Ok(CallToolResult::success(vec![ContentBlock::text(text)]).into())
            }
            Ok(Answer::Picture(picture)) => {
                Ok(CallToolResult::success(picture.into_blocks()).into())
            }
            // Another client replaced the file by a larger one after the first look.
            Ok(Answer::NeedsMemory(..)) => {
                Ok(Failure::tool("the file has changed: read it again").into_result().into())
            }
            // The error does not repeat the name, which can be any text.
            Err(Failure::UnknownTool) => {
                Err(ErrorData::invalid_params("this client has no tool with this name", None))
            }
            Err(failure) => Ok(failure.into_result().into()),
        }
    }
}
