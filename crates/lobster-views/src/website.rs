//! The address of the one website that can show a live view or a frame.
//!
//! The text goes into the policy of the page, where a semicolon or a space starts a new rule. So
//! this module reads the parts of the address and writes a new text from them. It never passes on
//! the text of a person.

use std::net::Ipv4Addr;

use anyhow::{Context, Result, bail, ensure};

const MOST_HOST: usize = 253;
const MOST_LABEL: usize = 63;

/// Returns the origin, such as `https://shop.example`. Only a page on this computer can be without
/// TLS, and only with its port.
pub fn origin(text: &str) -> Result<String> {
    let (scheme, rest) = text.split_once("://").context("a website starts with https://")?;
    let (host, port) = match rest.split_once(':') {
        Some((host, port)) => (host, Some(read_port(port)?)),
        None => (rest, None),
    };
    let host = read_host(host)?;
    match (scheme.to_ascii_lowercase().as_str(), port) {
        ("https", None | Some(443)) => Ok(format!("https://{host}")),
        ("https", Some(port)) => Ok(format!("https://{host}:{port}")),
        ("http", Some(port)) if host == "localhost" && port != 80 => {
            Ok(format!("http://localhost:{port}"))
        }
        ("http", _) => bail!(
            "a website needs https://. Only a page on this computer can use http://localhost, with \
             a port that is not 80"
        ),
        _ => bail!("a website starts with https://"),
    }
}

fn read_port(text: &str) -> Result<u16> {
    let is_plain = text.bytes().all(|b| b.is_ascii_digit()) && !text.starts_with('0');
    let port = text.parse().ok().filter(|_| is_plain);
    port.context("after the colon comes only the number of the port, without a path")
}

fn read_host(text: &str) -> Result<String> {
    let host = text.to_ascii_lowercase();
    let is_label = |label: &str| {
        (1..=MOST_LABEL).contains(&label.len())
            && label.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !label.starts_with('-')
            && !label.ends_with('-')
    };
    ensure!(
        host.len() <= MOST_HOST && host.split('.').all(is_label),
        "write only the scheme and the name, for example https://shop.example: no path, no user, no \
         star and no line break. A name with other letters needs its xn-- form"
    );
    // A browser reads a name with a number at its end as an address, also in the forms 0x7f.1 and
    // 127.1. Then the name in the policy would be another one.
    let last = host.rsplit('.').next().unwrap_or_default();
    let is_number = last.bytes().all(|b| b.is_ascii_digit()) || last.starts_with("0x");
    ensure!(!is_number || host.parse::<Ipv4Addr>().is_ok(), "this address has an unusual form");
    Ok(host)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    #[test]
    fn a_good_address_has_one_form() {
        for (text, expected) in [
            ("https://shop.example", "https://shop.example"),
            ("HTTPS://Shop.Example:443", "https://shop.example"),
            ("https://shop.example:8443", "https://shop.example:8443"),
            ("https://xn--mnchen-3ya.example", "https://xn--mnchen-3ya.example"),
            ("https://10.0.0.7", "https://10.0.0.7"),
            ("http://localhost:3000", "http://localhost:3000"),
        ] {
            assert_eq!(origin(text).unwrap(), expected);
            assert_eq!(origin(expected).unwrap(), expected, "its own form is good too");
        }
    }

    #[test]
    fn all_other_texts_are_refused() {
        for text in [
            "",
            "null",
            "*",
            "shop.example",
            "https://",
            "https://*",
            "https://*.example",
            "https://shop.example/",
            "https://shop.example/page",
            "https://shop.example?a",
            "https://shop.example#a",
            "https://anna@shop.example",
            "https://anna:b@shop.example",
            "https://shop.example; script-src *",
            "https://shop.example;",
            "https://shop.example\r\nX: y",
            "https://shop.example\n",
            " https://shop.example",
            "https://shop.example https://other.example",
            "https://shop.example,https://other.example",
            "https://'none'",
            "https://shop..example",
            "https://shop.example.",
            "https://-shop.example",
            "https://münchen.example",
            "https://shop.example:",
            "https://shop.example:0",
            "https://shop.example:0443",
            "https://shop.example:+443",
            "https://shop.example:65536",
            "https://shop.example:443/a",
            "https://[::1]",
            "https://127.1",
            "https://0x7f.0x1",
            "https://010.0.0.1",
            "http://shop.example",
            "http://shop.example:8080",
            "http://localhost",
            "http://localhost:80",
            "http://127.0.0.1:3000",
            "http://localhost.example:3000",
            "ftp://shop.example",
            "javascript://shop.example",
            "data:text/html,a",
        ] {
            assert!(origin(text).is_err(), "{text:?}");
        }
        assert!(origin(&format!("https://{}.example", "a".repeat(64))).is_err());
        assert!(origin(&format!("https://{}example", "a.".repeat(130))).is_err());
    }
}
