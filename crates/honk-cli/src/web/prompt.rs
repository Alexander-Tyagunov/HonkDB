//! Asks for a password on the terminal, and does not show it.

use anyhow::{Result, bail};
use zeroize::Zeroizing;

/// Asks two times for the same password.
pub fn new_password() -> Result<Zeroizing<String>> {
    let texts = ["Password", "The same password again"];
    let [first, second] = hidden(texts, "Use --from FILE, or --from - for the standard input")?;
    if *first != *second {
        bail!("the two passwords are different");
    }
    Ok(first)
}

/// Asks for one secret text. `other` tells how to give it without a terminal.
pub fn secret(text: &str, other: &str) -> Result<Zeroizing<String>> {
    let [text] = hidden([text], other)?;
    Ok(text)
}

/// The same for a process whose standard input belongs to another process, see [`crate::web_view`].
#[cfg(windows)]
pub fn secret_at_terminal(text: &str, other: &str) -> Result<Zeroizing<String>> {
    if !crate::console::has_terminal() {
        bail!("there is no terminal. {other}");
    }
    let [text] = windows::ask([text])?;
    Ok(text)
}

#[cfg(windows)]
fn hidden<const N: usize>(texts: [&str; N], other: &str) -> Result<[Zeroizing<String>; N]> {
    use std::io::{self, IsTerminal};

    if !io::stdin().is_terminal() {
        bail!("there is no terminal. {other}");
    }
    windows::ask(texts)
}

/// The same for a process whose standard input belongs to another process, see [`crate::web_view`].
#[cfg(unix)]
pub fn secret_at_terminal(text: &str, other: &str) -> Result<Zeroizing<String>> {
    let Ok(terminal) = std::fs::File::open("/dev/tty") else {
        bail!("there is no terminal. {other}");
    };
    let [text] = ask(terminal, [text])?;
    Ok(text)
}

#[cfg(unix)]
fn hidden<const N: usize>(texts: [&str; N], other: &str) -> Result<[Zeroizing<String>; N]> {
    use std::io::{self, IsTerminal};
    use std::os::fd::AsFd;

    if !io::stdin().is_terminal() {
        bail!("there is no terminal. {other}");
    }
    ask(io::stdin().as_fd().try_clone_to_owned()?.into(), texts)
}

#[cfg(unix)]
fn ask<const N: usize>(from: std::fs::File, texts: [&str; N]) -> Result<[Zeroizing<String>; N]> {
    let from = std::sync::Arc::new(from);
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async {
        // From now on, a signal does not end the program before the terminal is as usual.
        let stop = terminal::stop()?;
        tokio::pin!(stop);
        let _hidden = terminal::Hidden::new(&from)?;
        let mut lines = std::array::from_fn(|_| Zeroizing::new(String::new()));
        for (text, line) in texts.iter().zip(&mut lines) {
            *line = tokio::select! {
                line = terminal::read_line(&from, text) => line?,
                () = &mut stop => bail!("stopped, nothing changed"),
            };
        }
        Ok(lines)
    })
}

/// The line editor of the shell shows a star for each character. It can leave copies of the text in the memory
/// of this process.
#[cfg(windows)]
mod windows {
    use std::borrow::Cow;

    use anyhow::{Result, bail};
    use rustyline::completion::Completer;
    use rustyline::error::ReadlineError;
    use rustyline::highlight::{CmdKind, Highlighter};
    use rustyline::hint::Hinter;
    use rustyline::history::DefaultHistory;
    use rustyline::validate::Validator;
    use rustyline::{Behavior, ColorMode, Config, Editor, Helper};
    use zeroize::Zeroizing;

    struct Stars;

    impl Completer for Stars {
        type Candidate = String;
    }

    impl Hinter for Stars {
        type Hint = String;
    }

    impl Validator for Stars {}

    impl Helper for Stars {}

    impl Highlighter for Stars {
        fn highlight<'l>(&self, line: &'l str, _: usize) -> Cow<'l, str> {
            "*".repeat(line.chars().count()).into()
        }

        fn highlight_char(&self, _: &str, _: usize, _: CmdKind) -> bool {
            true
        }
    }

    pub fn ask<const N: usize>(texts: [&str; N]) -> Result<[Zeroizing<String>; N]> {
        let config = Config::builder()
            .auto_add_history(false)
            .color_mode(ColorMode::Forced)
            // Not the standard input, which can belong to another program.
            .behavior(Behavior::PreferTerm)
            .build();
        let mut editor = Editor::<Stars, DefaultHistory>::with_config(config)?;
        editor.set_helper(Some(Stars));
        let mut lines = std::array::from_fn(|_| Zeroizing::new(String::new()));
        for (text, line) in texts.iter().zip(&mut lines) {
            match editor.readline(&format!("{text}: ")) {
                Ok(text) => *line = Zeroizing::new(text),
                Err(ReadlineError::Interrupted | ReadlineError::Eof) => {
                    bail!("stopped, nothing changed")
                }
                Err(error) => return Err(error.into()),
            }
        }
        Ok(lines)
    }
}

#[cfg(unix)]
mod terminal {
    use std::fs::File;
    use std::io::{self, ErrorKind, Read};
    use std::sync::Arc;

    use anyhow::{Context, Result};
    use rustix::process::Signal;
    use rustix::termios::{LocalModes, OptionalActions, Termios, tcgetattr, tcsetattr};
    use tokio::signal::unix::{SignalKind, signal};
    use zeroize::Zeroizing;

    /// More bytes are not a password.
    const MOST: usize = 4096;

    /// The terminal shows no typed text until the drop.
    pub struct Hidden {
        terminal: Arc<File>,
        usual: Termios,
    }

    impl Hidden {
        pub fn new(terminal: &Arc<File>) -> io::Result<Self> {
            let usual = tcgetattr(terminal)?;
            let mut hidden = usual.clone();
            hidden.local_modes.remove(LocalModes::ECHO);
            hidden.local_modes.insert(LocalModes::ECHONL);
            let result = Self { terminal: Arc::clone(terminal), usual };
            tcsetattr(terminal, OptionalActions::Flush, &hidden)?;
            Ok(result)
        }
    }

    impl Drop for Hidden {
        fn drop(&mut self) {
            // `Flush` also throws away a half of a password, which the shell would get.
            let _ = tcsetattr(&self.terminal, OptionalActions::Flush, &self.usual);
        }
    }

    /// Waits for a signal that ends the program. Ctrl-Z does nothing here: the shell would come back
    /// with a terminal that does not show typed text.
    pub fn stop() -> io::Result<impl Future<Output = ()>> {
        let mut pause = signal(SignalKind::from_raw(Signal::TSTP.as_raw()))?;
        let mut all = [
            signal(SignalKind::interrupt())?,
            signal(SignalKind::quit())?,
            signal(SignalKind::terminate())?,
            signal(SignalKind::hangup())?,
        ];
        Ok(async move {
            let [interrupt, quit, terminate, hangup] = &mut all;
            loop {
                tokio::select! {
                    _ = pause.recv() => {}
                    _ = interrupt.recv() => return,
                    _ = quit.recv() => return,
                    _ = terminate.recv() => return,
                    _ = hangup.recv() => return,
                }
            }
        })
    }

    pub async fn read_line(terminal: &Arc<File>, text: &str) -> Result<Zeroizing<String>> {
        eprint!("{text}: ");
        let terminal = Arc::clone(terminal);
        let (send, receive) = tokio::sync::oneshot::channel();
        // Not a thread of the runtime: its end would wait for this one after a signal.
        std::thread::spawn(move || {
            let _ = send.send(line(&terminal));
        });
        receive.await?
    }

    /// Without a buffer, which would keep the secret.
    fn line(mut terminal: &File) -> Result<Zeroizing<String>> {
        let mut line = Zeroizing::new(Vec::with_capacity(MOST));
        let mut byte = Zeroizing::new([0]);
        while line.len() < MOST {
            match terminal.read(&mut *byte) {
                Ok(0) => break,
                Ok(_) if byte[0] == b'\n' => break,
                Ok(_) => line.push(byte[0]),
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(error.into()),
            }
        }
        while line.ends_with(b"\r") {
            line.pop();
        }
        let text = std::str::from_utf8(&line).ok().context("this is not a text")?;
        Ok(Zeroizing::new(text.to_owned()))
    }
}
