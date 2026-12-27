//! `lobster frames`: live charts in the pages of other websites, only on this computer.
//!
//! This is a program of its own. It is off until the owner starts it, listens only on the addresses
//! of this computer, and has no option for another one. It reads the database through `lobster serve`
//! with one token for each frame, and it cannot write.
//!
//! 1. An app writes a [`prepared`] file. It publishes nothing.
//! 2. `lobster frames publish` checks it, shows it, asks, and saves a [`definition`].
//! 3. The server of the website swaps its key for a pass at a private socket, see [`door`]. The page
//!    of the frame swaps the pass for a session, see [`passes`].
//! 4. The [`page`] draws the [`results`], asks again, and clears itself when the frame stops.

mod api;
pub(crate) mod clock;
pub(crate) mod commands;
mod definition;
mod door;
pub(crate) mod drawn;
pub(crate) mod kept;
mod page;
mod passes;
pub(crate) mod pause;
pub(crate) mod prepared;
pub(crate) mod reader;
pub(crate) mod results;
pub(crate) mod store;
#[cfg(test)]
mod tests;
pub(crate) mod trouble;
mod watch;
pub(crate) mod website;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::Subcommand;

use crate::log;
use crate::serve::socket::Socket;
use crate::serve::stop_signal;
use crate::term::line;
use crate::web::listen;
use crate::web::memory::Memory;
use crate::web::ports::Ports;
use crate::web::user;
use api::App;
use commands::Origin;
use definition::Folder;

/// The time between two looks at old passes, old results and stopped frames.
const LOOK_AGAIN: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 5_000 });
/// For the requests and answers that are in the memory at one time.
pub(crate) const MEMORY: usize = 1 << 30;

#[derive(clap::Args)]
pub struct Place {
    /// The private folder with the frames. Without it: .lobster/frames in your home folder
    #[arg(long)]
    folder: Option<PathBuf>,
}

impl Place {
    fn path(&self) -> Result<PathBuf> {
        match &self.folder {
            Some(folder) => Ok(folder.clone()),
            None => Ok(home()?.join(".lobster").join("frames")),
        }
    }

    fn open(&self) -> Result<Folder> {
        Folder::open(&self.path()?)
    }
}

pub(crate) fn home() -> Result<PathBuf> {
    std::env::home_dir().context("there is no home folder. Use --folder")
}

#[derive(Subcommand)]
pub enum Command {
    /// Show the published frames to the pages of their websites. Only on this computer
    Start {
        /// The port. The program always uses both 127.0.0.1 and `::1`
        #[arg(long, default_value_t = 7710, value_parser = clap::value_parser!(u16).range(1024..))]
        port: u16,
        #[command(flatten)]
        place: Place,
    },
    /// Check a prepared file, show what other people will see, and publish it after a question
    Publish {
        /// The name of the file without .json, here or in your folder for downloads
        name: String,
        #[command(flatten)]
        from: Origin,
        #[command(flatten)]
        place: Place,
    },
    /// Show all frames
    List {
        #[command(flatten)]
        place: Place,
    },
    /// Read the numbers of a frame now, or show why there are none
    Test {
        id: String,
        #[command(flatten)]
        place: Place,
    },
    /// Show something else in a frame. All open pages end
    Change {
        id: String,
        /// The name of a new prepared file without .json
        name: String,
        #[command(flatten)]
        from: Origin,
        #[command(flatten)]
        place: Place,
    },
    /// Stop a frame for ever, and remove its key and its copy of the token
    Stop {
        id: String,
        #[command(flatten)]
        place: Place,
    },
    /// Make a new key for the server of the website. The old one ends at once
    ReplaceKey {
        id: String,
        #[command(flatten)]
        place: Place,
    },
}

pub fn run(command: Command) -> Result<()> {
    run_after(user::check_start, command)
}

/// The look at the user comes before all others, so root opens no file and no port.
fn run_after(check_user: impl FnOnce() -> Result<()>, command: Command) -> Result<()> {
    check_user()?;
    let ask = &mut commands::ask_terminal;
    let downloads = home().ok().map(|home| home.join("Downloads"));
    let downloads = downloads.as_deref();
    match command {
        Command::Start { port, place } => start(port, place.open()?),
        Command::Publish { name, from, place } => {
            commands::publish(&place.open()?, &name, downloads, from, ask).map(drop)
        }
        Command::List { place } => commands::list(&place.open()?),
        Command::Test { id, place } => commands::test(&Folder::existing(&place.path()?)?, &id),
        Command::Change { id, name, from, place } => {
            commands::change(&place.open()?, &id, &name, downloads, from, ask)
        }
        Command::Stop { id, place } => commands::stop(&place.open()?, &id),
        Command::ReplaceKey { id, place } => commands::replace_key(&place.open()?, &id, ask),
    }
}

fn start(port: u16, folder: Folder) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .max_blocking_threads(16)
        .build()?;
    let result = runtime.block_on(async {
        // It also keeps a second program away from this folder.
        let socket = Socket::new(folder.path()).await?;
        let ports = Ports::open(port)?;
        let app = Arc::new(App::new(folder.clone(), ports.port(), Memory::new(MEMORY)));
        line(format_args!("the frames are at {}, only on this computer", app.origin()))?;
        line(format_args!(
            "the server of your website gets its passes at {}",
            socket.path().display()
        ))?;
        serve(ports, socket, &app, folder, stop_signal()).await
    });
    runtime.shutdown_timeout(Duration::from_secs(1));
    log::flush();
    result
}

async fn serve(
    ports: Ports,
    socket: Socket,
    app: &Arc<App>,
    folder: Folder,
    stop: impl Future<Output = ()>,
) -> Result<()> {
    let look = tokio::spawn(look(Arc::clone(app), folder));
    let own = Arc::clone(app);
    let passes = listen::run_socket(socket, move |request| door::answer(Arc::clone(&own), request));
    let mut failure = None;
    // Without its socket, the program is of no use, so it stops.
    let stop = async {
        tokio::select! {
            () = stop => {}
            error = passes => failure = Some(error),
        }
    };
    let result = listen::run(ports, None, app, stop).await;
    look.abort();
    failure.map_or(result, Err)
}

/// Removes what is over, and checks the tokens of stored results.
async fn look(app: Arc<App>, folder: Folder) {
    loop {
        app.watch.look(&folder);
        app.passes.sweep(clock::Moment::now());
        app.end_stopped();
        for (id, definition) in app.results.sweep() {
            // One server that does not answer must not stop the checks of other frames.
            let results = Arc::clone(&app.results);
            tokio::spawn(async move { results.check(&id, &definition).await });
        }
        tokio::time::sleep(LOOK_AGAIN).await;
    }
}
