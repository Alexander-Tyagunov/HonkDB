//! Files in records: the commands, the tool for agents, and the addresses of the server.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::Subcommand;
use hyper::HeaderMap;
use hyper::header::CONTENT_TYPE;
use lobster_core::{
    Database, File, InputError, Snapshot, Type, Value, encode_base64, id_from_text, write_copy,
};
use serde::Deserialize;
use serde_json::{Map, Value as Json};

use crate::changes::{Author, RULE_TIME, TRIGGER_TIME, refuse_old};
use crate::remote::RemoteArgs;
use crate::{owner, target, term, values, visible};

/// The largest file that an agent can read as text or base64. A larger one fills its context and
/// helps nobody.
pub const MAX_FOR_AGENT: u64 = 256 << 10;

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
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Write the file of a record to a new file on the disk
    Get {
        db: PathBuf,
        collection: String,
        id: u64,
        field: String,
        /// This file must not exist
        to: PathBuf,
        #[command(flatten)]
        remote: RemoteArgs,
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
    pub fn db(&self) -> &Path {
        let (Self::Put { db, .. } | Self::Get { db, .. }) = self;
        db
    }

    pub fn run(self, open: impl Fn(&Path) -> Result<Database>) -> Result<()> {
        match self {
            Self::Put { db, collection, id, field, file, name, media_type, remote } => {
                let file = File::from_disk(&file, name.as_deref(), media_type.as_deref())
                    .with_context(|| format!("cannot use {}", file.display()))?;
                let shown = file.to_string();
                let place = Place { collection, id, field };
                match target::Target::open(&db, &remote, open)? {
                    target::Target::File(db) => drop(place.save(&db, file, owner::author())?),
                    #[cfg(unix)]
                    target::Target::Remote(mut client) => client.save_file(&place, &file)?,
                }
                term::line(format_args!("saved {shown}"))?;
            }
            Self::Get { db, collection, id, field, to, remote } => {
                let place = Place { collection, id, field };
                let shown = match target::Target::open(&db, &remote, open)? {
                    target::Target::File(db) => {
                        let (file, content) = place.read(&db.read()?)?;
                        write_copy(&to, &content)
                            .with_context(|| format!("cannot write {}", to.display()))?;
                        file.to_string()
                    }
                    #[cfg(unix)]
                    target::Target::Remote(mut client) => {
                        let content = client.file(&place)?;
                        client
                            .write_whole(&to, &content)
                            .with_context(|| format!("cannot write {}", to.display()))?;
                        format!("{} bytes", content.len())
                    }
                };
                term::line(format_args!("wrote {shown} to {}", to.display()))?;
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
        Target { place: self, expected: None }.save(db, file, author)
    }

    pub fn read(&self, snapshot: &Snapshot) -> lobster_core::Result<(File, Vec<u8>)> {
        let file = snapshot.file(&self.collection, self.id, &self.field)?;
        let content = snapshot.content(&file)?;
        Ok((file, content))
    }
}

/// Returns a part of a file as JSON for an agent: `text`, or `content` in base64 when it is not text.
/// The part starts at the byte `from`, and the JSON has at most `max` bytes.
pub fn part_json(
    file: &File,
    content: &[u8],
    from: usize,
    max: usize,
) -> std::result::Result<String, InputError> {
    let mut answer = serde_json::json!({
        "name": file.name(), "type": file.media_type(), "size": file.size(),
        "sha256": file.sha256_text(),
    });
    if from > content.len() {
        let error = InputError::new(format!("the file has only {} bytes", content.len()));
        return Err(error.hint("use the number of next as from"));
    }
    // JSON needs six bytes for a control character, so such a file is shown as base64.
    let is_text = |text: &&str| !text.contains(|c: char| c.is_control() && !"\n\r\t".contains(c));
    let text = str::from_utf8(content).ok().filter(is_text);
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

fn wrong_address(what: &str) -> InputError {
    // A proxy writes the address to its log, so the name of a file is not in it.
    InputError::new(format!("the address {what}")).hint(
        "write /v1/file?collection=bills&id=7&field=scan, and the name of a new file in the header \
         Lobster-File-Name",
    )
}

/// Reads the parameters of an address. A name that is not in `keys` is an error.
fn parts_of<const N: usize>(
    query: &str,
    keys: [&str; N],
) -> std::result::Result<[Option<String>; N], InputError> {
    let mut parts = [const { None }; N];
    for part in query.split('&').filter(|part| !part.is_empty()) {
        let (key, value) = part.split_once('=').ok_or_else(|| wrong_address("is not complete"))?;
        let i = keys.iter().position(|known| *known == key);
        let i = i.ok_or_else(|| wrong_address("has an unknown part"))?;
        let value = decode(value, true).ok_or_else(|| wrong_address("has a wrong % code"))?;
        if parts[i].replace(value).is_some() {
            return Err(wrong_address(&format!("has '{key}' twice")));
        }
    }
    Ok(parts)
}

impl Place {
    /// The address that [`Place::parse`] reads.
    pub fn address(&self) -> String {
        let (collection, field) = (encode(&self.collection), encode(&self.field));
        format!("/v1/file?collection={collection}&id={}&field={field}", self.id)
    }

    /// Reads the parameters of an address: `/v1/file?collection=bills&id=7&field=scan`.
    pub fn parse(query: &str) -> std::result::Result<Self, InputError> {
        Self::from_parts(parts_of(query, ["collection", "id", "field"])?)
    }

    fn from_parts(parts: [Option<String>; 3]) -> std::result::Result<Self, InputError> {
        let [collection, id, field] = parts;
        let missing = || wrong_address("needs collection, id and field");
        // An id has only one text, as in the body of a request.
        let id = id_from_text(&id.ok_or_else(missing)?);
        let id =
            id.ok_or_else(|| wrong_address("needs a number as id, without a zero in front"))?;
        let (collection, field) = (collection.ok_or_else(missing)?, field.ok_or_else(missing)?);
        Ok(Self { collection, id, field })
    }
}

/// Where a new file goes.
#[derive(Debug, PartialEq)]
pub struct Target {
    pub place: Place,
    /// The SHA-256 of the file that the client wants to replace, or a null when there must be none.
    /// `None` replaces each file.
    expected: Option<Json>,
}

impl Target {
    /// Reads the address and the header [`FILE_EXPECTED`].
    ///
    /// The address says that there is a comparison, because an older server refuses an unknown part of
    /// it. It would not notice an unknown header, and would replace the file without the comparison. The
    /// hash is only in the header, because a proxy writes the address to its log.
    pub fn parse(query: &str, headers: &HeaderMap) -> std::result::Result<Self, InputError> {
        let wrong = |what: &str| {
            InputError::new(what).hint(
                "write expected=null in the address when there must be no file, or expected=sha256 \
                 and the hash that you read in the header Lobster-File-Expected",
            )
        };
        let keys = ["collection", "id", "field", "expected"];
        let [collection, id, field, expected] = parts_of(query, keys)?;
        let place = Place::from_parts([collection, id, field])?;
        let mut hashes = headers.get_all(FILE_EXPECTED).iter();
        let hash = hashes.next();
        if hashes.next().is_some() {
            return Err(wrong("the header Lobster-File-Expected is there twice"));
        }
        let expected = match (expected.as_deref(), hash) {
            (None, None) => None,
            (Some("null"), None) => Some(Json::Null),
            (Some("sha256"), Some(hash)) => {
                let hash = hash.to_str().ok().filter(|hash| File::is_sha256_text(hash));
                let hash = hash.ok_or_else(|| {
                    wrong("Lobster-File-Expected needs 64 of the characters 0-9 and a-f")
                })?;
                Some(Json::from(hash))
            }
            (Some("sha256"), None) => {
                return Err(wrong("the header Lobster-File-Expected is missing"));
            }
            (None | Some("null"), Some(_)) => {
                return Err(wrong("Lobster-File-Expected needs expected=sha256 in the address"));
            }
            (Some(_), _) => return Err(wrong("the address has a wrong value for 'expected'")),
        };
        Ok(Self { place, expected })
    }

    /// Saves the file, and returns the number of the change in the history.
    ///
    /// With an expected file, the comparison is in the transaction of the write, and it needs the same
    /// rights as the `expected` of an update. A hidden record has the error of a missing one.
    pub fn save(
        self,
        db: &Database,
        file: File,
        author: Author,
    ) -> lobster_core::Result<Option<u64>> {
        let Self { place: Place { collection, id, field }, expected } = self;
        let expected = expected.map(|hash| Map::from_iter([(field.clone(), hash)]));
        db.change(move |writer| {
            writer.sign(&author.name, None);
            if let Some(access) = &author.access {
                writer.limit_to(access)?;
            }
            writer.limit_triggers(TRIGGER_TIME);
            writer.limit_rules(RULE_TIME);
            let source = writer.catalog().collection(&collection)?;
            let f = source.field(&field)?;
            // For another type, the update has the error. A comparison would read the hash as a value
            // of that type, and its error could repeat the hash or tell about the value.
            let is_file = source.fields[f].ty == Type::File;
            let is_same = match &expected {
                Some(expected) if is_file => writer.is_same(&collection, id, expected)?,
                _ => true,
            };
            let value = Value::File(Box::new(file.clone()));
            let saved = writer.update(&collection, id, &[(f, value)]);
            let saved = if is_same { saved } else { refuse_old(saved) };
            saved?;
            writer.change_number()
        })
    }
}

/// The header with the name of a new file.
pub const FILE_NAME: &str = "lobster-file-name";
/// The header with the SHA-256 of the file that a new one replaces.
pub const FILE_EXPECTED: &str = "lobster-file-expected";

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
    fn an_expected_file_is_in_the_address_and_in_the_header() {
        const HASH: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let parse = |more: &str, hashes: &[&str]| {
            let mut headers = HeaderMap::new();
            for hash in hashes {
                headers.append(FILE_EXPECTED, HeaderValue::from_str(hash).unwrap());
            }
            Target::parse(&format!("collection=a&id=1&field=f{more}"), &headers)
        };
        let expected = |more, hashes| parse(more, hashes).unwrap().expected;
        assert_eq!(expected("", &[]), None);
        assert_eq!(expected("&expected=null", &[]), Some(Json::Null));
        assert_eq!(expected("&expected=sha256", &[HASH]), Some(Json::from(HASH)));
        let upper = HASH.to_uppercase();
        let longer = format!("{HASH}0");
        for (more, hashes) in [
            // Without the part in the address, an older server would not compare.
            ("", &[HASH][..]),
            ("&expected=null", &[HASH]),
            ("&expected=null", &["null"]),
            ("&expected=sha256", &[]),
            ("&expected=sha256", &[HASH, HASH]),
            ("&expected=sha256", &[""]),
            ("&expected=sha256", &["null"]),
            ("&expected=sha256", &[&HASH[1..]]),
            ("&expected=sha256", &[longer.as_str()]),
            ("&expected=sha256", &[upper.as_str()]),
            ("&expected=", &[]),
            ("&expected", &[]),
            ("&expected=NULL", &[]),
            ("&expected=sha256&expected=sha256", &[HASH]),
            ("&expected=null&expected=sha256", &[HASH]),
            ("&expected=ba7816bf", &[]),
            ("&Expected=null", &[]),
        ] {
            let error = parse(more, hashes).unwrap_err();
            assert!(!error.to_string().contains("ba7816"), "{more} {hashes:?}: {error}");
        }
        // A download has nothing to compare.
        assert!(Place::parse("collection=a&id=1&field=f&expected=null").is_err());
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
