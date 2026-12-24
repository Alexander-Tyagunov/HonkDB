//! Files in records: the commands, the tool for agents, and the addresses of the server.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::Subcommand;
use lobster_core::{Database, Error, File, InputError, Snapshot, Value, encode_base64, write_copy};
use serde::Deserialize;

use crate::changes::{Author, TRIGGER_TIME};
use crate::visible;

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
                writeln!(io::stdout(), "saved {shown}")?;
            }
            Self::Get { db, collection, id, field, to } => {
                let (file, content) = Place { collection, id, field }.read(&open(&db)?.read()?)?;
                write_copy(&to, &content)
                    .with_context(|| format!("cannot write {}", to.display()))?;
                writeln!(io::stdout(), "wrote {file} to {}", to.display())?;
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

/// What an address of the server names: `/v1/file?collection=bills&id=7&field=scan`.
#[derive(Debug, Default, PartialEq)]
pub struct Address {
    pub place: Place,
    /// For a new file.
    pub name: Option<String>,
    pub media_type: Option<String>,
}

impl Address {
    pub fn parse(query: &str) -> lobster_core::Result<Self> {
        const KEYS: [&str; 5] = ["collection", "id", "field", "name", "type"];
        let wrong = |what: &str| {
            Error::from(InputError::new(format!("the address {what}")).hint(
                "write /v1/file?collection=bills&id=7&field=scan, and &name=a.pdf for a new file",
            ))
        };
        let mut parts = [const { None }; KEYS.len()];
        for part in query.split('&').filter(|part| !part.is_empty()) {
            let (key, value) = part.split_once('=').ok_or_else(|| wrong("is not complete"))?;
            let i = KEYS.iter().position(|known| *known == key);
            let i = i.ok_or_else(|| wrong("has an unknown part"))?;
            let value = decode(value).ok_or_else(|| wrong("has a wrong % code"))?;
            if parts[i].replace(value).is_some() {
                return Err(wrong(&format!("has '{key}' twice")));
            }
        }
        let [collection, id, field, name, media_type] = parts;
        let missing = || wrong("needs collection, id and field");
        let id = id.ok_or_else(missing)?.parse().map_err(|_| wrong("needs a number as id"))?;
        let (collection, field) = (collection.ok_or_else(missing)?, field.ok_or_else(missing)?);
        Ok(Self { place: Place { collection, id, field }, name, media_type })
    }

    /// Makes the file from the body of a request.
    pub fn file(&self, content: &[u8]) -> lobster_core::Result<File> {
        let Some(name) = &self.name else {
            let error = InputError::new("a new file needs a name");
            return Err(error.hint("add &name=a.pdf to the address").into());
        };
        Ok(File::new(name, self.media_type.as_deref(), content)?)
    }
}

/// Decodes a part of the query of an address, as an HTML form writes it.
fn decode(text: &str) -> Option<String> {
    let mut bytes = text.bytes();
    let mut out = Vec::with_capacity(text.len());
    while let Some(byte) = bytes.next() {
        out.push(match byte {
            b'+' => b' ',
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
    let mut out = String::from("attachment; filename*=UTF-8''");
    for byte in name.bytes() {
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

    use super::*;

    #[test]
    fn an_address_names_one_place() {
        let address =
            Address::parse("collection=bills&id=7&field=scan&name=M%C3%A4rz+%26%201.pdf").unwrap();
        let place = Place { collection: "bills".into(), id: 7, field: "scan".into() };
        let name = Some("März & 1.pdf".to_owned());
        assert_eq!(address, Address { place, name, media_type: None });
        for wrong in [
            "",
            "collection=a&id=1",
            "collection=a&id=x&field=f",
            "collection=a&id=1&field=f&id=2",
            "collection=a&id=1&field=%f",
            "collection=a&id=1&field=%FF",
            "collection=a&id=1&field=f&x=1",
            "collection=a&id=1&field=f&name",
        ] {
            assert!(Address::parse(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_name_cannot_change_the_header() {
        assert_eq!(
            disposition("a\"; filename=b.html ä.pdf"),
            "attachment; filename*=UTF-8''a%22%3B%20filename%3Db.html%20%C3%A4.pdf"
        );
    }
}
