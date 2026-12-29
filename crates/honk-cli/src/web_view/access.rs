//! A new user on a server whose owner has no token yet, for the start page. Another process of this program does it, see
//! [`crate::remote::link`], so that a person can stop it.

use std::process::Stdio;

use anyhow::{Context, Result, bail};
use honk_connections::errors::Errors;
use honk_connections::place::is_token;
use honk_connections::program::app_link;
use honk_connections::text::sentence;
use honk_connections::{Place, hex};
use serde_json::Value as Json;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use zeroize::Zeroizing;

use crate::web::home::saved::Refusal;

/// The most bytes of an answer.
const MOST_LINE: u64 = 64 << 10;

/// The fingerprint of a new computer, when nobody has to compare it.
pub fn proved_key(place: &Place, refusal: &Refusal) -> Option<String> {
    let key = refusal.unknown.as_ref()?["computer"]["fingerprint"].as_str()?;
    place.proves_computer().then(|| key.to_owned())
}

/// Adds the user, and returns its token. The outer error is one of this program.
pub async fn make(
    place: &Place,
    secret: &str,
    trust: Option<&str>,
    user: &str,
) -> Result<Result<Zeroizing<String>, Refusal>> {
    let made = run(place, secret, trust, user).await?;
    match made {
        Err(refusal) => match proved_key(place, &refusal) {
            Some(key) => run(place, secret, Some(&key), user).await,
            None => Ok(Err(refusal)),
        },
        made => Ok(made),
    }
}

async fn run(
    place: &Place,
    secret: &str,
    trust: Option<&str>,
    user: &str,
) -> Result<Result<Zeroizing<String>, Refusal>> {
    let command = match app_link(&std::env::current_exe()?, place, trust, Some(user)) {
        Ok(command) => command,
        Err(text) => return Ok(Err(Refusal { text, unknown: None })),
    };
    let mut command = Command::from(command);
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let mut child = command.spawn().context("cannot start this program again")?;
    let mut input = child.stdin.take().context("no input")?;
    let errors = child.stderr.take().context("no output for errors")?;
    #[cfg(unix)]
    let errors = std::fs::File::from(errors.into_owned_fd()?);
    #[cfg(windows)]
    let errors = std::fs::File::from(errors.into_owned_handle()?);
    let errors = Errors::read(errors);
    let mut line = Zeroizing::new(String::with_capacity(2 * secret.len() + 32));
    for part in ["{\"token\":\"\",\"secret\":\"", &hex(secret.as_bytes()), "\"}\n"] {
        line.push_str(part);
    }
    // When this fails, the answer of the process has the reason. The input stays open, because its end stops the process.
    let _ = input.write_all(line.as_bytes()).await;
    let _ = input.flush().await;
    let mut output = BufReader::new(child.stdout.take().context("no output")?);
    let text = loop {
        let mut line = Zeroizing::new(Vec::with_capacity(MOST_LINE as usize));
        if (&mut output).take(MOST_LINE).read_until(b'\n', &mut line).await? == 0 {
            break "There is no connection.".to_owned();
        }
        let mut head: Json = serde_json::from_slice(&line).context("the process gave no answer")?;
        if let Some(text) = head["ended"].as_str() {
            let text = sentence(text);
            let unknown = Some(head["unknown"].take()).filter(|unknown| !unknown.is_null());
            if unknown.is_some() {
                return Ok(Err(Refusal { text, unknown }));
            }
            break text;
        }
        if let Json::String(token) = head["token"].take() {
            let token = Zeroizing::new(token);
            if !is_token(&token) {
                bail!("the server gave no token");
            }
            drop(input);
            let _ = child.wait().await;
            return Ok(Ok(token));
        }
        // The first line has the version of the program, which is this one.
    };
    let text = tokio::task::spawn_blocking(move || errors.add_to(text)).await?;
    Ok(Err(Refusal { text, unknown: None }))
}
