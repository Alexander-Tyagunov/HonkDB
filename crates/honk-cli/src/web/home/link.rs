//! The side of a database: its process asks the start page for a session, and ends it when the start page
//! says so.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Read};
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use tokio::sync::oneshot;
use zeroize::{Zeroize, Zeroizing};

use super::message::{self, Down, Found, Given, Up};
use crate::log;
use crate::web::clock::Moment;
use crate::web::databases::{Databases, MOST_LINE};
use crate::web::sessions::Sessions;

/// The start page is on this computer, so an answer comes at once.
const ANSWER_TIME: Duration = Duration::from_secs(2);
/// A sign-out waits for all databases, and the start page stops one that does not answer in 2 seconds.
const LEAVE_TIME: Duration = Duration::from_secs(10);
/// The most questions without an answer.
const MOST_ASKS: usize = 64;

/// The roles of the database, for a person at the start page. No page of the database reaches this.
pub trait Roles: Send + Sync {
    fn find(&self) -> Result<Found>;
    fn add(&self, name: &str, rule: &str) -> Result<()>;
}

/// The connection to the start page.
pub struct Link {
    /// The database has one account for this command. Nobody types its password, and no page gets it.
    pub name: String,
    pub password: Zeroizing<String>,
    out: SyncSender<String>,
    sessions: Arc<Sessions>,
    databases: Arc<Databases>,
    /// `None` for a database on another computer.
    roles: Option<Arc<dyn Roles>>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// The address of the start page.
    home: Option<String>,
    last: u64,
    asks: HashMap<u64, oneshot::Sender<Down>>,
    /// The sign-ins that can have a session here.
    live: HashSet<String>,
    /// The last use of each one that the start page knows.
    told: HashMap<String, Moment>,
}

impl Link {
    /// Each line that goes to `out` is for the start page.
    pub fn new(
        name: String,
        password: Zeroizing<String>,
        out: SyncSender<String>,
        sessions: Arc<Sessions>,
        databases: Arc<Databases>,
        roles: Option<Arc<dyn Roles>>,
    ) -> Self {
        Self { name, password, out, sessions, databases, roles, state: Mutex::default() }
    }

    /// Reads what the start page says until its end. After a line that is not correct, nobody can trust the
    /// next ones, so this process must stop then.
    pub fn read(&self, mut input: impl BufRead) -> Result<()> {
        // It can have a token, so it has its full size from the start, and gets empty after each message.
        let mut line = Zeroizing::new(Vec::with_capacity(MOST_LINE + 1));
        loop {
            line.zeroize();
            input.by_ref().take(MOST_LINE as u64 + 1).read_until(b'\n', &mut line)?;
            if line.is_empty() {
                return Ok(());
            }
            self.hear(Down::read(&line)?)?;
        }
    }

    pub fn hear(&self, message: Down) -> Result<()> {
        let mut state = self.lock();
        match message {
            Down::Home(_) if state.home.is_some() => bail!("the start page has an address already"),
            Down::Home(address) => state.home = Some(address),
            Down::List(list) => self.databases.set(list),
            Down::Taken { ask, given } => {
                let Some(waits) = state.asks.remove(&ask) else { return Ok(()) };
                // An end can be the next message, so this is known before anybody makes the session.
                state.live.extend(given.as_ref().map(|given| given.sign_in.clone()));
                let _ = waits.send(Down::Taken { ask, given });
            }
            Down::Done { ask } => {
                if let Some(waits) = state.asks.remove(&ask) {
                    let _ = waits.send(Down::Done { ask });
                }
            }
            Down::End { sign_in } => {
                state.live.remove(&sign_in);
                state.told.remove(&sign_in);
                self.sessions.end_of(&sign_in);
                self.tell(&Up::Ended { sign_in });
            }
            Down::Used { sign_in, at } => {
                self.sessions.used_at(&sign_in, at);
                state.told.insert(sign_in, at);
            }
            Down::Confirmed { sign_in, at } => self.sessions.confirm_of(&sign_in, at),
            Down::Roles { ask } => self.with_roles(move |roles| {
                let found = roles.and_then(Roles::find).map_err(|error| format!("{error:#}"));
                Up::Roles { ask, found }
            }),
            Down::AddRole { ask, name, rule } => self.with_roles(move |roles| {
                let done = roles.and_then(|roles| roles.add(&name, &rule));
                Up::RoleAdded { ask, done: done.map_err(|error| format!("{error:#}")) }
            }),
        }
        Ok(())
    }

    /// Works in a thread of its own: a write can wait long, and an end of a sign-in must not wait for it.
    fn with_roles(&self, work: impl FnOnce(Result<&dyn Roles>) -> Up + Send + 'static) {
        let (roles, out) = (self.roles.clone(), self.out.clone());
        std::thread::spawn(move || {
            let roles = roles.as_deref().context("the database is on another computer");
            tell(&out, &work(roles));
        });
    }

    /// The address of the start page, and the place of this database. It is `None` when the start page does
    /// not answer: another program can have its port then.
    pub async fn home(&self) -> Option<(String, usize)> {
        self.ask(ANSWER_TIME, |ask| Up::Ping { ask }).await?;
        Some((self.lock().home.clone()?, self.databases.here()))
    }

    /// Gives a code to the start page. It returns the permission for a session.
    pub async fn take(&self, code: String, secret: String) -> Option<Given> {
        match self.ask(ANSWER_TIME, |ask| Up::Take { ask, code, secret }).await? {
            Down::Taken { given, .. } => given,
            _ => None,
        }
    }

    /// Runs `start`, which starts a session, only when the sign-in did not end. An end that comes during
    /// this waits, and then ends the new session too.
    pub fn start<T>(&self, given: &Given, start: impl FnOnce() -> T) -> Option<T> {
        let state = self.lock();
        state.live.contains(&given.sign_in).then(start)
    }

    /// Signs the person out at all databases. Returns false when nobody confirmed this.
    pub async fn leave(&self, sign_in: &str) -> bool {
        let sign_in = sign_in.to_owned();
        self.ask(LEAVE_TIME, |ask| Up::Leave { ask, sign_in }).await.is_some()
    }

    /// Tells the start page about new uses. Another page of the same sign-in then stays open too.
    pub fn report(&self) {
        let mut state = self.lock();
        for (sign_in, at) in self.sessions.uses() {
            if state.live.contains(&sign_in) && state.told.get(&sign_in) != Some(&at) {
                state.told.insert(sign_in.clone(), at);
                self.tell(&Up::Used { sign_in, at });
            }
        }
    }

    async fn ask(&self, time: Duration, question: impl FnOnce(u64) -> Up) -> Option<Down> {
        let (send, answer) = oneshot::channel();
        let ask = {
            let mut state = self.lock();
            state.asks.retain(|_, waits| !waits.is_closed());
            if state.asks.len() >= MOST_ASKS {
                return None;
            }
            state.last += 1;
            let ask = state.last;
            state.asks.insert(ask, send);
            self.tell(&question(ask));
            ask
        };
        let answer = tokio::time::timeout(time, answer).await.ok().and_then(Result::ok);
        if answer.is_none() {
            self.lock().asks.remove(&ask);
        }
        answer
    }

    fn tell(&self, message: &Up) {
        tell(&self.out, message);
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A start page that does not read gets nothing more. It then stops this process, because an answer is
/// missing.
fn tell(out: &SyncSender<String>, message: &Up) {
    let sent = message::line(message).map(|line| out.try_send(line.to_string()).is_ok());
    if !sent.unwrap_or(false) {
        log::error("the start page does not read");
    }
}
