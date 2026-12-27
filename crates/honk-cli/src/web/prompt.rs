//! Asks for a password on the terminal, and does not show it.

use anyhow::{Result, bail};
use zeroize::Zeroizing;

#[cfg(not(unix))]
pub fn new_password() -> Result<Zeroizing<String>> {
    bail!("use --from FILE, or --from - for the standard input")
}

/// Asks two times for the same password.
#[cfg(unix)]
pub fn new_password() -> Result<Zeroizing<String>> {
    let texts = ["Password", "The same password again"];
    let [first, second] = hidden(texts, "Use --from FILE, or --from - for the standard input")?;
    if *first != *second {
        bail!("the two passwords are different");
    }
    Ok(first)
}

/// Asks for one secret text. `other` tells how to give it without a terminal.
#[cfg(unix)]
pub fn secret(text: &str, other: &str) -> Result<Zeroizing<String>> {
    let [text] = hidden([text], other)?;
    Ok(text)
}

#[cfg(unix)]
fn hidden<const N: usize>(texts: [&str; N], other: &str) -> Result<[Zeroizing<String>; N]> {
    use std::io::{self, IsTerminal};

    if !io::stdin().is_terminal() {
        bail!("there is no terminal. {other}");
    }
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async {
        // From now on, a signal does not end the program before the terminal is as usual.
        let stop = terminal::stop()?;
        tokio::pin!(stop);
        let _hidden = terminal::Hidden::new()?;
        let mut lines = std::array::from_fn(|_| Zeroizing::new(String::new()));
        for (text, line) in texts.iter().zip(&mut lines) {
            *line = tokio::select! {
                line = terminal::read_line(text) => line?,
                () = &mut stop => bail!("stopped, nothing changed"),
            };
        }
        Ok(lines)
    })
}

#[cfg(unix)]
mod terminal {
    use std::io::{self, BufRead, Read};

    use anyhow::Result;
    use rustix::process::Signal;
    use rustix::termios::{LocalModes, OptionalActions, Termios, tcgetattr, tcsetattr};
    use tokio::signal::unix::{SignalKind, signal};
    use zeroize::Zeroizing;

    /// More bytes are not a password.
    const MOST: u64 = 4096;

    /// The terminal shows no typed text until the drop.
    pub struct Hidden {
        usual: Termios,
    }

    impl Hidden {
        pub fn new() -> io::Result<Self> {
            let usual = tcgetattr(io::stdin())?;
            let mut hidden = usual.clone();
            hidden.local_modes.remove(LocalModes::ECHO);
            hidden.local_modes.insert(LocalModes::ECHONL);
            let result = Self { usual };
            tcsetattr(io::stdin(), OptionalActions::Flush, &hidden)?;
            Ok(result)
        }
    }

    impl Drop for Hidden {
        fn drop(&mut self) {
            // `Flush` also throws away a half of a password, which the shell would get.
            let _ = tcsetattr(io::stdin(), OptionalActions::Flush, &self.usual);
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

    pub async fn read_line(text: &str) -> Result<Zeroizing<String>> {
        eprint!("{text}: ");
        let (send, receive) = tokio::sync::oneshot::channel();
        // Not a thread of the runtime: its end would wait for this one after a signal.
        std::thread::spawn(move || {
            let mut line = Zeroizing::new(String::with_capacity(MOST as usize));
            let read = io::stdin().lock().take(MOST).read_line(&mut line);
            while line.ends_with(['\r', '\n']) {
                line.pop();
            }
            let _ = send.send(read.map(|_| line));
        });
        Ok(receive.await??)
    }
}
