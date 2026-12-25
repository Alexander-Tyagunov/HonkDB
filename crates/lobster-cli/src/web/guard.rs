//! Decides if a request comes from our own page, before anything else looks at it.

use hyper::header::{self, HeaderMap, HeaderName, HeaderValue};
use hyper::http::request::Parts;
use hyper::{Method, StatusCode, Version};
use serde_json::json;

use super::route::Reply;

/// The header with the proof of the page, see [`super::proofs`].
const PROOF: HeaderName = HeaderName::from_static("x-lobster-proof");
/// The session that the data of the page comes from, see [`super::sessions::session_value`].
const SESSION: HeaderName = HeaderName::from_static("x-lobster-session");
const SERVICE_WORKER: HeaderName = HeaderName::from_static("service-worker");
const FETCH_SITE: HeaderName = HeaderName::from_static("sec-fetch-site");
/// Six months.
const BROWSER_TIME: &str = "; Max-Age=15552000";

/// The addresses that a browser can use for this server, and the names of its cookies.
pub struct Site {
    /// The host with its port, as the browser sends it.
    hosts: Vec<String>,
    is_tls: bool,
    session: String,
    browser: String,
}

impl Site {
    /// Without TLS, the only name is `LABEL.localhost`, with a new label for each start. A worker, a
    /// tab or a cookie from another program that had this port thus belongs to another address. With
    /// TLS, the certificate does this, and the names do not change.
    pub fn new(port: u16, label: Option<&str>) -> Self {
        let is_tls = label.is_none();
        let names = match label {
            Some(label) => vec![format!("{label}.localhost")],
            None => ["127.0.0.1", "localhost", "[::1]"].map(str::to_owned).to_vec(),
        };
        let hosts = names.iter().map(|name| format!("{name}:{port}")).collect();
        // `__Host-` makes a browser refuse a cookie from another host or without TLS. The port
        // keeps two servers on this computer apart, because cookies ignore ports.
        let prefix = if is_tls { "__Host-" } else { "" };
        let name = format!("{prefix}lobster-{port}");
        Self { hosts, is_tls, browser: format!("{name}-browser"), session: name }
    }

    /// The address for people. Its label must not go to a log or to an error.
    pub fn address(&self) -> String {
        let scheme = if self.is_tls { "https" } else { "http" };
        format!("{scheme}://{}/", self.hosts.first().map_or("", String::as_str))
    }

    /// Refuses a request that another web page could cause.
    ///
    /// `accepts` is the type of the body for this address.
    pub fn check(&self, parts: &Parts, accepts: &str) -> Result<(), Reply> {
        let refuse = |message| Err(Reply::error(StatusCode::FORBIDDEN, message));
        // A name that points to this address must not make another page to our page.
        let host = one(&parts.headers, &header::HOST).unwrap_or_default();
        let is_ours = self.hosts.iter().any(|ours| ours == host);
        if !is_ours || parts.uri.authority().is_some() || parts.version != Version::HTTP_11 {
            // The answer must not say which address is correct. The browser removes what another
            // program left for this one.
            let message = "This address is not in use. Open the one that lobster web printed.";
            let reply = Reply::error(StatusCode::MISDIRECTED_REQUEST, message);
            return Err(Reply { clears: true, ..reply });
        }
        // The app has no service worker. One from a program that had this port before must not stay.
        if parts.headers.contains_key(SERVICE_WORKER) {
            return Err(Reply {
                clears: true,
                ..Reply::error(StatusCode::FORBIDDEN, "No worker.")
            });
        }
        if parts.method == Method::GET {
            return Ok(());
        }
        let scheme = if self.is_tls { "https" } else { "http" };
        let origin = one(&parts.headers, &header::ORIGIN).unwrap_or_default();
        // Old browsers do not send the second header. A value that we do not expect is not good.
        let is_same_site = !parts.headers.contains_key(FETCH_SITE)
            || one(&parts.headers, &FETCH_SITE) == Some("same-origin");
        if origin != format!("{scheme}://{host}") || !is_same_site {
            return refuse("This request does not come from the page of the server.");
        }
        // A form on another page cannot send one of these types.
        if one(&parts.headers, &header::CONTENT_TYPE) != Some(accepts) {
            let message = format!("Send the type {accepts}.");
            return Err(Reply::error(StatusCode::UNSUPPORTED_MEDIA_TYPE, &message));
        }
        Ok(())
    }

    /// Refuses two cookies with one of our names. Another local program can set one for a longer path,
    /// and the browser would send both for months. So the answer removes all of them, and the person
    /// signs in again.
    pub fn check_cookies(&self, parts: &Parts) -> Result<(), Reply> {
        let names = [&self.session, &self.browser];
        let doubled =
            names.into_iter().filter(|name| cookies(&parts.headers, name).nth(1).is_some());
        let mut reply = Reply::signed_out();
        for name in doubled {
            // The browser sent a cookie, so its path is a start of the path of the request.
            let path = parts.uri.path();
            let ends = path.match_indices('/').flat_map(|(at, _)| [at, at + 1]);
            let mut paths: Vec<_> = ends.map(|end| &path[..end]).chain([path]).collect();
            paths.retain(|path| !path.is_empty());
            for path in paths {
                for domain in self.domains() {
                    let secure = if self.is_tls { "; Secure" } else { "" };
                    let text = format!("{name}=; Path={path}{domain}; Max-Age=0{secure}");
                    reply.cookies.extend(HeaderValue::from_str(&text).ok());
                }
            }
        }
        if reply.cookies.is_empty() {
            return Ok(());
        }
        let message = "Another program on this computer changed the cookies of this app. They are \
                       removed now. Sign in again.";
        // The page shows this reason, and not only the form of the sign-in.
        let body = json!({ "error": { "code": "cookies_changed", "message": message } });
        Err(Reply { body: body.to_string().into(), ..reply })
    }

    /// All cookies with the name of the session, also those from another program.
    pub fn all_sessions<'a>(&self, headers: &'a HeaderMap) -> impl Iterator<Item = &'a str> {
        cookies(headers, &self.session)
    }

    /// The parts of a cookie that select its host: only this one, and each one that contains it.
    fn domains(&self) -> Vec<String> {
        let host = self.hosts.first().and_then(|host| host.split(':').next()).unwrap_or_default();
        let mut all = vec![String::new()];
        if host.ends_with(".localhost") {
            all.extend([format!("; Domain={host}"), "; Domain=localhost".into()]);
        }
        all
    }

    /// The cookie of the session.
    pub fn session<'a>(&self, headers: &'a HeaderMap) -> Option<&'a str> {
        cookie(headers, &self.session)
    }

    pub fn browser<'a>(&self, headers: &'a HeaderMap) -> Option<&'a str> {
        cookie(headers, &self.browser)
    }

    pub fn session_cookie(&self, value: &str) -> Option<HeaderValue> {
        self.cookie(&self.session, value, "")
    }

    /// Removes the cookie from the browser.
    pub fn no_session(&self) -> Option<HeaderValue> {
        self.cookie(&self.session, "", "; Max-Age=0")
    }

    pub fn browser_cookie(&self, value: &str) -> Option<HeaderValue> {
        self.cookie(&self.browser, value, BROWSER_TIME)
    }

    fn cookie(&self, name: &str, value: &str, end: &str) -> Option<HeaderValue> {
        let secure = if self.is_tls { "; Secure" } else { "" };
        let text = format!("{name}={value}; Path=/; HttpOnly; SameSite=Strict{secure}{end}");
        HeaderValue::from_str(&text).ok()
    }

    /// Says what a browser may do with an answer.
    pub fn protect(&self, headers: &mut HeaderMap) {
        for (name, value) in PROTECTION {
            headers.insert(HeaderName::from_static(name), HeaderValue::from_static(value));
        }
        // There is no `Strict-Transport-Security`: all names are of this computer, and the browser
        // would refuse the other local programs without TLS. A name of a network needs it.
    }
}

const PROTECTION: [(&str, &str); 8] = [
    (
        "content-security-policy",
        "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' blob:; \
         font-src 'self'; connect-src 'self'; object-src 'none'; form-action 'self'; \
         frame-ancestors 'none'; base-uri 'none'; require-trusted-types-for 'script'; \
         trusted-types 'none'",
    ),
    ("x-content-type-options", "nosniff"),
    ("x-frame-options", "DENY"),
    ("referrer-policy", "no-referrer"),
    ("cross-origin-opener-policy", "same-origin"),
    ("cross-origin-resource-policy", "same-origin"),
    ("cross-origin-embedder-policy", "require-corp"),
    (
        "permissions-policy",
        "camera=(), microphone=(), geolocation=(), payment=(), usb=(), clipboard-read=()",
    ),
];

/// The address of the page. [`Site::check`] compared it.
pub fn origin(headers: &HeaderMap) -> &str {
    one(headers, &header::ORIGIN).unwrap_or_default()
}

pub fn proof(headers: &HeaderMap) -> Option<&str> {
    one(headers, &PROOF)
}

/// The page says that its data comes from this session.
pub fn is_from(headers: &HeaderMap, session: &str) -> bool {
    one(headers, &SESSION) == Some(session)
}

/// The page has data already, and says that it comes from another session. A page that starts has no
/// data and names no session.
pub fn is_from_other(headers: &HeaderMap, session: &str) -> bool {
    headers.contains_key(&SESSION) && !is_from(headers, session)
}

/// The value of a header that must be there exactly one time.
fn one<'a>(headers: &'a HeaderMap, name: &HeaderName) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(value)
}

/// Returns `None` for two cookies with the name: one of them can come from another program.
fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut ours = cookies(headers, name);
    let value = ours.next()?;
    ours.next().is_none().then_some(value)
}

fn cookies<'a>(headers: &'a HeaderMap, name: &str) -> impl Iterator<Item = &'a str> {
    let all = headers.get_all(header::COOKIE).iter().filter_map(|value| value.to_str().ok());
    all.flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .filter_map(move |(found, value)| (found == name).then_some(value))
}
