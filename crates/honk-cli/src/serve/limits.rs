//! The memory and the places that requests share.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::available_parallelism;
use std::time::{Duration, Instant};

use honk_core::{Database, MAX_FILE};
use tokio::runtime::Handle;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use super::guard::Bucket;
use crate::changes::MAX_MEMORY;
use crate::mcp;
use crate::names::{MAX_AGENT_VALUES, MAX_VALUES};
use crate::pool::Pool;

const MIB: u64 = 1 << 20;
const KIB: usize = 1 << 10;
const MAX_CONNECTIONS: usize = 512;
/// One address cannot take all places. It gets many, because a proxy is also one address.
const MAX_FROM_ONE_ADDRESS: usize = MAX_CONNECTIONS / 2;
/// With a socket, these of the connections are only for it. Each program of the computer can fill the
/// others through a port, because it has more than one address.
const FOR_SOCKET: usize = 64;
/// Writers mostly wait for the disk, and many of them share one commit.
const MAX_WRITES: usize = 128;
/// Writes, one backup, the look at the disk, and short tasks. Queries have their own threads.
pub const THREADS: usize = MAX_WRITES + 8;
/// A request waits for a place. After this time, it gets "503 Service Unavailable".
const WAIT: Duration = Duration::from_secs(10);
/// The most bytes of a request with JSON on any server. [`Limits::request_bytes`] is the number of this one.
pub const MAX_REQUEST: usize = 4 << 20;
/// A server with less memory takes only smaller requests, so that one of them needs at most half of
/// the memory for [`Kind::Open`]. The longest list still fits.
const SMALL_SERVER: u64 = 512 * MIB;
const SMALL_REQUEST: usize = 1 << 20;
const SMALL_VALUES: usize = 120_000;
pub const MAX_RESPONSE: usize = 16 << 20;
const MAX_LOAD: u64 = 256 * MIB;
/// The memory for the new pages of a load, as a multiple of its body. `tests/bulk.rs` measured at most
/// 2.0 for 14 MiB of small records with an index and history, and 1.1 for 126 MiB.
const LOAD_PAGES: u64 = 3;
/// While the server saves or reads a file: the content for the hash and the pages of the commit.
const FILE_WORK: u64 = 2 * MAX_FILE as u64;
/// KiB of the memory for answers that pictures leave free, over all and inside the part of each token.
/// Eight small answers of agents fit there, and four of one token.
const LEFT_BY_PICTURES: usize = 2 << 10;
const LEFT_OF_OWN: usize = 1 << 10;
/// The time between two looks for the memory of a picture.
const LOOK_AGAIN: Duration = Duration::from_millis(20);
/// The pictures that one token can have at the same time, up to the end of their answers. Without this, a
/// token with slow clients could keep all of its part of the memory for answers.
const MOST_PICTURES: usize = 2;
/// Answers up to this size need no reservation. With all connections, they are 8 MiB.
pub const SMALL_RESPONSE: usize = 16 << 10;
/// The requests that one token can send in a second, and the number that it can send at once.
pub const RATE: u32 = 1000;
const BURST: f64 = 2.0;

/// The part of [`Kind::Open`] for a request, which has 16 bytes of memory for each byte here. The
/// text can be there two times and more, and a value with its name needs up to 200 bytes, also when
/// it has only two bytes in the text. `/mcp` needs twice as much: its library makes more copies.
pub fn open_size(bytes: usize, values: usize) -> usize {
    ((bytes * 4 + values * 240) / 16).max(bytes / 2)
}

/// What requests share.
#[derive(Clone, Copy, Debug)]
pub enum Kind {
    /// Requests from the check of the token to the answer.
    Requests,
    /// KiB of bodies that arrive, for the bytes that are here. A slow client has only these.
    Arriving,
    /// KiB for the rest of a body that found no place in [`Kind::Arriving`].
    Rest,
    /// Like [`Kind::Arriving`], for files. The rest of a file needs a place in [`Kind::Transfers`].
    ArrivingFiles,
    /// KiB of [`open_size`] for complete bodies.
    Open,
    Queries,
    Writes,
    /// Files on their way in or out, until the client has or sent all of it.
    Transfers,
    /// Files that the server saves or reads.
    Files,
    /// KiB of answers, until the client has them.
    Responses,
    /// KiB of the bodies of loads, from the first byte to the end of the commit.
    Loads,
    /// Queries that send their rows while they run. A slow client keeps such a place for minutes, so
    /// they take none from [`Kind::Queries`].
    Exports,
}
const KINDS: usize = 12;

/// The places of one kind.
struct Room {
    all: Arc<Semaphore>,
    /// Tokens without the role admin have only these, so an admin always finds a place.
    others: Arc<Semaphore>,
    /// The places that one token can have.
    share: usize,
}

impl Room {
    fn new(all: usize, others: usize, share: usize) -> Self {
        let count = |n| Arc::new(Semaphore::new(n));
        Self { all: count(all), others: count(others), share }
    }
}

/// The places of one request. They are free after the drop.
pub struct Place {
    own: OwnedSemaphorePermit,
    others: Option<OwnedSemaphorePermit>,
    all: OwnedSemaphorePermit,
    /// Only for a picture: one of the [`MOST_PICTURES`] of its token.
    _picture: Option<OwnedSemaphorePermit>,
}

impl Place {
    /// Adds places of the same kind and token.
    fn merge(&mut self, more: Self) {
        self.own.merge(more.own);
        if let (Some(others), Some(more)) = (&mut self.others, more.others) {
            others.merge(more);
        }
        self.all.merge(more.all);
    }
}

/// The memory for a body, which grows with the bytes that arrive. So a client that only promises
/// many bytes takes nothing from the others.
pub struct Growing {
    is_file: bool,
    /// The most bytes that this body can have.
    most: usize,
    kib: usize,
    place: Option<Place>,
    /// With this, the memory is enough for all of the body. One body of a token can have it, so the
    /// bodies of one token never wait for each other without an end.
    rest: Option<(OwnedSemaphorePermit, Place)>,
}

impl Growing {
    pub fn new(is_file: bool, most: usize) -> Self {
        Self { is_file, most, kib: 0, place: None, rest: None }
    }
}

/// The memory of one load.
pub struct Load {
    _turn: OwnedSemaphorePermit,
    kib: usize,
    body: Option<Place>,
    pages: Option<(Place, OwnedSemaphorePermit)>,
}

/// The memory for one picture that an agent reads.
pub struct Picture {
    _turn: OwnedSemaphorePermit,
    pub memory: Place,
}

/// What one token uses now.
pub struct User {
    is_admin: bool,
    own: [Arc<Semaphore>; KINDS],
    /// For [`Growing::rest`], one for requests and one for files. The third is for a load, and the
    /// fourth for a [`Picture`].
    turns: [Arc<Semaphore>; 4],
    pictures: Arc<Semaphore>,
    /// The only place for a change of the schema or an undo, also for a dry run.
    pub schema_turn: Turn,
    pub meanings: Meanings,
    bucket: Mutex<Bucket>,
}

/// One place for work that all other writers wait for.
#[derive(Clone)]
pub struct Turn(Arc<Semaphore>);

impl Default for Turn {
    fn default() -> Self {
        Self(Arc::new(Semaphore::new(1)))
    }
}

impl Turn {
    /// Waits for the place, but not for long. Call it only on a thread of the runtime that can block.
    pub fn wait(&self) -> Option<OwnedSemaphorePermit> {
        let place = Arc::clone(&self.0).acquire_owned();
        let place = async { tokio::time::timeout(WAIT, place).await };
        Handle::current().block_on(place).ok()?.ok()
    }
}

/// The places for the calculation of vectors for new notes. It uses all of a processor.
#[derive(Clone, Default)]
pub struct Meanings {
    /// The only place of one client.
    own: Turn,
    all: Turn,
}

impl Meanings {
    /// Waits like [`Turn::wait`], first for the place of the client. So its other requests take no place
    /// from the other clients.
    pub fn wait(&self) -> Option<[OwnedSemaphorePermit; 2]> {
        Some([self.own.wait()?, self.all.wait()?])
    }
}

pub struct Limits {
    connections: Arc<Semaphore>,
    socket: Arc<Semaphore>,
    addresses: Arc<Mutex<HashMap<IpAddr, usize>>>,
    rooms: [Room; KINDS],
    users: Mutex<HashMap<String, Arc<User>>>,
    /// Requests of one token in a second. 0 means no limit.
    pub rate: u32,
    /// It has one thread for each place for a query or an export.
    pub pool: Pool,
    pub backups: Arc<Semaphore>,
    /// The places of all clients for [`Meanings`]: a half of the processors.
    meanings: Turn,
    /// The memory for the new pages of one load.
    load_pages: Arc<Semaphore>,
    /// The picture that looks for the memory of all tokens now.
    next_picture: Semaphore,
    /// The most bytes of one request with JSON, and of one line of a load. `/mcp` has its own limit.
    pub request_bytes: usize,
    /// The most values in the JSON of one request or line.
    pub request_values: usize,
    /// The most bytes of one load.
    pub load_bytes: usize,
    file_places: usize,
    /// The memory for the rows and groups of one query.
    pub query_memory: usize,
    /// The memory for one change of the schema, an undo or a purge.
    pub schema_memory: u64,
    pub query_time: Duration,
    /// The free bytes that the server keeps for deletes, when it is not the usual number.
    pub disk_reserve: Option<u64>,
    /// The bytes for the page cache.
    pub cache: usize,
}

impl Limits {
    /// Divides `memory`: a half for queries, 3/16 for open requests, an eighth for responses, and a
    /// sixteenth each for arriving requests, the page cache and files. JSON can need 16 times its
    /// size when it is open. When a part is too small for two of the largest requests, for one file, or
    /// for three of the largest answers, the queries have less.
    /// They also give the memory for loads: five bodies, and [`LOAD_PAGES`] bodies for the new pages
    /// of the one that runs. That one takes the place of a file too, so its memory counts. A change of
    /// the schema has a sixteenth, at most [`MAX_MEMORY`]. It never runs together with a load.
    pub fn new(memory: u64) -> Self {
        // One place for an admin, one for a user, and one that this user cannot take from the others.
        let processors = available_parallelism().map_or(3, usize::from).clamp(3, 16);
        let for_queries = memory / 2;
        let query_places = processors.min((for_queries / (64 * MIB)).max(1) as usize);
        let file = MAX_FILE as u64;
        let file_places = (memory / 16 / (FILE_WORK + file)).clamp(1, 8);
        // One token has a file on its way, and another one can still send its own.
        let transfers = file_places + 1;
        let arriving_files = (memory / 64).clamp(8 * MIB, 4 * file);
        let missing = file_places * FILE_WORK + transfers * file + arriving_files;
        let missing = missing.saturating_sub(memory / 16);
        // The smallest server needs its memory for large results, so it takes only small loads.
        let load = memory.saturating_sub(128 * MIB) / 64;
        let load = load.clamp(2 * MIB, MAX_LOAD) / MIB * MIB;
        // Only one writer runs at a time: a load, or a change of the schema.
        let schema_memory = (memory / 16).min(MAX_MEMORY);
        let for_writer = (LOAD_PAGES * load).saturating_sub(FILE_WORK).max(schema_memory);
        let missing = missing + 5 * load + for_writer;
        // Two tokens and an admin can each have the largest answer at the same time.
        let responses = (memory / 8).max(3 * MAX_RESPONSE as u64);
        let missing = missing + (responses - memory / 8);
        let (request_bytes, request_values) = if memory < SMALL_SERVER {
            (SMALL_REQUEST, SMALL_VALUES)
        } else {
            (MAX_REQUEST, MAX_VALUES)
        };
        // One token has at most a half of `open`, and the largest request must fit into it.
        let largest = open_size(request_bytes, request_values)
            .max(open_size(2 * mcp::MAX_MESSAGE, 2 * MAX_AGENT_VALUES));
        let usual = memory / 256 * 3;
        let open = usual.max(2 * (largest as u64).next_multiple_of(MIB));
        // Each byte there stands for 16 bytes of memory.
        let missing = missing + 16 * (open - usual);
        // The copy of the notes is beside the page cache.
        let cache = (memory / 16).min(1024 * MIB) as usize;
        let missing = missing + Database::memory_for_notes(cache) as u64;
        let for_queries = for_queries.saturating_sub(missing).max(16 * MIB);
        // An export has half of the memory of a query, because it keeps no rows.
        let exports = (query_places / 2).clamp(1, 2);
        let shares = (2 * query_places + exports) as u64;
        let query_memory = (2 * for_queries / shares).min(256 * MIB) as usize;

        let kib = |bytes: u64| (bytes / 1024).min(1 << 22) as usize;
        let (request, response) = (request_bytes / KIB, MAX_RESPONSE / KIB);
        // Both together have a sixteenth.
        let arriving = kib(memory / 64 * 3).max(2 * request);
        let rest = kib(memory / 64).max(2 * request);
        let arriving_files = kib(arriving_files);
        // Four tokens can fill the places of the others, but not those of an admin.
        let quarter = |all: usize| Room::new(all, all / 8 * 7, all / 32 * 7);
        let open = kib(open);
        let responses = kib(responses);
        let (queries, transfers) = (query_places, transfers as usize);
        let for_others = queries.saturating_sub(1).max(1);
        // In the order of `Kind`.
        let rooms = [
            Room::new(MAX_CONNECTIONS, MAX_CONNECTIONS - 32, MAX_CONNECTIONS / 4),
            quarter(arriving),
            Room::new(rest, rest - request, request),
            quarter(arriving_files),
            // One token has at most a half of what the others share.
            Room::new(open + MAX_REQUEST / KIB / 8, open, open / 2),
            Room::new(queries, for_others, (for_others - 1).max(1)),
            Room::new(MAX_WRITES, MAX_WRITES - 8, MAX_WRITES / 2),
            Room::new(transfers, transfers, (transfers / 2).max(1)),
            Room::new(file_places as usize, file_places as usize, file_places as usize),
            // One token has at most a half of what the others share.
            Room::new(responses, responses - response, (responses - response) / 2),
            // Four tokens can send the largest load, and an admin too, so none waits for another.
            Room::new(5 * kib(load), 4 * kib(load), kib(load)),
            Room::new(exports, exports, 1),
        ];
        Self {
            connections: Arc::new(Semaphore::new(MAX_CONNECTIONS)),
            socket: Arc::new(Semaphore::new(0)),
            addresses: Arc::default(),
            rooms,
            users: Mutex::default(),
            rate: RATE,
            backups: Arc::new(Semaphore::new(1)),
            meanings: Turn(Arc::new(Semaphore::new(processors / 2))),
            load_pages: Arc::new(Semaphore::new(1)),
            next_picture: Semaphore::new(1),
            request_bytes,
            request_values,
            load_bytes: load as usize,
            file_places: file_places as usize,
            query_memory,
            schema_memory,
            query_time: mcp::TIMEOUT,
            disk_reserve: None,
            cache,
            pool: Pool::new(query_places + exports),
        }
    }

    /// The most that one token can take of [`Kind::Open`], in bytes. More would wait without an end.
    pub fn most_open(&self) -> usize {
        self.rooms[Kind::Open as usize].share * KIB
    }

    /// Finds what this token uses now. `hash` is the one of the token.
    pub fn user(&self, hash: &str, is_admin: bool) -> Arc<User> {
        let mut users = self.users.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(user) = users.get(hash) {
            return Arc::clone(user);
        }
        // Only valid tokens come here. The removed ones can go when nobody uses them.
        if users.len() >= 1024 {
            users.retain(|_, user| Arc::strong_count(user) > 1);
        }
        let bucket = Bucket::new(self.burst(), Instant::now());
        let own = std::array::from_fn(|i| Arc::new(Semaphore::new(self.rooms[i].share)));
        let turns = std::array::from_fn(|_| Arc::new(Semaphore::new(1)));
        let pictures = Arc::new(Semaphore::new(MOST_PICTURES));
        let (schema_turn, bucket) = (Turn::default(), Mutex::new(bucket));
        let meanings = Meanings { own: Turn::default(), all: self.meanings.clone() };
        let user = Arc::new(User { is_admin, own, turns, pictures, schema_turn, meanings, bucket });
        users.insert(hash.to_owned(), Arc::clone(&user));
        user
    }

    fn burst(&self) -> f64 {
        f64::from(self.rate) * BURST
    }

    /// Counts a request of a token. Returns the time to wait when there were too many.
    pub fn count(&self, user: &User) -> Option<Duration> {
        if self.rate == 0 {
            return None;
        }
        let mut bucket = user.bucket.lock().unwrap_or_else(PoisonError::into_inner);
        bucket.take(self.burst(), self.rate.into(), Instant::now()).err()
    }

    /// Waits for places, but not for long.
    pub async fn take(&self, user: &User, kind: Kind, count: usize) -> Option<Place> {
        let count = u32::try_from(count).ok()?;
        let room = &self.rooms[kind as usize];
        let all = async {
            // First the own share, so that a token with many requests waits for itself.
            let own = Arc::clone(&user.own[kind as usize]).acquire_many_owned(count).await.ok()?;
            let others = match user.is_admin {
                true => None,
                false => Some(Arc::clone(&room.others).acquire_many_owned(count).await.ok()?),
            };
            let all = Arc::clone(&room.all).acquire_many_owned(count).await.ok()?;
            Some(Place { own, others, all, _picture: None })
        };
        tokio::time::timeout(WAIT, all).await.ok()?
    }

    /// Takes places only when they are free now.
    fn try_take(&self, user: &User, kind: Kind, count: usize) -> Option<Place> {
        let count = u32::try_from(count).ok()?;
        let room = &self.rooms[kind as usize];
        let take = |places: &Arc<Semaphore>| Arc::clone(places).try_acquire_many_owned(count).ok();
        let own = take(&user.own[kind as usize])?;
        let others = if user.is_admin { None } else { Some(take(&room.others)?) };
        Some(Place { own, others, all: take(&room.all)?, _picture: None })
    }

    /// Makes the memory of a body enough for `bytes`. It can wait. Returns `false` when there is no
    /// place for them.
    pub async fn grow(&self, user: &User, growing: &mut Growing, bytes: usize) -> bool {
        let kib = bytes.div_ceil(KIB);
        if kib <= growing.kib || growing.rest.is_some() {
            return true;
        }
        let is_file = growing.is_file;
        let kind = if is_file { Kind::ArrivingFiles } else { Kind::Arriving };
        if let Some(more) = self.try_take(user, kind, kib - growing.kib) {
            match &mut growing.place {
                Some(place) => place.merge(more),
                None => growing.place = Some(more),
            }
            growing.kib = kib;
            return true;
        }
        let turn = Arc::clone(&user.turns[usize::from(is_file)]).acquire_owned();
        let Ok(Ok(turn)) = tokio::time::timeout(WAIT, turn).await else { return false };
        let rest = if is_file {
            self.take(user, Kind::Transfers, 1).await
        } else {
            self.take_bytes(user, Kind::Rest, growing.most).await
        };
        growing.rest = rest.map(|rest| (turn, rest));
        growing.rest.is_some()
    }

    /// Starts a load. A token can have one at a time.
    pub async fn start_load(&self, user: &User) -> Option<Load> {
        let turn = Arc::clone(&user.turns[2]).acquire_owned();
        let turn = tokio::time::timeout(WAIT, turn).await.ok()?.ok()?;
        Some(Load { _turn: turn, kib: 0, body: None, pages: None })
    }

    /// Takes the memory for a picture from the one for answers. A token can prepare one at a time,
    /// and have [`MOST_PICTURES`]. This is also so for an admin, whose slow clients use the same memory.
    ///
    /// A picture needs much of this memory. In the queue of [`Self::take`], it would stop all small answers
    /// behind it, so pictures have queues of their own and always leave a part free.
    pub async fn picture(&self, user: &User, bytes: usize) -> Option<Picture> {
        let count = bytes.div_ceil(KIB);
        let room = &self.rooms[Kind::Responses as usize];
        // Both queues have only calls of this token.
        let turn = async {
            let picture = Arc::clone(&user.pictures).acquire_owned().await.ok()?;
            Some((picture, Arc::clone(&user.turns[3]).acquire_owned().await.ok()?))
        };
        let (picture, turn) = tokio::time::timeout(WAIT, turn).await.ok()??;
        let memory = async {
            // First the own part, so that a token with a slow client does not stop the pictures of others.
            let own = &user.own[Kind::Responses as usize];
            let own = take_and_leave(own, count, LEFT_OF_OWN).await?;
            // An admin has a part that the others cannot take, so it does not wait behind them.
            let _next = match user.is_admin {
                true => None,
                false => Some(self.next_picture.acquire().await.ok()?),
            };
            let others = match user.is_admin {
                true => None,
                false => Some(take_and_leave(&room.others, count, LEFT_BY_PICTURES).await?),
            };
            let all = take_and_leave(&room.all, count, LEFT_BY_PICTURES).await?;
            Some(Place { own, others, all, _picture: Some(picture) })
        };
        let memory = tokio::time::timeout(WAIT, memory).await.ok()??;
        Some(Picture { _turn: turn, memory })
    }

    /// Makes the memory of a load enough for `bytes` that arrived.
    pub async fn grow_load(&self, user: &User, load: &mut Load, bytes: usize) -> bool {
        let kib = bytes.div_ceil(KIB);
        if kib > load.kib {
            let Some(more) = self.take(user, Kind::Loads, kib - load.kib).await else {
                return false;
            };
            match &mut load.body {
                Some(body) => body.merge(more),
                None => load.body = Some(more),
            }
            load.kib = kib;
        }
        true
    }

    /// Waits for the memory for the new pages. The body is complete, so a slow client never has it.
    pub async fn open_load(&self, user: &User, load: &mut Load) -> bool {
        let Some(file) = self.take(user, Kind::Files, 1).await else { return false };
        let pages = Arc::clone(&self.load_pages).acquire_owned();
        let pages = tokio::time::timeout(WAIT, pages).await.ok().and_then(Result::ok);
        load.pages = pages.map(|pages| (file, pages));
        load.pages.is_some()
    }

    /// Takes places for bytes, in KiB.
    pub async fn take_bytes(&self, user: &User, kind: Kind, bytes: usize) -> Option<Place> {
        self.take(user, kind, bytes.div_ceil(KIB)).await
    }

    /// Keeps places for the connections of a socket. Call it one time, before the first connection.
    pub fn keep_for_socket(&self) {
        self.connections.forget_permits(FOR_SOCKET);
        self.socket.add_permits(FOR_SOCKET);
    }

    /// Returns a place for a connection of the socket.
    pub fn socket_connection(&self) -> Option<Connection> {
        let place = Arc::clone(&self.socket).try_acquire_owned().ok()?;
        Some(Connection { from: None, addresses: Arc::clone(&self.addresses), _place: place })
    }

    /// Returns a place for a connection of a port, or `None` when there are too many.
    pub fn connection(&self, from: IpAddr) -> Option<Connection> {
        let from = network(from);
        let place = Arc::clone(&self.connections).try_acquire_owned().ok()?;
        let mut addresses = self.addresses.lock().unwrap_or_else(PoisonError::into_inner);
        let count = addresses.entry(from).or_default();
        if *count == MAX_FROM_ONE_ADDRESS {
            return None;
        }
        *count += 1;
        Some(Connection { from: Some(from), addresses: Arc::clone(&self.addresses), _place: place })
    }

    /// The most bytes that the files of the running requests can add to the disk.
    pub fn new_file_bytes(&self) -> usize {
        let free = self.rooms[Kind::Files as usize].all.available_permits();
        (self.file_places - free) * MAX_FILE
    }
}

/// Takes places when that many more stay free. It never waits in the queue of the places.
async fn take_and_leave(
    places: &Arc<Semaphore>,
    count: usize,
    left: usize,
) -> Option<OwnedSemaphorePermit> {
    let both = u32::try_from(count + left).ok()?;
    loop {
        if let Ok(mut taken) = Arc::clone(places).try_acquire_many_owned(both) {
            drop(taken.split(left));
            return Some(taken);
        }
        tokio::time::sleep(LOOK_AGAIN).await;
    }
}

/// Holds the place of one connection.
pub struct Connection {
    /// `None` for a socket.
    from: Option<IpAddr>,
    addresses: Arc<Mutex<HashMap<IpAddr, usize>>>,
    _place: OwnedSemaphorePermit,
}

impl Drop for Connection {
    fn drop(&mut self) {
        let Some(from) = self.from else { return };
        let mut addresses = self.addresses.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = addresses.get_mut(&from) {
            *count -= 1;
            if *count == 0 {
                addresses.remove(&from);
            }
        }
    }
}

/// One customer of an IPv6 network usually has 2^64 addresses. They count as one.
pub fn network(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V6(v6) => IpAddr::V6(((v6.to_bits() >> 64) << 64).into()),
        v4 @ IpAddr::V4(_) => v4,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    #[test]
    fn one_address_cannot_take_all_connections() {
        let limits = Limits::new(256 * MIB);
        let from = |text: &str| limits.connection(text.parse().unwrap());
        let mut held: Vec<_> =
            (0..MAX_FROM_ONE_ADDRESS).map(|i| from(&format!("2001:db8::{i:x}")).unwrap()).collect();
        assert!(from("2001:db8::ffff:1").is_none());
        let other = from("192.0.2.1").unwrap();
        held.pop();
        assert!(from("2001:db8::1").is_some());
        drop((held, other));
        assert!(limits.addresses.lock().unwrap().is_empty());
    }

    #[test]
    fn the_vectors_of_notes_leave_processors_for_others() {
        let limits = Limits::new(1 << 30);
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let _inside = runtime.enter();
        let all = limits.meanings.0.available_permits();
        assert!(all >= 1 && all <= available_parallelism().unwrap().get().max(2) / 2);
        let first = limits.user("a", false);
        let held = first.meanings.wait().unwrap();
        // The same client has no other place, also in its next request, and the others have the rest.
        let again = limits.user("a", false);
        assert_eq!(again.meanings.own.0.available_permits(), 0);
        let other = limits.user("b", false);
        assert_eq!(other.meanings.own.0.available_permits(), 1);
        assert_eq!(other.meanings.all.0.available_permits(), all - 1);
        drop(held);
        assert!(again.meanings.wait().is_some());
    }

    #[test]
    fn a_port_cannot_take_the_connections_of_the_socket() {
        let limits = Limits::new(256 * MIB);
        assert!(limits.socket_connection().is_none());
        limits.keep_for_socket();
        let take = |i: usize| {
            let from = ["127.0.0.1", "127.0.0.2", "::1"][i % 3];
            limits.connection(from.parse().unwrap())
        };
        let port: Vec<_> = (0..2 * MAX_CONNECTIONS).filter_map(take).collect();
        assert_eq!(port.len(), MAX_CONNECTIONS - FOR_SOCKET);
        let socket: Vec<_> = (0..FOR_SOCKET).map(|_| limits.socket_connection().unwrap()).collect();
        assert!(limits.socket_connection().is_none());
        drop((port, socket));
        assert!(limits.socket_connection().is_some() && take(0).is_some());
    }

    /// Many requests of one token leave a half for the others, whose largest request then does not wait.
    #[tokio::test(start_paused = true)]
    async fn one_token_has_at_most_half_of_the_memory_for_requests() {
        // A small body with many values counts for what it needs.
        assert!(open_size(400_000, 200_000) > 7 * 400_000);
        for memory in [256, 300, 384, 511, 512, 700, 1024, 16 << 10] {
            let limits = Limits::new(memory * MIB);
            let bytes = if memory < 512 { 1 << 20 } else { 4 << 20 };
            assert_eq!(limits.request_bytes, bytes, "{memory} MiB");
            assert!(limits.request_values > crate::names::MAX_LIST, "{memory} MiB");
            let largest = open_size(limits.request_bytes, limits.request_values)
                .max(open_size(2 * mcp::MAX_MESSAGE, 2 * MAX_AGENT_VALUES));
            let all = limits.rooms[Kind::Open as usize].others.available_permits();
            let greedy = limits.user("greedy", false);
            let mut held = Vec::new();
            while let Some(place) = limits.take(&greedy, Kind::Open, 64).await {
                held.push(place);
            }
            assert!(held.len() * 64 <= all / 2, "{} with {memory} MiB", held.len());
            let start = tokio::time::Instant::now();
            let other = limits.user("other", false);
            let place = limits.take_bytes(&other, Kind::Open, largest).await;
            assert!(place.is_some(), "{memory} MiB");
            assert_eq!(start.elapsed(), Duration::ZERO, "{memory} MiB");
        }
    }

    /// Whatever the other tokens do, an admin and a new token find a place.
    #[tokio::test(start_paused = true)]
    async fn one_token_cannot_take_all_places() {
        for memory in [256, 512, 1024, 16 << 10] {
            let limits = Limits::new(memory * MIB);
            let user = |name: &str| limits.user(name, name == "admin");
            for (kind, one) in [
                (Kind::Requests, 1),
                (Kind::Arriving, 64),
                (Kind::ArrivingFiles, 64),
                (Kind::Open, 64),
                (Kind::Writes, 1),
                (Kind::Transfers, 1),
                (Kind::Queries, 1),
                (Kind::Responses, MAX_RESPONSE / KIB),
            ] {
                let greedy = user("greedy");
                let mut held = Vec::new();
                while let Some(place) = limits.take(&greedy, kind, one).await {
                    held.push(place);
                }
                assert!(!held.is_empty(), "{kind:?} with {memory} MiB");
                let is_small = matches!(kind, Kind::Queries) && memory < 512;
                let other = limits.take(&user("other"), kind, one).await;
                assert!(other.is_some() || is_small, "{kind:?} with {memory} MiB");
                let admin = limits.take(&user("admin"), kind, one).await;
                // For files, the other token has the last place.
                assert!(
                    admin.is_some() || matches!(kind, Kind::Transfers),
                    "{kind:?} with {memory} MiB"
                );
            }
        }
    }

    /// Many small answers of one token leave a half for the others, who then do not wait at all.
    #[tokio::test(start_paused = true)]
    async fn one_token_has_at_most_half_of_the_memory_for_answers() {
        for memory in [256, 300, 384, 512, 1024, 16 << 10] {
            let limits = Limits::new(memory * MIB);
            let room = &limits.rooms[Kind::Responses as usize];
            let all = room.others.available_permits();
            assert!(room.share >= MAX_RESPONSE / KIB, "{memory} MiB");
            let greedy = limits.user("greedy", false);
            let mut held = Vec::new();
            while let Some(place) = limits.take(&greedy, Kind::Responses, 256).await {
                held.push(place);
            }
            assert!(held.len() * 256 <= all / 2, "{} with {memory} MiB", held.len());
            let start = tokio::time::Instant::now();
            for name in ["other", "admin"] {
                let user = limits.user(name, name == "admin");
                let place = limits.take_bytes(&user, Kind::Responses, MAX_RESPONSE).await;
                assert!(place.is_some(), "{name} with {memory} MiB");
                held.extend(place);
            }
            assert_eq!(start.elapsed(), Duration::ZERO, "{memory} MiB");
        }
    }

    /// The largest picture still leaves a token memory for other answers, and a second one waits.
    #[tokio::test(start_paused = true)]
    async fn a_token_prepares_one_picture_at_a_time() {
        let limits = Limits::new(256 * MIB);
        let (user, other) = (limits.user("a", false), limits.user("b", false));
        let most = mcp::picture_memory();
        let first = limits.picture(&user, most).await.unwrap();
        for _ in 0..8 {
            assert!(limits.take_bytes(&user, Kind::Responses, 256 * KIB).await.is_some());
        }
        assert!(limits.picture(&user, 1).await.is_none());
        assert!(limits.picture(&other, most).await.is_some());
        let Picture { _turn: turn, memory } = first;
        drop(turn);
        assert!(limits.picture(&user, 1).await.is_some());
        drop(memory);
    }

    /// Slow clients keep the memory of their pictures, and more pictures wait. Small answers never do.
    #[tokio::test(start_paused = true)]
    async fn pictures_leave_memory_for_small_answers() {
        const TOKENS: usize = 48;
        let most = mcp::picture_memory();
        for memory in [256, 384, 512, 1024] {
            for size in [most, most / 5] {
                let limits = Arc::new(Limits::new(memory * MIB));
                let mut slow = Vec::new();
                // At the end, each token waits for a picture. Two of them are admins.
                for i in 0..TOKENS {
                    let user = limits.user(&format!("{i}"), i >= TOKENS - 2);
                    while let Some(picture) = limits.picture(&user, size).await {
                        slow.push(picture.memory);
                    }
                }
                assert!(slow.len() >= 2, "{memory} MiB");
                let waiting: Vec<_> = (0..TOKENS)
                    .map(|i| {
                        let limits = Arc::clone(&limits);
                        tokio::spawn(async move {
                            let user = limits.user(&format!("{i}"), i >= TOKENS - 2);
                            limits.picture(&user, size).await.is_some()
                        })
                    })
                    .collect();
                tokio::time::sleep(Duration::from_secs(1)).await;
                let start = tokio::time::Instant::now();
                for name in ["0", "1", "45", "46", "other"] {
                    let user = limits.user(name, name == "46");
                    let small = limits.take_bytes(&user, Kind::Responses, 256 * KIB).await;
                    assert!(small.is_some(), "{name} with {memory} MiB and {size} bytes");
                }
                assert_eq!(start.elapsed(), Duration::ZERO, "{memory} MiB and {size} bytes");
                for picture in waiting {
                    assert!(!picture.await.unwrap(), "{memory} MiB: a picture did not wait");
                }
                // The memory comes back complete, so the next one does not wait.
                drop(slow);
                let start = tokio::time::Instant::now();
                assert!(limits.picture(&limits.user("other", false), most).await.is_some());
                assert_eq!(start.elapsed(), Duration::ZERO, "{memory} MiB");
            }
        }
    }

    /// SECURITY.md has these numbers: the slow clients, and their tokens, that stop the pictures of others.
    #[tokio::test(start_paused = true)]
    async fn more_memory_needs_more_slow_clients() {
        let most = mcp::picture_memory();
        for (memory, clients, tokens) in
            [(256, 2, 2), (465, 2, 2), (466, 3, 3), (512, 3, 3), (1024, 8, 4), (2048, 17, 9)]
        {
            let limits = Limits::new(memory * MIB);
            let user = |i: usize| limits.user(&format!("{i}"), false);
            let mut slow = Vec::new();
            for i in 0..clients {
                assert!(limits.picture(&limits.user("other", false), most).await.is_some());
                let picture = limits.picture(&user(i * tokens / clients), most).await;
                slow.push(picture.unwrap().memory);
            }
            assert!(limits.picture(&limits.user("other", false), most).await.is_none());
            assert!(limits.picture(&limits.user("admin", true), most).await.is_some());

            // Fewer tokens are not enough for this number of clients.
            drop(slow);
            let mut own = Vec::new();
            while let Some(picture) = limits.picture(&user(0), most).await {
                own.push(picture.memory);
            }
            assert_eq!(tokens, clients.div_ceil(own.len()), "{memory} MiB");
        }
    }

    /// The third one waits in the queue of its token, and stops no small answer and no other token.
    #[tokio::test(start_paused = true)]
    async fn a_token_has_two_pictures_at_a_time() {
        let most = mcp::picture_memory();
        for is_admin in [false, true] {
            let limits = Arc::new(Limits::new(1024 * MIB));
            let (user, other) = (limits.user("a", is_admin), limits.user("b", false));
            let first = limits.picture(&user, most).await.unwrap().memory;
            let _second = limits.picture(&user, most).await.unwrap().memory;
            let third = || {
                let (limits, user) = (Arc::clone(&limits), Arc::clone(&user));
                tokio::spawn(async move { limits.picture(&user, 1).await.is_some() })
            };
            let waiting = third();
            tokio::time::sleep(Duration::from_secs(1)).await;
            let start = tokio::time::Instant::now();
            for _ in 0..8 {
                assert!(limits.take_bytes(&user, Kind::Responses, 256 * KIB).await.is_some());
            }
            assert!(limits.picture(&other, most).await.is_some());
            assert_eq!(start.elapsed(), Duration::ZERO);
            assert!(!waiting.await.unwrap(), "a third picture");
            assert!(start.elapsed() >= WAIT - Duration::from_secs(1));

            // A call that ends during its wait leaves nothing in the queue.
            let cancelled = third();
            tokio::time::sleep(Duration::from_secs(1)).await;
            cancelled.abort();
            assert!(cancelled.await.is_err());
            let next = third();
            tokio::time::sleep(Duration::from_secs(1)).await;
            assert!(!next.is_finished());
            let start = tokio::time::Instant::now();
            drop(first);
            assert!(next.await.unwrap(), "the place did not come back");
            assert_eq!(start.elapsed(), Duration::ZERO);
        }
    }

    /// Here a slow client keeps the answer of a query, so the picture never gets its memory.
    #[tokio::test(start_paused = true)]
    async fn a_picture_that_waits_inside_one_token_stops_none_of_its_answers() {
        for memory in [256, 384, 512] {
            let limits = Arc::new(Limits::new(memory * MIB));
            let user = limits.user("a", false);
            let room = &limits.rooms[Kind::Responses as usize];
            let used = room.share - LEFT_OF_OWN;
            let _slow = limits.take(&user, Kind::Responses, used).await.unwrap();
            let waiting = {
                let (limits, user) = (Arc::clone(&limits), Arc::clone(&user));
                tokio::spawn(async move { limits.picture(&user, 2 * MIB as usize).await.is_some() })
            };
            tokio::time::sleep(Duration::from_secs(1)).await;
            let start = tokio::time::Instant::now();
            for _ in 0..8 {
                assert!(limits.take_bytes(&user, Kind::Responses, 256 * KIB).await.is_some());
            }
            // The picture of another token does not wait behind this one.
            assert!(limits.picture(&limits.user("b", false), 2 * MIB as usize).await.is_some());
            assert_eq!(start.elapsed(), Duration::ZERO, "{memory} MiB");
            assert!(!waiting.await.unwrap(), "{memory} MiB");
        }
    }

    /// Bodies of one token that arrive at the same time all find memory, one after the other.
    #[tokio::test(start_paused = true)]
    async fn large_bodies_of_one_token_do_not_block_each_other() {
        for (is_file, memory) in [(false, 256), (false, 512), (true, 256)] {
            let limits = Arc::new(Limits::new(memory * MIB));
            let most = if is_file { MAX_FILE } else { limits.request_bytes };
            let bodies = (0..8).map(|_| {
                let limits = Arc::clone(&limits);
                tokio::spawn(async move {
                    let user = limits.user("a", false);
                    let mut growing = Growing::new(is_file, most);
                    for part in 1..=16 {
                        assert!(limits.grow(&user, &mut growing, most / 16 * part).await);
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                })
            });
            for body in bodies.collect::<Vec<_>>() {
                body.await.unwrap();
            }
        }
    }

    /// Bodies that only started take almost nothing.
    #[tokio::test(start_paused = true)]
    async fn a_promise_of_bytes_takes_no_memory() {
        let limits = Limits::new(256 * MIB);
        let mut open = Vec::new();
        for i in 0..400 {
            let mut growing = Growing::new(i % 2 == 0, MAX_FILE);
            assert!(limits.grow(&limits.user(&format!("{}", i % 4), false), &mut growing, 1).await);
            open.push(growing);
        }
        let start = tokio::time::Instant::now();
        for (is_file, most) in [(false, limits.request_bytes), (true, MAX_FILE)] {
            let mut growing = Growing::new(is_file, most);
            assert!(limits.grow(&limits.user("other", false), &mut growing, most).await);
        }
        assert_eq!(start.elapsed(), Duration::ZERO);
    }

    /// A change of the schema has its share, and a large server does not give it more than the usual.
    #[test]
    fn a_change_of_the_schema_has_a_part_of_the_memory() {
        for (memory, expected) in [(256, 16), (512, 32), (1024, 64), (2048, 128), (16 << 10, 128)] {
            let limits = Limits::new(memory * MIB);
            assert_eq!(limits.schema_memory, expected * MIB, "{memory} MiB");
            // The memory for the queries is what the others leave.
            let places = limits.rooms[Kind::Queries as usize].all.available_permits();
            let queries = (limits.query_memory * places) as u64;
            assert!(queries + limits.schema_memory <= memory / 2 * MIB, "{memory} MiB");
        }
    }

    #[test]
    fn a_token_has_a_rate() {
        let mut limits = Limits::new(256 * MIB);
        limits.rate = 5;
        let (one, other) = (limits.user("a", false), limits.user("b", true));
        assert_eq!((0..100).filter(|_| limits.count(&one).is_none()).count(), 10);
        assert!(limits.count(&other).is_none());
        limits.rate = 0;
        assert!(limits.count(&one).is_none());
    }
}
