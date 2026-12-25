//! Files in records: the commands, the tool for agents, and the addresses of the server.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::Subcommand;
use hyper::HeaderMap;
use hyper::header::CONTENT_TYPE;
use lobster_core::{
    Database, File, InputError, Snapshot, Value, encode_base64, id_from_text, write_copy,
};
use serde::Deserialize;

use crate::changes::{Author, TRIGGER_TIME};
use crate::{term, values, visible};

/// The largest file that an agent can read. A larger one fills its context and helps nobody.
const MAX_FOR_AGENT: u64 = 256 << 10;

#[derive(Subcommand)]
pub enum Command {
    /// Put a file from the disk in a field of a record
    Put {
        db: PathBuf,
        collection: String,
        id: u64,
        field: String,
        file: PathBuf,
        /// Use this name, and not the one on the disk
        #[arg(long)]
        name: Option<String>,
        /// Use this media type, for example application/pdf, and not the one of the name
        #[arg(long = "type")]
        media_type: Option<String>,
    },
    /// Write the file of a record to a new file on the disk
    Get {
        db: PathBuf,
        collection: String,
        id: u64,
        field: String,
        /// This file must not exist
        to: PathBuf,
    },
}

/// The place of a file: a field of a record.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Place {
    pub collection: String,
    #[serde(with = "values::id")]
    pub id: u64,
    pub field: String,
}

impl Command {
    pub fn run(self, open: impl Fn(&Path) -> Result<Database>) -> Result<()> {
        match self {
            Self::Put { db, collection, id, field, file, name, media_type } => {
                let file = File::from_disk(&file, name.as_deref(), media_type.as_deref())
                    .with_context(|| format!("cannot use {}", file.display()))?;
                let shown = file.to_string();
                let author = Author { name: "command line".into(), is_owner: true, access: None };
                Place { collection, id, field }.save(&open(&db)?, file, author)?;
                term::line(format_args!("saved {shown}"))?;
            }
            Self::Get { db, collection, id, field, to } => {
                let (file, content) = Place { collection, id, field }.read(&open(&db)?.read()?)?;
                write_copy(&to, &content)
                    .with_context(|| format!("cannot write {}", to.display()))?;
                term::line(format_args!("wrote {file} to {}", to.display()))?;
            }
        }
        Ok(())
    }
}

impl Place {
    /// Saves the file, and returns the number of the change in the history.
    pub fn save(
        self,
        db: &Database,
        file: File,
        author: Author,
    ) -> lobster_core::Result<Option<u64>> {
        db.change(move |writer| {
            writer.sign(&author.name, None);
            if let Some(access) = &author.access {
                writer.limit_to(access)?;
            }
            writer.limit_triggers(TRIGGER_TIME);
            let field = writer.catalog().collection(&self.collection)?.field(&self.field)?;
            let value = Value::File(Box::new(file.clone()));
            writer.update(&self.collection, self.id, &[(field, value)])?;
            writer.change_number()
        })
    }

    pub fn read(&self, snapshot: &Snapshot) -> lobster_core::Result<(File, Vec<u8>)> {
        let file = snapshot.file(&self.collection, self.id, &self.field)?;
        let content = snapshot.content(&file)?;
        Ok((file, content))
    }

    /// Returns a part of the file as JSON for an agent: `text`, or `content` in base64 when it is
    /// not text. The part starts at the byte `from`, and the JSON has at most `max` bytes.
    pub fn read_json(
        &self,
        snapshot: &Snapshot,
        from: usize,
        max: usize,
    ) -> lobster_core::Result<String> {
        let file = snapshot.file(&self.collection, self.id, &self.field)?;
        if file.size() > MAX_FOR_AGENT {
            let kib = MAX_FOR_AGENT >> 10;
            let error = InputError::new(format!("{file} is larger than {kib} KiB"));
            return Err(error.hint("a person can save it: lobster file get, or the app").into());
        }
        let content = snapshot.content(&file)?;
        let sha256: String = file.sha256().iter().map(|byte| format!("{byte:02x}")).collect();
        let mut answer = serde_json::json!({
            "name": file.name(), "type": file.media_type(), "size": file.size(), "sha256": sha256,
        });
        if from > content.len() {
            let error = InputError::new(format!("the file has only {} bytes", content.len()));
            return Err(error.hint("use the number of next as from").into());
        }
        // JSON needs six bytes for a control character, so such a file is shown as base64.
        let is_text =
            |text: &&str| !text.contains(|c: char| c.is_control() && !"\n\r\t".contains(c));
        let text = str::from_utf8(&content).ok().filter(is_text);
        let mut size = max;
        loop {
            let mut end = from.saturating_add(size).min(content.len());
            if let Some(text) = text {
                end = text.floor_char_boundary(end);
                answer["text"] = text[text.floor_char_boundary(from)..end].into();
            } else {
                answer["content"] = encode_base64(&content[from..end]).into();
            }
            answer["next"] = if end < content.len() { end.into() } else { serde_json::Value::Null };
            let json = visible::json(answer.to_string());
            if json.len() <= max || size < 64 {
                return Ok(json);
            }
            // The marks of JSON and base64 need more place than the content.
            size = size / 4 * 3;
        }
    }
}

impl Place {
    /// The address that [`Place::parse`] reads.
    pub fn address(&self) -> String {
        let (collection, field) = (encode(&self.collection), encode(&self.field));
        format!("/v1/file?collection={collection}&id={}&field={field}", self.id)
    }

    /// Reads the parameters of an address: `/v1/file?collection=bills&id=7&field=scan`.
    pub fn parse(query: &str) -> std::result::Result<Self, InputError> {
        const KEYS: [&str; 3] = ["collection", "id", "field"];
        let wrong = |what: &str| {
            // A proxy writes the address to its log, so the name of a file is not in it.
            InputError::new(format!("the address {what}")).hint(
                "write /v1/file?collection=bills&id=7&field=scan, and the name of a new file in \
                 the header Lobster-File-Name",
            )
        };
        let mut parts = [const { None }; KEYS.len()];
        for part in query.split('&').filter(|part| !part.is_empty()) {
            let (key, value) = part.split_once('=').ok_or_else(|| wrong("is not complete"))?;
            let i = KEYS.iter().position(|known| *known == key);
            let i = i.ok_or_else(|| wrong("has an unknown part"))?;
            let value = decode(value, true).ok_or_else(|| wrong("has a wrong % code"))?;
            if parts[i].replace(value).is_some() {
                return Err(wrong(&format!("has '{key}' twice")));
            }
        }
        let [collection, id, field] = parts;
        let missing = || wrong("needs collection, id and field");
        // An id has only one text, as in the body of a request.
        let id = id_from_text(&id.ok_or_else(missing)?);
        let id = id.ok_or_else(|| wrong("needs a number as id, without a zero in front"))?;
        let (collection, field) = (collection.ok_or_else(missing)?, field.ok_or_else(missing)?);
        Ok(Self { collection, id, field })
    }
}

/// The header with the name of a new file.
pub const FILE_NAME: &str = "lobster-file-name";

/// Makes the file from the headers and the body of a request.
pub fn from_request(headers: &HeaderMap, content: &[u8]) -> std::result::Result<File, InputError> {
    let wrong = |what: &str| {
        InputError::new(format!("the header Lobster-File-Name {what}"))
            .hint("write the name in UTF-8 with % codes, such as M%C3%A4rz%202026.pdf")
    };
    let mut names = headers.get_all(FILE_NAME).iter();
    let name = names.next().ok_or_else(|| wrong("is missing"))?;
    if names.next().is_some() {
        return Err(wrong("is there twice"));
    }
    let name = name.to_str().ok().filter(|name| name.bytes().all(|b| b.is_ascii_graphic()));
    let name = name.and_then(|name| decode(name, false)).ok_or_else(|| wrong("is not valid"))?;
    let kind = headers.get(CONTENT_TYPE).map(|kind| kind.to_str().unwrap_or("?"));
    // These say nothing about the file. The last one comes from programs that always send it.
    let kind = kind.map(|kind| kind.split(';').next().unwrap_or(kind).trim());
    let is_known = |kind: &&str| {
        !["application/octet-stream", "application/x-www-form-urlencoded"].contains(kind)
    };
    File::new(&name, kind.filter(is_known), content)
}

/// Decodes a part of the query of an address, as an HTML form writes it. In a header, a plus is a
/// plus.
fn decode(text: &str, is_form: bool) -> Option<String> {
    let mut bytes = text.bytes();
    let mut out = Vec::with_capacity(text.len());
    while let Some(byte) = bytes.next() {
        out.push(match byte {
            b'+' if is_form => b' ',
            b'%' => {
                let mut digit = || char::from(bytes.next()?).to_digit(16);
                (digit()? * 16 + digit()?) as u8
            }
            other => other,
        });
    }
    String::from_utf8(out).ok()
}

/// The header that makes a browser save the file and never show it (RFC 6266 and RFC 8187).
pub fn disposition(name: &str) -> String {
    format!("attachment; filename*=UTF-8''{}", encode(name))
}

/// Writes a text with `%` codes, so that it cannot end its place in an address or a header.
pub fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._".contains(&byte) {
            out.push(byte.into());
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use hyper::header::HeaderValue;

    use super::*;

    #[test]
    fn an_address_names_one_place() {
        let place = Place { collection: "a b".into(), id: 7, field: "ä&".into() };
        assert_eq!(Place::parse("collection=a+b&id=7&field=%C3%A4%26"), Ok(place));
        for text in ["scan", "a b&id=8", "x\r\nHost: y", "ä#?/%2F+"] {
            let place = Place { collection: text.into(), id: 7, field: text.into() };
            let address = place.address();
            assert!(address.bytes().all(|byte| byte.is_ascii_graphic()), "{address}");
            let (path, query) = address.split_once('?').unwrap();
            assert_eq!((path, Place::parse(query)), ("/v1/file", Ok(place)));
        }
        for wrong in [
            "",
            "collection=a&id=1",
            "collection=a&id=x&field=f",
            "collection=a&id=01&field=f",
            "collection=a&id=%2B1&field=f",
            "collection=a&id=1&field=f&id=2",
            "collection=a&id=1&field=%f",
            "collection=a&id=1&field=%FF",
            "collection=a&id=1&field=f&x=1",
            "collection=a&id=1&field=f&name=a",
            "collection=a&id=1&field=f&type",
        ] {
            assert!(Place::parse(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_header_has_the_name_of_a_file() {
        let file = |names: &[&[u8]], kind: Option<&str>| {
            let mut headers = HeaderMap::new();
            for name in names {
                headers.append(FILE_NAME, HeaderValue::from_bytes(name).unwrap());
            }
            if let Some(kind) = kind {
                headers.insert(CONTENT_TYPE, HeaderValue::from_str(kind).unwrap());
            }
            from_request(&headers, b"x")
        };
        for (text, name) in [
            ("M%C3%A4rz%202026.pdf", "März 2026.pdf"),
            ("a+b.pdf", "a+b.pdf"),
            ("%252F.pdf", "%2F.pdf"),
            ("a\";b'.pdf", "a\";b'.pdf"),
        ] {
            assert_eq!(file(&[text.as_bytes()], None).unwrap().name(), name);
        }
        for wrong in [
            "",
            "%",
            "%4",
            "%GG",
            "%+1",
            "%FF",
            "%C3",
            "%ED%A0%80",
            "%C0%AF",
            "a%0D%0Ab",
            "a%0Ab",
            "a%00.pdf",
            "a%7Fb",
            "a/b",
            "a%2Fb",
            "a%5Cb",
            "C%3Aa",
            ".",
            "..",
            "%2E%2E",
            "..%2Fa",
            "%20",
            "a b",
            "a%E2%80%AEfdp.exe",
        ] {
            assert!(file(&[wrong.as_bytes()], None).is_err(), "{wrong}");
        }
        assert!(file(&["ä.pdf".as_bytes()], None).is_err() && file(&[], None).is_err());
        assert!(file(&[b"a.pdf", b"a.pdf"], None).is_err());
        assert!(file(&["a".repeat(256).as_bytes()], None).is_err());
        let kind = |kind| file(&[b"a.pdf"], kind).unwrap().media_type().to_owned();
        assert_eq!(kind(Some("text/html; charset=utf-8")), "text/html");
        for unknown in
            [None, Some("application/octet-stream"), Some("application/x-www-form-urlencoded")]
        {
            assert_eq!(kind(unknown), "application/pdf");
        }
        assert!(file(&[b"a.pdf"], Some("no type")).is_err());
    }

    #[test]
    fn a_name_cannot_change_the_header() {
        assert_eq!(
            disposition("a\"; filename=b.html ä.pdf"),
            "attachment; filename*=UTF-8''a%22%3B%20filename%3Db.html%20%C3%A4.pdf"
        );
    }
}
