//! Keeps the pages of all views up to date.
//!
//! Two threads do the work, so a slow query never holds back a stop:
//!
//! - The keeper looks at all views each few seconds. It takes away each page that may not be there any
//!   more, and gives the sign for [`Shelf::is_alive`].
//! - The reader makes one page at a time, so views never take more than one processor from the clients
//!   of the database. A slow view waits longer until its next turn.
//!
//! A page goes to the shelf only while nobody can change the views, and only when its view is still
//! the same. So a stop is final, also when the numbers were on their way.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Result, anyhow, bail, ensure};
use lobster_core::{Catalog, Database, Date, Timestamp};
use serde_json::{Value as Json, json};

use crate::files::with_suffix;
use crate::reading::{Fitting, Limits, Trouble};
use crate::view::{Listed, State};
use crate::{Act, Draft, Id, Label, Preview, Publish, Shelf, View, Views};

/// The time between two looks at the views.
const LOOK_AGAIN: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 5_000 });
/// A page is over this time after its next numbers should have been there.
const LATE: Duration = Duration::from_secs(3_600);
/// The longest pause after a problem.
const LONGEST_PAUSE: Duration = Duration::from_secs(3_600);
const FIRST_PAUSE: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 60_000 });
/// A view waits at least this number of times as long as its reading took.
const REST: u32 = 10;
/// An expression has a limit for its levels and needs a small part of this. The rest is a reserve.
const STACK: usize = 8 << 20;
const DAY: u64 = 86_400;

/// Something for the log of the program. It has no value of the database.
#[derive(Clone, Copy, Debug)]
pub enum Event<'a> {
    /// The publisher of this view has no right to publish any more.
    Stopped(&'a Id),
    /// Readers do not see this view any more. The list says why.
    Failed(&'a Id),
    /// The work itself has a problem.
    Problem(&'a str),
}

/// See [`Options::can_publish`].
pub type CanPublish = Box<dyn Fn(&str) -> Result<bool> + Send + Sync>;
/// See [`Options::log`].
pub type Log = Box<dyn Fn(Event<'_>) + Send + Sync>;

/// What the program around the maker decides.
pub struct Options {
    /// The most bytes for one query.
    pub memory: usize,
    /// Says if the token with this name exists and can publish.
    pub can_publish: CanPublish,
    /// Gets each event.
    pub log: Log,
}

/// What the maker knows about a view.
struct Known {
    /// The view of the last reading.
    view: View,
    /// The schema of the last reading.
    catalog: Arc<Catalog>,
    /// The time of the numbers on the shelf. Without it, there is no page.
    made: Option<Timestamp>,
    tried: SystemTime,
    /// The time from `tried` to the next reading.
    pause: Duration,
    /// The readings without a result since the last good one.
    failures: u32,
    message: Option<String>,
    new_names: usize,
}

impl Known {
    fn is_due(&self, view: &View, catalog: &Catalog) -> bool {
        // The clock can go back, and then nobody knows the age of the numbers.
        let is_old = self.tried.elapsed().map_or(true, |age| age >= self.pause);
        is_old || self.view != *view || *self.catalog != *catalog
    }
}

/// Makes the pages. The program that has the database has one of it.
pub struct Maker {
    db: Database,
    views: Views,
    shelf: Shelf,
    options: Options,
    /// It is `None` while nobody knows which views may be there: before the first good look, and after
    /// a look that failed. No page can come on the shelf then.
    known: Mutex<Option<HashMap<Id, Known>>>,
    /// Only one of the keeper and a change of a person takes pages away at one time.
    keeping: Mutex<()>,
    is_ended: Arc<AtomicBool>,
    /// Its number grows when both threads must look at once.
    wake: (Mutex<u64>, Condvar),
    /// The log has the problem of the keeper already.
    is_told: AtomicBool,
}

/// The two threads. They end with this value.
pub struct Running {
    maker: Arc<Maker>,
    threads: Vec<JoinHandle<()>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.maker.is_ended.store(true, Ordering::Relaxed);
        self.maker.wake_all();
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

/// The folder for the pages of an owner without a server. It is beside the database.
pub fn folder(db: &Path) -> PathBuf {
    with_suffix(db, ".pages")
}

/// Says if somebody published views of this database.
pub fn has_views(db: &Path) -> bool {
    with_suffix(db, ".views").exists()
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Maker {
    /// A maker for the views beside a database. It takes away all pages of an earlier start, because
    /// nobody looked at the views in the meantime.
    pub fn new(db: Database, views: Views, shelf: Shelf, options: Options) -> Result<Self> {
        shelf.sweep(|_| false)?;
        Ok(Self {
            db,
            views,
            shelf,
            options,
            known: Mutex::default(),
            keeping: Mutex::default(),
            is_ended: Arc::default(),
            wake: Default::default(),
            is_told: AtomicBool::new(false),
        })
    }

    /// Starts the work.
    pub fn start(self: &Arc<Self>) -> Result<Running> {
        let mut running = Running { maker: Arc::clone(self), threads: Vec::new() };
        for (name, work) in [("views", Self::keep as fn(&Self)), ("views-read", Self::renew)] {
            let own = Arc::clone(self);
            let thread = thread::Builder::new().name(name.into()).stack_size(STACK);
            running.threads.push(thread.spawn(move || own.repeat(work))?);
        }
        Ok(running)
    }

    fn repeat(&self, work: fn(&Self)) {
        while !self.is_ended.load(Ordering::Relaxed) {
            let seen = *locked(&self.wake.0);
            // The panic is on the standard error already, and all locks ignore it.
            if catch_unwind(AssertUnwindSafe(|| work(self))).is_err() {
                (self.options.log)(Event::Problem("the work on live views stopped, and goes on"));
            }
            let now = locked(&self.wake.0);
            drop(self.wake.1.wait_timeout_while(now, LOOK_AGAIN, |now| *now == seen));
        }
    }

    fn wake_all(&self) {
        *locked(&self.wake.0) += 1;
        self.wake.1.notify_all();
    }

    /// One look of the keeper.
    fn keep(&self) {
        let result = self.look();
        let was_told = self.is_told.swap(result.is_err(), Ordering::Relaxed);
        if let Err(error) = result
            && !was_told
        {
            let text = format!("cannot look at live views: {error:#}");
            (self.options.log)(Event::Problem(&text));
        }
    }

    /// Takes away each page that may not be there, and all pages after an error. It runs also directly
    /// after a change of a person.
    fn look(&self) -> Result<()> {
        let _turn = locked(&self.keeping);
        // A panic is on the standard error already.
        let result = catch_unwind(AssertUnwindSafe(|| self.take_away()))
            .unwrap_or_else(|_| Err(anyhow!("the program has a defect. Its log has the place")));
        if result.is_err() {
            // First this, so that no reading on its way puts a page back.
            *locked(&self.known) = None;
            let _ = self.shelf.sweep(|_| false);
        }
        result
    }

    fn take_away(&self) -> Result<()> {
        let snapshot = self.db.read()?;
        let mut views = self.views.all()?;
        views.retain(|view| view.stopped.is_none() && !view.is_over());
        let mut may = HashMap::new();
        for view in views {
            if let Some(name) = &view.by
                && !(self.options.can_publish)(name)?
            {
                self.views
                    .stop(&view.id, "The token that published it is gone or cannot publish.")?;
                (self.options.log)(Event::Stopped(&view.id));
                continue;
            }
            may.insert(view.id.clone(), view);
        }
        let mut place = locked(&self.known);
        let is_first = place.is_none();
        // An error below leaves the place empty.
        let mut known = place.take().unwrap_or_default();
        known.retain(|id, known| may.get(id).is_some_and(|view| *view == known.view));
        for (id, known) in known.iter_mut().filter(|(_, known)| known.made.is_some()) {
            if *known.catalog == *snapshot.catalog() {
                continue;
            }
            let View { draft, confirmed, .. } = &known.view;
            if let Err(trouble) = Fitting::again(snapshot.catalog(), draft, confirmed) {
                known.made = None;
                known.message = Some(trouble.text().to_owned());
                (self.options.log)(Event::Failed(id));
            }
        }
        self.shelf.sweep(|id| known.get(id).is_some_and(|known| known.made.is_some()))?;
        self.shelf.say_alive()?;
        *place = Some(known);
        if is_first {
            // The readings waited for this.
            self.wake_all();
        }
        Ok(())
    }

    /// Makes all pages that are due, the oldest first.
    fn renew(&self) {
        let Ok(views) = self.views.all() else { return };
        let Ok(snapshot) = self.db.read() else { return };
        let mut due = Vec::new();
        for view in views.into_iter().filter(|view| view.stopped.is_none() && !view.is_over()) {
            let known = locked(&self.known);
            let Some(known) = known.as_ref() else { return };
            let own = known.get(&view.id);
            if own.is_none_or(|own| own.is_due(&view, snapshot.catalog())) {
                due.push((own.map(|own| own.tried), view));
            }
        }
        drop(snapshot);
        due.sort_by_key(|(tried, _)| *tried);
        for (_, view) in due {
            if self.is_ended.load(Ordering::Relaxed) {
                return;
            }
            self.make(&view);
        }
    }

    /// Reads one view, and puts its page on the shelf.
    fn make(&self, view: &View) {
        let tried = SystemTime::now();
        let made = Timestamp::now();
        let read = catch_unwind(AssertUnwindSafe(|| self.read(view, made)));
        let read = read.unwrap_or_else(|_| {
            Err((None, Trouble::Refused("the program has a defect. Its log has the place".into())))
        });
        let took = tried.elapsed().unwrap_or_default() * REST;
        let refresh = Duration::from_secs(u64::from(view.draft.refresh_minutes) * 60);
        let (catalog, page, trouble) = match read {
            Ok((catalog, page, new_names)) => (Some(catalog), Some((page, new_names)), None),
            Err((catalog, trouble)) => (catalog, None, Some(trouble)),
        };
        // It holds the lock of the views, which the keeper also needs before it stops one.
        let work = || {
            let mut known = locked(&self.known);
            let Some(known) = known.as_mut() else { return Ok(()) };
            let own = known.entry(view.id.clone()).or_insert_with(|| Known {
                view: view.clone(),
                catalog: Arc::default(),
                made: None,
                tried,
                pause: Duration::ZERO,
                failures: 0,
                message: None,
                new_names: 0,
            });
            let is_same = own.view == *view;
            (own.view, own.tried) = (view.clone(), tried);
            if let Some(catalog) = catalog {
                own.catalog = catalog;
            }
            if let Some((page, new_names)) = page {
                self.shelf.write(&view.id, &self.label(view, tried, refresh), &page)?;
                (own.made, own.message, own.failures) = (Some(made), None, 0);
                (own.new_names, own.pause) = (new_names, refresh.max(took));
                return Ok(());
            }
            let pause = FIRST_PAUSE.saturating_mul(1 << own.failures.min(6)).min(LONGEST_PAUSE);
            own.pause = pause.max(took);
            own.failures += 1;
            let is_refused = matches!(trouble, Some(Trouble::Refused(_)));
            own.message = trouble.map(|trouble| trouble.text().to_owned());
            let is_late = own.made.is_some_and(|made| {
                let age = Timestamp::now().micros().saturating_sub(made.micros());
                u128::try_from(age).is_ok_and(|age| age >= (refresh + LATE).as_micros())
            });
            if is_refused || is_late || !is_same {
                own.made = None;
                self.shelf.remove(&view.id)?;
                if own.failures == 1 {
                    (self.options.log)(Event::Failed(&view.id));
                }
            }
            Ok(())
        };
        if let Err(error) = self.views.while_same(view, work) {
            (self.options.log)(Event::Problem(&format!("cannot write a page: {error:#}")));
        }
    }

    /// The schema of the reading, the page, and the number of new names.
    fn read(&self, view: &View, made: Timestamp) -> Result<Made, (Option<Arc<Catalog>>, Trouble)> {
        let snapshot = self.db.read().map_err(|error| (None, error.into()))?;
        let catalog = Arc::new(snapshot.catalog().clone());
        let View { draft, confirmed, .. } = view;
        let page = Fitting::again(&catalog, draft, confirmed).and_then(|fitting| {
            let reading =
                fitting.read(&snapshot, draft, Some(&confirmed.groups), &self.limits())?;
            Ok((reading.page(draft, made)?, reading.new_names))
        });
        match page {
            Ok((page, new_names)) => Ok((catalog, page, new_names)),
            Err(trouble) => Err((Some(catalog), trouble)),
        }
    }

    fn limits(&self) -> Limits {
        Limits { memory: self.options.memory, stop: Arc::clone(&self.is_ended) }
    }

    fn label(&self, view: &View, made: SystemTime, refresh: Duration) -> Label {
        let seconds = |at: SystemTime| at.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let late = seconds(made + refresh + LATE);
        // The last day is complete.
        let end = view.last_day.map(|day| u64::try_from(day).unwrap_or(0).saturating_add(1) * DAY);
        Label::new(view.draft.website.clone(), end.map_or(late, |end| late.min(end)))
    }

    /// All views and what they do, the newest first.
    pub fn list(&self) -> Result<Vec<Listed>> {
        let views = self.views.all()?;
        let all = locked(&self.known);
        let listed = |view: View| {
            let own = all.as_ref().and_then(|all| all.get(&view.id)).filter(|own| own.view == view);
            let is_over = view.is_over();
            let state = match own {
                _ if view.stopped.is_some() => State::Stopped,
                _ if is_over => State::Over,
                None => State::Waiting,
                Some(own) if own.made.is_some() => State::Shown,
                Some(_) => State::Failed,
            };
            let day = view.last_day.and_then(|day| Date::from_days(day.into()));
            let is_on = matches!(state, State::Shown | State::Failed);
            Listed {
                id: view.id,
                draft: view.draft,
                last_day: day.map(|day| day.to_string()),
                by: view.by,
                state,
                made: own.filter(|_| is_on).and_then(|own| Some(own.made?.to_string())),
                message: view.stopped.or_else(|| own.and_then(|own| own.message.clone())),
                new_names: own.filter(|_| is_on).map_or(0, |own| own.new_names),
            }
        };
        Ok(views.into_iter().rev().map(listed).collect())
    }

    /// Does what a person asked for. The answer is a [`Preview`], or the name of the view as `id`. `by`
    /// is the name of the token, or `None` for the owner at this computer.
    pub fn act(&self, act: Act, by: Option<String>) -> Result<Json> {
        let id = match act {
            Act::Preview { draft } => return Ok(json!(self.preview(draft)?)),
            Act::Publish(publish) => self.publish(publish, by)?,
            Act::Stop { id } => self.stop(&id).map(|()| id)?,
            Act::Remove { id } => self.remove(&id).map(|()| id)?,
        };
        Ok(json!({ "id": id }))
    }

    /// Reads the numbers of a draft for its owner. Nothing goes out.
    pub fn preview(&self, draft: Draft) -> Result<Preview> {
        let draft = draft.check()?;
        let snapshot = self.db.read()?;
        let preview = Fitting::new(snapshot.catalog(), &draft).and_then(|fitting| {
            let reading = fitting.read(&snapshot, &draft, None, &self.limits())?;
            reading.preview(&draft, fitting)
        });
        preview.map_err(|trouble| anyhow!(trouble.text().to_owned()))
    }

    /// Publishes a draft after its preview. `by` is the name of the token, or `None` for the owner at
    /// this computer. The page is there after the first reading.
    pub fn publish(&self, publish: Publish, by: Option<String>) -> Result<Id> {
        let Publish { id, draft, confirmed, is_public } = publish;
        let draft = draft.check()?;
        if let Some(warning) = draft.warning().filter(|_| !is_public) {
            bail!("the owner must agree to this first: {warning}");
        }
        confirmed.check_size()?;
        let snapshot = self.db.read()?;
        Fitting::again(snapshot.catalog(), &draft, &confirmed)
            .map_err(|trouble| anyhow!(trouble.text().to_owned()))?;
        let (is_new, id) = (id.is_none(), id.map_or_else(Id::new, Ok)?);
        let last_day = draft.days.map(|days| Date::today().days() + i32::from(days));
        let view = View { id: id.clone(), draft, confirmed, last_day, by, stopped: None };
        self.views.put(view, is_new)?;
        self.after_change()?;
        Ok(id)
    }

    /// Stops a view. Its page is gone when this returns.
    pub fn stop(&self, id: &Id) -> Result<()> {
        self.views.stop(id, "Stopped by its owner.")?;
        self.after_change()
    }

    /// Stops a view and forgets it. Its page is gone when this returns.
    pub fn remove(&self, id: &Id) -> Result<()> {
        self.views.remove(id)?;
        self.after_change()
    }

    fn after_change(&self) -> Result<()> {
        let result = self.look();
        self.wake_all();
        ensure!(
            result.is_ok(),
            "the change is saved, but a page can still be there for a few seconds: {:#}",
            result.err().unwrap_or_else(|| anyhow!("unknown"))
        );
        Ok(())
    }
}

type Made = (Arc<Catalog>, String, usize);

impl View {
    fn is_over(&self) -> bool {
        self.last_day.is_some_and(|day| day < Date::today().days())
    }
}
