//! Sign-in, new proofs, and all that needs a password.

use std::sync::Arc;

use hyper::StatusCode;
use hyper::header::HeaderMap;
use serde::Deserialize;
use serde_json::{Value as Json, json};

use super::accounts::{self, Change};
use super::api::{App, broken, defect, no_server, not_valid, parse};
use super::errors;
use super::guard::{is_from_other, origin};
use super::home::message::{Hidden, is_secret};
use super::password;
use super::proofs::Signature;
use super::route::{Reply, Step};
use super::secret::{Password, ServerToken};
use super::sessions::{Signed, session_value};
use super::throttle::{Who, browser_of, known_browser};
use super::upstream::Call;
use crate::log;
use crate::token::{hash, random, unhex};

const WRONG: &str = "The name or the password is not correct.";

impl App {
    pub async fn sign_in(&self, headers: &HeaderMap, body: &[u8]) -> Step<Reply> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            name: String,
            password: Password,
            /// The public key of the browser: a point of the curve P-256.
            browser: String,
        }
        let Args { name, password, browser } = parse(body)?;
        let public = unhex(&browser).filter(|key| key.len() == 65).ok_or_else(not_valid)?;
        let name = accounts::plain(&name);
        // No account can have these, so this answer says nothing about the accounts.
        if name.is_empty() || name.len() > 64 || password.len() > password::MOST {
            return Err(Reply::error(StatusCode::UNAUTHORIZED, WRONG));
        }
        let key = self.accounts.browser_key().map_err(|error| defect(&error))?;
        let cookie = self.site.browser(headers).filter(|_| !key.is_empty());
        let (who, lane) = match cookie.and_then(|cookie| browser_of(&key, &name, cookie)) {
            Some(id) => (Who::Browser(id), &self.known),
            None => (Who::Name(name.clone()), &self.strangers),
        };
        let (accounts, asked) = (Arc::clone(&self.accounts), name.clone());
        let work = move || {
            let opened = accounts.open(&asked, &password)?;
            if let Some((version, token)) = &opened
                && let Err(error) = accounts.tidy(&asked, version, token)
            {
                log::error(&format!("an old token of an account is still valid: {error:#}"));
            }
            anyhow::Ok(opened)
        };
        let opened = lane.check(&self.throttle, &who, work).await?;
        let Some((version, token)) = opened.map_err(|error| defect(&error))? else {
            return Err(Reply::error(StatusCode::UNAUTHORIZED, WRONG));
        };
        self.throttle.succeed(&who);
        let rights = self.look(&token).await?;
        let issued = self.sessions.start(&name, version, rights, token, public, None);
        let issued = issued.map_err(|error| defect(&error))?;
        let id = random::<16>().map_err(|error| defect(&error))?;
        let session = session_value(&issued.cookie);
        let body = json!({ "name": name, "proof": issued.proof, "session": session });
        let mut reply = Reply::json(&body);
        reply.cookies.extend(self.site.session_cookie(&issued.cookie));
        reply.cookies.extend(self.site.browser_cookie(&known_browser(&key, &name, &id)));
        Ok(reply)
    }

    /// Starts a session for a page with a code from the start page. Each reason for a refusal has the same
    /// answer.
    pub async fn enter(&self, body: &[u8]) -> Step<Reply> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            code: String,
            secret: String,
            browser: String,
        }
        let refused = || Reply::error(StatusCode::UNAUTHORIZED, "This page did not get a sign-in.");
        let Args { code, secret, browser } = parse(body)?;
        let public = unhex(&browser).filter(|key| key.len() == 65).ok_or_else(not_valid)?;
        if !is_secret(&code) || !is_secret(&secret) {
            return Err(not_valid());
        }
        let link = self.link.as_ref().ok_or_else(refused)?;
        let given = link.take(code, secret).await.ok_or_else(refused)?;
        let (version, token) = match &given.token {
            // The start page opened the key ring, and the account here is only a name.
            Some(Hidden(token)) => {
                let version = self.accounts.version(&link.name).map_err(|error| defect(&error))?;
                version.zip(ServerToken::new(token.clone())).ok_or_else(refused)?
            }
            None => {
                let who = Who::Browser(given.sign_in.clone());
                let (accounts, own) = (Arc::clone(&self.accounts), Arc::clone(link));
                let work = move || accounts.open(&own.name, &own.password);
                let opened = self.known.check(&self.throttle, &who, work).await?;
                self.throttle.succeed(&who);
                opened.map_err(|error| defect(&error))?.ok_or_else(refused)?
            }
        };
        let rights = self.look(&token).await?;
        let start =
            || self.sessions.start(&link.name, version, rights, token, public, Some(&given));
        // The person can have signed out in the meantime.
        let issued = link.start(&given, start).ok_or_else(refused)?;
        let issued = issued.map_err(|error| defect(&error))?;
        let session = session_value(&issued.cookie);
        let body = json!({ "name": link.name, "proof": issued.proof, "session": session });
        let mut reply = Reply::json(&body);
        reply.cookies.extend(self.site.session_cookie(&issued.cookie));
        Ok(reply)
    }

    /// The address of the start page, or `null` when this page asks for the password itself. The start page
    /// must answer now: after its end, another program can have its port, and show a false sign-in.
    pub async fn home(&self) -> Step<Reply> {
        let Some(link) = &self.link else {
            return Ok(Reply::json(&json!({ "home": null, "here": 0 })));
        };
        let found = link.home().await;
        let (home, here) = found.ok_or_else(|| {
            let message = "The start page does not answer. Try again.";
            Reply::error(StatusCode::BAD_GATEWAY, message)
        })?;
        Ok(Reply::json(&json!({ "home": home, "here": here })))
    }

    /// A page starts with this request, and an open page asks with it if its session is over. Each
    /// reason for the end has the same answer.
    ///
    /// The answer names the session of the cookie. A page with the data of another one must see that,
    /// so this is no error, and the page decides.
    ///
    /// Without a session, the browser removes old keys, and workers from another program that had
    /// this port. Another page with a session is not concerned: it has the same cookie, so there is a
    /// session.
    pub async fn challenge(&self, headers: &HeaderMap) -> Step<Reply> {
        let over = || Reply { clears: true, ..Reply::signed_out() };
        let cookie = self.site.session(headers).ok_or_else(over)?;
        let signed = self.sessions.peek(cookie).ok_or_else(over)?;
        if let Err(reply) = self.keep(&signed).await {
            return Err(if reply.status == StatusCode::UNAUTHORIZED { over() } else { reply });
        }
        // The session can end during the look at the database server.
        let text = self.sessions.challenge(cookie).map_err(|error| defect(&error))?;
        let session = session_value(cookie);
        let mut body = json!({ "challenge": text.ok_or_else(over)?, "session": session });
        if signed.sign_in.is_some() {
            // A use of another database counts here too, and the page cannot see it. Not later than the real one.
            body["idle"] = (signed.idle.as_secs() + 1).into();
        }
        Ok(Reply::json(&body))
    }

    /// Ends a session when its account, its token or the rights of the token changed after the
    /// sign-in. An error of the database server says nothing about them, so it ends no session.
    pub async fn keep(&self, signed: &Signed) -> Step<()> {
        let version = self.accounts.version(&signed.name).map_err(|error| defect(&error))?;
        let mut is_good = version.as_ref() == Some(&signed.version);
        if is_good && signed.needs_look {
            let asked = self.sessions.now();
            is_good = match self.look(&signed.token).await {
                Ok(rights) => rights == signed.rights,
                Err(reply) if reply.status == StatusCode::UNAUTHORIZED => false,
                Err(reply) => return Err(reply),
            };
            if is_good {
                self.sessions.looked(&signed.id, asked);
            }
        }
        if is_good {
            return Ok(());
        }
        self.sessions.end(&signed.id);
        Err(Reply::signed_out())
    }

    /// Says who is signed in, and since when, so that the page knows the last end of its session.
    ///
    /// The page keeps the text of a query for the next sign-in of the same account. A name is not
    /// sufficient for this: somebody can remove an account and make a new one with its name. The
    /// version of an account is random and new for each account and each password, also in old files.
    /// It is not the salt. The page gets only its SHA-256, with a text that nothing else uses.
    pub fn describe(signed: &Signed) -> Reply {
        let account = hash(&format!("honk web account id v1\0{}", signed.version));
        // Not later than the real start.
        let age = signed.age.as_secs() + 1;
        let is_led = signed.sign_in.is_some();
        Reply::json(&json!({ "name": signed.name, "account": account, "age": age, "home": is_led }))
    }

    /// Gives a new proof to a page that signed the challenge. A page that names another session gets
    /// none: its data is from another person, or from an earlier sign-in.
    pub fn resume(&self, headers: &HeaderMap, body: &[u8]) -> Step<Reply> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            challenge: String,
            signature: String,
        }
        let Args { challenge, signature } = parse(body)?;
        let signature = unhex(&signature).ok_or_else(not_valid)?;
        let cookie = self.site.session(headers).ok_or_else(Reply::signed_out)?;
        let session = session_value(cookie);
        if is_from_other(headers, &session) {
            return Err(Reply::signed_out());
        }
        let proof = {
            let origin = origin(headers);
            let signed = Signature { origin, challenge: &challenge, signature: &signature };
            self.sessions.resume(cookie, &signed)
        };
        let proof = proof.map_err(|error| defect(&error))?.ok_or_else(Reply::signed_out)?;
        Ok(Reply::json(&json!({ "proof": proof, "session": session })))
    }

    /// Asks the server if a token is good, and returns what the server says about its rights. Refuses
    /// a token of an admin.
    async fn look(&self, token: &ServerToken) -> Step<String> {
        #[derive(Deserialize)]
        struct Info {
            token: Json,
        }
        let answer =
            self.upstream.send(Call::Info, token, b"", self.memory.room(0), &|| true).await;
        let answer = answer.map_err(|error| no_server(&error))?.ok_or_else(Reply::signed_out)?;
        let refuse = |message| Err(Reply::error(StatusCode::UNAUTHORIZED, message));
        match answer.status {
            StatusCode::OK => {}
            StatusCode::UNAUTHORIZED => {
                return refuse("The database server does not accept this account any more.");
            }
            _ => return Err(errors::of_server(&answer)),
        }
        let info = serde_json::from_slice::<Info>(&answer.body);
        let token = info.map_err(|_| broken("the database server did not describe a token"))?.token;
        match token["role"].as_str() {
            Some("read" | "write") => Ok(token.to_string()),
            Some("admin") => {
                refuse("This account has the role admin. A browser cannot use this role.")
            }
            _ => Err(broken("the database server gave a token an unknown role")),
        }
    }

    pub async fn change_password(&self, signed: &Signed, body: &[u8]) -> Step<Reply> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            old: Password,
            new: Password,
        }
        let Args { old, new } = parse(body)?;
        if signed.sign_in.is_some() {
            let message = "This account has no password. It ends with honk web-view.";
            return Err(Reply::error(StatusCode::BAD_REQUEST, message));
        }
        password::check(&signed.name, &new)
            .map_err(|error| Reply::error(StatusCode::BAD_REQUEST, &error.to_string()))?;
        // A stolen session must not find the password by guessing.
        let who = Who::Browser(signed.id.clone());
        let (accounts, name) = (Arc::clone(&self.accounts), signed.name.clone());
        let work = move || accounts.change_password(&name, &old, &new);
        let changed = self.known.check(&self.throttle, &who, work).await?;
        let is_complete = match changed.map_err(|error| defect(&error))? {
            Change::Wrong => {
                let message = "The old password is not correct.";
                return Err(Reply::error(StatusCode::BAD_REQUEST, message));
            }
            Change::Fixed => {
                let message = "This account has no password that you can change. It ends with \
                               honk web-view.";
                return Err(Reply::error(StatusCode::BAD_REQUEST, message));
            }
            Change::Done => true,
            Change::OldTokenStays(error) => {
                log::error(&format!("an old token of an account is still valid: {error:#}"));
                false
            }
        };
        self.throttle.succeed(&who);
        // Also this one: the person signs in with the new password.
        self.sessions.end_all(&signed.name);
        let mut reply = Reply {
            clears: true,
            ..Reply::json(&json!({ "changed": true, "complete": is_complete }))
        };
        reply.cookies.extend(self.site.no_session());
        Ok(reply)
    }

    /// Checks the password of a person who is signed in. A stolen session must not export all data.
    pub async fn confirm(&self, signed: &Signed, body: &[u8]) -> Step<Reply> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            password: Password,
        }
        let Args { password } = parse(body)?;
        if password.len() > password::MOST {
            return Err(not_correct());
        }
        let typed = self.sessions.now();
        let who = Who::Browser(signed.id.clone());
        let (accounts, name) = (Arc::clone(&self.accounts), signed.name.clone());
        let work = move || accounts.open(&name, &password);
        let opened = self.known.check(&self.throttle, &who, work).await?;
        let opened = opened.map_err(|error| defect(&error))?;
        if opened.is_none_or(|(version, _)| version != signed.version) {
            return Err(not_correct());
        }
        self.throttle.succeed(&who);
        self.sessions.confirm(&signed.id, typed);
        Ok(Reply::json(&json!({ "confirmed": true })))
    }
}

/// Not the status 401: the session stays.
fn not_correct() -> Reply {
    Reply::error(StatusCode::BAD_REQUEST, "The password is not correct.")
}
