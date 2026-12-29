//! The web app here, for a database server that is not in this process.
//!
//! A token of that server would work also after this program, so it is only in the memory, and no form of it is in the
//! folder. The password on the start page opens nothing after the end of this process.

use std::io::{self, Write};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::json;
use zeroize::Zeroizing;

use super::{Args, NAME, hangup, input_end, show, start_page, tell};
use crate::remote::address::{Address, Here};
use crate::remote::asks::Asks;
use crate::remote::client::{self, Access, Client};
use crate::remote::reach::Reached;
use crate::remote::tunnel::{Questions, Tunnel};
use crate::remote::{PORT, Place};
use crate::token::{hex, new_secret, random};
use crate::web::accounts::Accounts;
use crate::web::identity::Server;
use crate::web::secret::ServerToken;
use crate::{log, serve, web};

/// The connection to the server, and the one account of the web app.
struct There {
    tunnel: Option<Tunnel>,
    server: Server,
    accounts: Accounts,
    name: String,
    password: Zeroizing<String>,
    /// For the person.
    host: String,
    /// The SHA-256 of the certificate, for the next time.
    known: Option<String>,
    /// On Windows, each connection starts `ssh`, which can ask again.
    _asks: Option<Asks>,
}

/// A database from the key ring has no token here until the start page gives it for a session.
pub fn serve_remote(args: &Args, place: Place, is_told: &mut bool) -> Result<()> {
    web::refuse_root()?;
    let entry = if args.among.is_some() { client::joined(&place)? } else { None };
    let password = Zeroizing::new(hex(&random::<16>()?));
    let host = place.address.name();
    let (tunnel, server, accounts, name) = if let Some(entry) = entry {
        let certificate = client::certificate_of(&entry, &place)?;
        let (tunnel, server) = client::connect(&place, certificate, Questions::Terminal)?;
        let name = entry.of.name.unwrap_or_else(|| NAME.into());
        // The account only gives the session a name. No server knows this token.
        let token =
            ServerToken::new(Zeroizing::new(new_secret()?)).context("cannot make a token")?;
        (tunnel, server, Accounts::held(&name, &token, &password)?, name)
    } else {
        let Access { tunnel, server, token, .. } = open_with_token(args, place)?;
        (tunnel, server, Accounts::held(NAME, &token, &password)?, NAME.into())
    };
    let known = None;
    let there = There { tunnel, server, accounts, name, password, host, known, _asks: None };
    there.serve(args, is_told)
}

/// A connection that the start page made. The server gives no more than the role `write`, also to an admin.
pub fn serve_reached(
    args: &Args,
    reached: Reached,
    token: ServerToken,
    host: String,
    is_told: &mut bool,
) -> Result<()> {
    let Reached { tunnel, server, known, asks } = reached;
    let address = Address::Here(Here { port: PORT, has_tls: true });
    let access = Access { tunnel, server, token, address, signer: None, login: None };
    let mut client = Client::for_pages(access)?;
    client.check_role("A browser")?;
    let Access { tunnel, server, token, .. } = client.into_access();
    let password = Zeroizing::new(hex(&random::<16>()?));
    let accounts = Accounts::held(NAME, &token, &password)?;
    let name = NAME.into();
    There { tunnel, server, accounts, name, password, host, known, _asks: asks }
        .serve(args, is_told)
}

impl There {
    fn serve(self, args: &Args, is_told: &mut bool) -> Result<()> {
        let Self { mut tunnel, server, accounts, name, password, host, known, _asks } = self;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .max_blocking_threads(web::BLOCKING_THREADS)
            .build()?;
        let folder = tunnel.as_ref().map(|tunnel| tunnel.folder.to_path_buf());
        let mut is_lost = false;
        let result = runtime.block_on(async {
            // Before the person or a program knows the address, so no early signal leaves the folder there.
            let (signal, hangup) = (serve::stop_signal(), hangup());
            let show = |address: String| {
                if args.among.is_some() {
                    *is_told = true;
                    return tell(
                        &json!({ "ok": true, "link": address, "folder": folder, "known": known }),
                    );
                }
                let folder = folder.as_deref().context("there is no connection of ssh")?;
                let start = start_page(folder, &address, &password)?;
                if !args.app {
                    writeln!(io::stdout(), "Connected to {host}.")?;
                }
                show(args, is_told, &start, &address, &password)
            };
            let lost = async {
                match &mut tunnel {
                    Some(tunnel) => tunnel.end().await,
                    None => std::future::pending().await,
                }
            };
            let stop = async {
                tokio::select! {
                    () = signal => {}
                    () = hangup => {}
                    () = input_end(), if args.is_for_program() => {}
                    () = lost => is_lost = true,
                }
            };
            web::run_here(
                accounts,
                server,
                args.led(name, &password, None),
                args.among(),
                show,
                stop,
            )
            .await
        });
        runtime.shutdown_timeout(Duration::from_secs(1));
        log::flush();
        // A person starts it again. Nothing connects by itself, and no change goes out a second time.
        match tunnel {
            Some(tunnel) if is_lost => Err(tunnel.lost()),
            _ => result,
        }
    }
}

/// Asks for the token, and looks if a page in a browser can use it.
fn open_with_token(args: &Args, place: Place) -> Result<Access> {
    place.needs_ssh()?;
    if args.app && args.among.is_none() && place.token_file.is_none() {
        bail!("--app with ssh:// needs --token-file, because it asks nothing");
    }
    // Among several, the standard input has the messages of the start page.
    let access =
        if args.among.is_some() { Access::open_at_terminal(place)? } else { Access::open(place)? };
    let mut client = Client::new(access)?;
    client.check_role("A browser")?;
    Ok(client.into_access())
}
