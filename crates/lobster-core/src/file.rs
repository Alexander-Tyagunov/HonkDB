//! Files in records, such as a photo or a PDF.
//!
//! A record has the name, the media type, the size and the SHA-256 of a file. The content is one
//! time in the tree `files`, with the hash as its key, so a query never reads it, and the same file
//! in two records takes its space one time. The tree `file_uses` has the number of records and
//! earlier states with this content. When it becomes 0, the content goes away.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::{fmt, fs};

use lobster_store::{Bytes, Direction, Error as StoreError};
use serde_json::{Map, Value as Json};

use crate::base64::decode_base64;
use crate::error::{ErrorCode, InputError};
use crate::history::{State, is_run};
use crate::record::Reader;
use crate::sha256::sha256;
use crate::{Collection, Result, Snapshot, Type, Value, Writer};

/// The most bytes of one file.
pub const MAX_FILE: usize = 25 << 20;
/// The most bytes of the name. The usual file systems have the same limit.
const MAX_NAME: usize = 255;
const MAX_MEDIA_TYPE: usize = 100;
/// The most characters of a name in a text for a person.
const MAX_SHOWN: usize = 40;
const SHA256_DIGITS: usize = 64;

const FILES_TREE: &str = "files";
const USES_TREE: &str = "file_uses";

pub(crate) type Hash = [u8; 32];

/// A file: what a record stores about it, and the content of a new one.
///
/// Nobody checked that the content agrees with the name or the media type. Never open or show a
/// file only because of them.
#[derive(Clone)]
pub struct File {
    pub(crate) name: String,
    pub(crate) media_type: String,
    pub(crate) size: u64,
    pub(crate) hash: Hash,
    /// A file from a record does not have it, see [`Snapshot::content`].
    pub(crate) content: Option<Arc<[u8]>>,
}

/// Two files are equal when a record would store the same.
impl PartialEq for File {
    fn eq(&self, other: &Self) -> bool {
        (self.hash, self.size) == (other.hash, other.size)
            && self.name == other.name
            && self.media_type == other.media_type
    }
}

impl fmt::Debug for File {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "File({self})")
    }
}

/// The name, with its middle left out when it is long, and the size: `photo.jpg (1.2 MB)`.
impl fmt::Display for File {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The ending must stay visible: a long name can hide that a file is a program.
        let count = self.name.chars().count();
        if count > MAX_SHOWN {
            let start = self.name.chars().take(MAX_SHOWN / 2);
            let end = self.name.chars().skip(count - MAX_SHOWN / 2 + 1);
            start.chain(['…']).chain(end).try_for_each(|c| f.write_char(c))?;
        } else {
            f.write_str(&self.name)?;
        }
        f.write_str(" ")?;
        match self.size {
            0..1000 => write!(f, "({} bytes)", self.size),
            1000..1_000_000 => write!(f, "({:.1} kB)", self.size as f64 / 1e3),
            _ => write!(f, "({:.1} MB)", self.size as f64 / 1e6),
        }
    }
}

impl File {
    /// Makes a file for a record. Without a media type, the ending of the name decides.
    ///
    /// The name is only a name and not a path.
    pub fn new(
        name: &str,
        media_type: Option<&str>,
        content: impl Into<Arc<[u8]>>,
    ) -> std::result::Result<Self, InputError> {
        let content = content.into();
        check_name(name)?;
        let media_type = media_type.unwrap_or_else(|| media_type_of(name));
        if !is_media_type(media_type) {
            return Err(InputError::new("the media type of the file is not valid")
                .code(ErrorCode::InvalidValue)
                .hint("write it as application/pdf, or leave it out"));
        }
        if content.len() > MAX_FILE {
            return Err(InputError::new(format!(
                "the file has {:.1} MB, and the most is {} MB",
                content.len() as f64 / f64::from(1 << 20),
                MAX_FILE >> 20
            ))
            .hint("make it smaller, or store a link to it as a string"));
        }
        Ok(Self {
            name: name.to_owned(),
            media_type: media_type.to_owned(),
            size: content.len() as u64,
            hash: sha256(&content),
            content: Some(content),
        })
    }

    /// Reads a file from the disk, see [`File::new`]. Without a name, it keeps the one on the disk.
    pub fn from_disk(path: &Path, name: Option<&str>, media_type: Option<&str>) -> Result<Self> {
        let own = path.file_name().map(|name| name.to_string_lossy());
        let name = name.or(own.as_deref()).unwrap_or_default();
        let mut content = Vec::new();
        // One byte more than the limit shows that the file is too large.
        fs::File::open(path)
            .and_then(|file| file.take(MAX_FILE as u64 + 1).read_to_end(&mut content))
            .map_err(StoreError::from)?;
        Ok(Self::new(name, media_type, content)?)
    }

    /// The name, which is never a path.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// What the caller said about the content, for example `application/pdf`.
    pub fn media_type(&self) -> &str {
        &self.media_type
    }

    /// The number of bytes.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// The content of a new file. A file from a record has none here, see [`Snapshot::content`].
    pub fn new_content(&self) -> Option<&[u8]> {
        self.content.as_deref()
    }

    /// The SHA-256 of the content.
    pub fn sha256(&self) -> [u8; 32] {
        self.hash
    }

    /// The SHA-256 of the content as 64 hexadecimal digits in small letters.
    pub fn sha256_text(&self) -> String {
        let mut text = String::with_capacity(SHA256_DIGITS);
        for byte in self.hash {
            for digit in [byte >> 4, byte & 15] {
                text.push(char::from(b"0123456789abcdef"[usize::from(digit)]));
            }
        }
        text
    }

    /// Returns `true` when the text has the form of [`File::sha256_text`]. Each hash has only one text.
    pub fn is_sha256_text(text: &str) -> bool {
        text.len() == SHA256_DIGITS && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    }

    /// Makes a file without its content from the parts that a server gives, or `None` when one is wrong.
    pub fn known(name: &str, media_type: &str, size: u64, sha256: &str) -> Option<Self> {
        if !Self::is_sha256_text(sha256) {
            return None;
        }
        let mut hash = Hash::default();
        for (i, byte) in hash.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&sha256[2 * i..2 * i + 2], 16).ok()?;
        }
        Self::stored(name, media_type, size, hash)
    }

    /// Makes a file from the parts in a record, or gives `None` for a damaged one.
    pub(crate) fn stored(name: &str, media_type: &str, size: u64, hash: Hash) -> Option<Self> {
        let is_valid =
            check_name(name).is_ok() && is_media_type(media_type) && size <= MAX_FILE as u64;
        let (name, media_type) = (name.to_owned(), media_type.to_owned());
        is_valid.then_some(Self { name, media_type, size, hash, content: None })
    }

    /// Reads `{"name": "a.pdf", "type": "application/pdf", "content": "<base64>"}`, or `text` in
    /// place of `content`. No error has the content, because it can be long.
    pub(crate) fn from_json(json: &Json) -> std::result::Result<Self, InputError> {
        let wrong = |what: &str| {
            InputError::new(format!("a file {what}")).code(ErrorCode::InvalidValue).hint(
                "write {\"name\": \"a.pdf\", \"content\": \"<base64>\"} or {\"name\": \"a.txt\", \
                 \"text\": \"...\"}; leave the field out to keep its file",
            )
        };
        let object: &Map<String, Json> = json.as_object().ok_or_else(|| wrong("is an object"))?;
        let get = |key: &str| match object.get(key) {
            None | Some(Json::Null) => Ok(None),
            Some(Json::String(text)) => Ok(Some(text.as_str())),
            Some(_) => Err(wrong(&format!("has a text for '{key}'"))),
        };
        if let Some(key) =
            object.keys().find(|key| !["name", "type", "content", "text"].contains(&key.as_str()))
        {
            let key: String = key.chars().take(40).collect();
            return Err(wrong(&format!("has no '{key}' that you can write")));
        }
        let name = get("name")?.ok_or_else(|| wrong("needs a name"))?;
        let content = match (get("content")?, get("text")?) {
            (Some(content), None) => {
                decode_base64(content).ok_or_else(|| wrong("needs a content in base64"))?
            }
            (None, Some(text)) => text.as_bytes().to_vec(),
            _ => return Err(wrong("needs a content or a text")),
        };
        Self::new(name, get("type")?, content)
    }
}

/// Refuses names that can be a path, hide their ending, or control a terminal.
fn check_name(name: &str) -> std::result::Result<(), InputError> {
    let is_wrong = |c: char| {
        c.is_control()
            || matches!(c, '/' | '\\' | ':')
            // Nobody sees these. The joiners U+200C and U+200D are a part of some languages.
            || matches!(c, '\u{AD}' | '\u{200B}' | '\u{2060}'..='\u{2064}' | '\u{FEFF}')
            // These change the direction of the text: `photo<U+202E>gpj.exe` looks like a photo.
            || matches!(c, '\u{61C}' | '\u{200E}' | '\u{200F}')
            || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{2028}'..='\u{2029}')
    };
    let is_valid = !name.trim_matches([' ', '.']).is_empty()
        && name.len() <= MAX_NAME
        && !name.contains(is_wrong);
    if is_valid {
        return Ok(());
    }
    Err(InputError::new("the name of the file is not valid").code(ErrorCode::InvalidValue).hint(
        format!("use a name such as invoice.pdf, without a path, with at most {MAX_NAME} bytes"),
    ))
}

fn is_media_type(text: &str) -> bool {
    let is_word = |word: &str| {
        !word.is_empty()
            && word.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$&-^_.+".contains(&b))
    };
    text.len() <= MAX_MEDIA_TYPE
        && text.split_once('/').is_some_and(|(kind, name)| is_word(kind) && is_word(name))
}

fn media_type_of(name: &str) -> &'static str {
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending).to_ascii_lowercase();
    match ending.as_str() {
        "pdf" => "application/pdf",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "svg" => "image/svg+xml",
        "txt" | "log" => "text/plain",
        "md" => "text/markdown",
        "csv" => "text/csv",
        "json" => "application/json",
        "zip" => "application/zip",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "mp3" => "audio/mpeg",
        "mp4" => "video/mp4",
        _ => "application/octet-stream",
    }
}

/// For each content: how much the number of its uses changes in the transaction.
pub(crate) type FileUses = BTreeMap<Hash, i64>;
/// The bytes of a content in the lists of the change and of the transaction.
const USE_COST: usize = 160;

/// The number of uses, and the size of the content.
fn read_uses(bytes: &[u8]) -> Result<(u64, u64)> {
    let (parts, rest) = bytes.as_chunks::<8>();
    match parts {
        [uses, size] if rest.is_empty() => {
            Ok((u64::from_le_bytes(*uses), u64::from_le_bytes(*size)))
        }
        _ => Err(damaged("the use of a file is not valid")),
    }
}

fn files<'v>(values: &'v [Value<'_>]) -> impl Iterator<Item = &'v File> {
    values.iter().filter_map(|value| match value {
        Value::File(file) => Some(&**file),
        _ => None,
    })
}

impl Collection {
    pub(crate) fn has_files(&self) -> bool {
        self.fields.iter().any(|field| field.ty == Type::File)
    }

    /// Only the files in a state of the history. The other values can need much memory.
    pub(crate) fn files_in(&self, state: &[u8]) -> Result<Vec<Value<'static>>> {
        if is_run(state) {
            return Ok(Vec::new());
        }
        if !self.has_files() {
            return Ok(Vec::new());
        }
        Ok(match self.state(state)? {
            State::Record(fields) => {
                let values = fields.into_iter().map(|(_, value)| value);
                values.filter(|value| matches!(value, Value::File(_))).collect()
            }
            State::Absent | State::Purged => Vec::new(),
        })
    }
}

impl Writer<'_> {
    /// Notes the files of a record, or of an earlier state. It saves the content of new files.
    pub(crate) fn add_files(&mut self, values: &[Value<'_>]) -> Result<()> {
        for file in files(values) {
            let uses = self.txn.tree(USES_TREE)?.get(&file.hash)?;
            match (uses, &file.content) {
                (Some(uses), _) if read_uses(&uses)?.1 == file.size => {}
                (None, Some(content)) => {
                    self.txn.put(FILES_TREE, &file.hash, content)?;
                    let uses = [0u64.to_le_bytes(), file.size.to_le_bytes()].concat();
                    self.txn.put(USES_TREE, &file.hash, &uses)?;
                }
                _ => {
                    let error =
                        format!("the database does not have the content of '{}'", file.name);
                    return Err(InputError::new(error).into());
                }
            }
            self.count_use(file.hash, 1);
        }
        Ok(())
    }

    pub(crate) fn remove_files(&mut self, values: &[Value<'_>]) {
        for file in files(values) {
            self.count_use(file.hash, -1);
        }
    }

    fn count_use(&mut self, hash: Hash, change: i64) {
        if !self.change_files.contains_key(&hash) {
            self.change.work.hold(USE_COST);
        }
        *self.change_files.entry(hash).or_default() += change;
    }

    /// Checks the uses at the end of one change. In a damaged file a number can be wrong, and an
    /// error at the commit would fail the changes of other callers.
    pub(crate) fn check_file_uses(&mut self) -> Result<()> {
        for (hash, change) in std::mem::take(&mut self.change_files) {
            let all = self.file_uses.entry(hash).or_default();
            *all += change;
            let stored = self.txn.tree(USES_TREE)?.get(&hash)?.ok_or_else(wrong_uses)?;
            read_uses(&stored)?.0.checked_add_signed(*all).ok_or_else(wrong_uses)?;
        }
        Ok(())
    }

    /// Writes the number of uses, and removes the content that nothing uses.
    pub(crate) fn save_file_uses(&mut self) -> Result<()> {
        for (hash, change) in std::mem::take(&mut self.file_uses) {
            let stored = self.txn.tree(USES_TREE)?.get(&hash)?.ok_or_else(wrong_uses)?;
            let (old, size) = read_uses(&stored)?;
            match old.checked_add_signed(change).ok_or_else(wrong_uses)? {
                0 => {
                    self.txn.delete(USES_TREE, &hash)?;
                    self.txn.delete(FILES_TREE, &hash)?;
                }
                new if new != old => {
                    let uses = [new.to_le_bytes(), size.to_le_bytes()].concat();
                    self.txn.put(USES_TREE, &hash, &uses)?;
                }
                _ => {}
            }
        }
        Ok(())
    }
}

impl Snapshot {
    /// Reads the content of a file that is in a record or in the history.
    pub fn content(&self, file: &File) -> Result<Vec<u8>> {
        if let Some(content) = &file.content {
            return Ok(content.to_vec());
        }
        match read_content(self, &file.hash, file.size)? {
            Some(content) => Ok(content.to_vec()),
            None => {
                let error = format!("the database does not have the content of '{}'", file.name);
                Err(InputError::new(error).into())
            }
        }
    }

    /// Finds the file in a field of a record.
    pub fn file(&self, collection: &str, id: u64, field: &str) -> Result<File> {
        let source = self.catalog().collection(collection)?;
        let f = source.field(field)?;
        if source.fields[f].ty != Type::File {
            let error = format!("'{field}' of {collection} is a {}", source.fields[f].ty);
            return Err(InputError::new(error)
                .hint("only a field of the type file has one")
                .into());
        }
        let bytes = self.stored(source, id)?;
        let bytes = bytes.ok_or_else(|| {
            InputError::new(format!("{collection} has no record {id}"))
                .code(ErrorCode::RecordNotFound)
        })?;
        match Reader::new(&bytes, 0).nth(f)? {
            Value::File(file) => Ok(*file),
            _ => Err(InputError::new(format!("{collection} {id} has no {field}"))
                .code(ErrorCode::RecordNotFound)
                .into()),
        }
    }
}

/// Makes sure that each content is right, and that the records and the history use it.
pub(crate) fn check_files(snapshot: &Snapshot) -> Result<()> {
    let mut found: BTreeMap<Hash, (u64, u64)> = BTreeMap::new();
    let mut note = |values: &[Value<'_>]| {
        for file in files(values) {
            let (uses, size) = found.entry(file.hash).or_insert((0, file.size));
            if *size != file.size {
                return Err(damaged("a file has two sizes"));
            }
            *uses += 1;
        }
        Ok(())
    };
    for collection in snapshot.catalog().collections.iter().filter(|c| c.has_files()) {
        let records = snapshot.records(collection)?;
        let mut range = records.range(&[], None, Direction::Forward)?;
        while let Some(entry) = range.next_entry()? {
            let bytes = entry.value()?;
            let mut reader = Reader::new(&bytes, 0);
            let values = collection.fields.iter().map(|_| reader.value());
            note(&values.collect::<Result<Vec<_>>>()?)?;
        }
        let states = snapshot.tree(&collection.history_tree())?;
        let mut range = states.range(&[], None, Direction::Forward)?;
        while let Some(entry) = range.next_entry()? {
            note(&collection.files_in(&entry.value()?)?)?;
        }
    }
    let (uses, contents) = (snapshot.tree(USES_TREE)?, snapshot.tree(FILES_TREE)?);
    let count = found.len() as u64;
    if (uses.len(), contents.len()) != (count, count) {
        return Err(damaged("the database has files that no record uses, or some are missing"));
    }
    for (hash, wanted) in found {
        let stored = uses.get(&hash)?.ok_or_else(|| damaged("the use of a file is missing"))?;
        if read_uses(&stored)? != wanted {
            return Err(wrong_uses());
        }
        let content = read_content(snapshot, &hash, wanted.1)?;
        let content = content.ok_or_else(|| damaged("a file is missing"))?;
        if sha256(&content) != hash {
            return Err(damaged("the content of a file is wrong"));
        }
    }
    Ok(())
}

/// Compares the size first, because a prepared database can have a value of 2 GiB here.
fn read_content(snapshot: &Snapshot, hash: &Hash, size: u64) -> Result<Option<Bytes>> {
    let contents = snapshot.tree(FILES_TREE)?;
    match contents.value_len(hash)? {
        Some(len) if len as u64 != size => Err(damaged("a file has a wrong size")),
        Some(_) => Ok(contents.get(hash)?),
        None => Ok(None),
    }
}

/// Writes the content of a file to a new file on the disk. Only the user can read it, and nobody
/// can run it as a program. It never replaces a file, and an error leaves no part of the new one.
pub fn write_copy(path: &Path, content: &[u8]) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    let result = file.write_all(content).and_then(|()| file.sync_all());
    if result.is_err() {
        drop(file);
        let _ = fs::remove_file(path);
    }
    result
}

fn wrong_uses() -> crate::Error {
    damaged("the number of uses of a file is wrong")
}

fn damaged(what: &str) -> crate::Error {
    StoreError::Corrupt(what.into()).into()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    #[test]
    fn a_name_is_not_a_path_and_shows_its_ending() {
        let new = |name: &str| File::new(name, None, &b"x"[..]);
        for name in ["a.pdf", "Rechnung März (2).pdf", ".profile", "请款单.pdf", &"a".repeat(255)]
        {
            assert!(new(name).is_ok(), "{name}");
        }
        for name in [
            "",
            ".",
            "..",
            " ",
            "/etc/passwd",
            "..\\a",
            "C:a",
            "a\0",
            "a\nb",
            "photo\u{202E}gpj.exe",
            "a\u{61C}.pdf",
            "a\u{200B}.pdf",
            "\u{FEFF}a.pdf",
            &"a".repeat(256),
        ] {
            assert!(new(name).is_err(), "{name}");
        }
        let hidden = format!("invoice.pdf{}.exe", " ".repeat(200));
        let shown = new(&hidden).unwrap().to_string();
        assert!(shown.starts_with("invoice.pdf ") && shown.ends_with(".exe (1 bytes)"), "{shown}");
        assert_eq!(shown.chars().count(), MAX_SHOWN + " (1 bytes)".len());
        assert_eq!(new("A.PDF").unwrap().media_type(), "application/pdf");
        for wrong in ["", "pdf", "a/", "a/b\r\nSet-Cookie: x", "text/html; charset=x"] {
            assert!(File::new("a", Some(wrong), &b""[..]).is_err(), "{wrong}");
        }
    }
}
