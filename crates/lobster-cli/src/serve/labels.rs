//! Labels: names for the new records of one load, so that later lines can link to them.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

use lobster_core::{BrokenLink, Error, ErrorCode, InputError, Result, Type, Writer, id_from_text};
use serde::Deserialize;
use serde_json::{Map, Value as Json};

use crate::changes::{Change, at};

/// The most labels in one load.
pub const MAX_LABELS: usize = 100_000;
/// The most characters of a label.
const MAX_LABEL: usize = 64;
/// The bytes in an answer for a label, without its text: `"":"9223372036854775807",`.
const IN_ANSWER: usize = 25;
/// The bytes in an answer for all other members.
const REST: usize = 256;
/// The memory for a label in the table, without its text. A node of the tree can be half empty.
const IN_TABLE: usize = 160;
/// The memory for a line in [`Labels::jumps`].
pub const IN_JUMPS: usize = size_of::<(u32, u64)>();

/// The labels of a body, before the load runs.
#[derive(Default)]
pub struct Count {
    pub labels: usize,
    bytes: usize,
}

impl Count {
    /// Counts the label of a line of correct JSON. A wrong one gets its error when the line runs.
    pub fn add(&mut self, line: &[u8]) {
        #[derive(Deserialize)]
        struct Line<'a> {
            #[serde(borrow, rename = "ref")]
            label: Cow<'a, str>,
        }
        if !super::load::has_name(line, b"\"ref\"") {
            return;
        }
        if let Ok(line) = serde_json::from_slice::<Line<'_>>(line) {
            self.labels += 1;
            self.bytes += line.label.len();
        }
    }

    /// The memory for the table.
    pub fn table(&self) -> usize {
        self.labels * IN_TABLE + self.bytes
    }

    /// The most bytes of the answer.
    pub fn answer(&self) -> usize {
        REST + self.labels * IN_ANSWER + self.bytes
    }
}

struct Target {
    /// [`Made::number`]
    collection: u32,
    id: u64,
}

/// The new records of a collection.
struct Made {
    number: u32,
    /// The id that the next one gets, when no trigger takes it.
    next: u64,
}

/// The new records of a load that runs.
#[derive(Default)]
pub struct Labels {
    known: BTreeMap<String, Target>,
    collections: HashMap<String, Made>,
    /// The lines whose new record did not get the id [`Made::next`]. With them, [`Self::find`] knows the
    /// ids of all lines. A trigger can put each line here.
    jumps: Vec<(u32, u64)>,
    /// The lines of the load, so [`Self::jumps`] takes its memory one time and never more.
    lines: usize,
}

/// It is the same error for each label that cannot be used, so it tells nothing about a trigger.
fn unknown() -> InputError {
    InputError::new(
        "no earlier line of this load has this label for a record of the right collection",
    )
}

/// The label in the value of a link.
fn label_in(value: &Json) -> Option<&str> {
    let object = value.as_object().filter(|object| object.len() == 1)?;
    Some(object.get("ref")?.as_str().unwrap_or_default())
}

fn id_in(value: &Json) -> Option<u64> {
    value.as_u64().or_else(|| id_from_text(value.as_str()?))
}

/// The id that the client chose for a new record.
fn own_id(record: &Map<String, Json>) -> Option<u64> {
    id_in(record.get("id")?)
}

impl Labels {
    /// For a load with so many lines. Each one counts [`IN_JUMPS`] bytes.
    pub fn new(lines: usize) -> Self {
        Self { lines, ..Self::default() }
    }

    /// Checks the label of a new record, and takes it out of the change.
    pub fn take(&self, change: &mut Change) -> Result<Option<String>> {
        let Change::Insert { label, record, .. } = change else { return Ok(None) };
        let Some(label) = label.take() else { return Ok(None) };
        let is_usual = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-');
        let error = if !(1..=MAX_LABEL).contains(&label.len()) || !label.bytes().all(is_usual) {
            "a label has 1 to 64 of the characters A-Z, a-z, 0-9, _ and -"
        } else if record.get("id").is_some_and(|id| !id.is_null()) {
            "a record with a label cannot have an id: the server chooses it"
        } else if self.known.contains_key(&label) {
            "an earlier line of this load has this label already"
        } else {
            return Ok(Some(label));
        };
        Err(InputError::new(error).into())
    }

    /// Puts ids in the place of the labels in links. Returns the fields that had one.
    pub fn resolve(&self, writer: &Writer<'_>, change: &mut Change) -> Result<Vec<String>> {
        let mut own = Vec::new();
        let (Change::Insert { collection, record, .. } | Change::Update { collection, record, .. }) =
            change
        else {
            return Ok(own);
        };
        if !record.values().any(Json::is_object) {
            return Ok(own);
        }
        // The write itself has the errors about names.
        let Ok(source) = writer.catalog().collection(collection) else { return Ok(own) };
        for (name, value) in record.iter_mut() {
            let field = source.fields.iter().find(|field| field.name == *name);
            let Some(Type::Link(target)) = field.map(|field| &field.ty) else { continue };
            let Some(label) = label_in(value) else { continue };
            let Some(id) = self.id(label, target) else {
                // A missing right is more important.
                writer.check_right(collection, None)?;
                return Err(unknown().into());
            };
            *value = id.into();
            own.push(name.clone());
        }
        Ok(own)
    }

    fn id(&self, label: &str, collection: &str) -> Option<u64> {
        let target = self.known.get(label)?;
        let made = self.collections.get(collection)?;
        (made.number == target.collection).then_some(target.id)
    }

    /// Remembers the new record of the line with the position `i`.
    pub fn add(&mut self, i: usize, change: &Change, label: Option<String>, id: u64) {
        let Change::Insert { collection, record, .. } = change else { return };
        if !self.collections.contains_key(collection) {
            let made = Made { number: self.collections.len() as u32, next: 0 };
            self.collections.insert(collection.clone(), made);
        }
        let Some(made) = self.collections.get_mut(collection) else { return };
        if made.next != id && own_id(record).is_none() {
            if self.jumps.is_empty() {
                self.jumps.reserve_exact(self.lines);
            }
            self.jumps.push((i as u32, id));
        }
        made.next = made.next.max(id + 1);
        if let Some(label) = label {
            self.known.insert(label, Target { collection: made.number, id });
        }
    }

    /// The member `refs` of the answer with a comma: the id of each label whose record the client can
    /// read. It has room for the rest of the answer.
    pub fn json(&self, writer: &Writer<'_>, count: &Count) -> Result<String> {
        let mut names = vec![""; self.collections.len()];
        for (name, made) in &self.collections {
            names[made.number as usize] = name;
        }
        let mut out = String::with_capacity(count.answer());
        out.push_str(",\"refs\":{");
        let mut comma = "";
        for (label, target) in &self.known {
            if writer.can_read(names[target.collection as usize], target.id)? {
                // It cannot fail for a text.
                let _ = write!(out, "{comma}\"{label}\":\"{}\"", target.id);
                comma = ",";
            }
        }
        out.push('}');
        Ok(out)
    }

    /// Gives an error about a broken link the position of its line, and takes away the ids. The engine
    /// finds such a link at the end, and it can have an id that the client does not know.
    pub fn place(&self, error: Error, changes: impl Iterator<Item = (usize, Change)>) -> Error {
        let Error::Input(InputError { link: Some(link), .. }) = &error else { return error };
        let lost = InputError::new("a link goes to a record that does not exist");
        let lost = lost.code(ErrorCode::BrokenLink);
        match self.find(link, changes) {
            Some((i, true)) => at(unknown().into(), i),
            Some((i, false)) => at(lost.into(), i),
            None => lost.into(),
        }
    }

    /// Finds the last line that wrote the link, or the line that deleted its target. It is `true` when
    /// the line has a label. `None` means that a trigger or a default made the link.
    fn find(
        &self,
        link: &BrokenLink,
        changes: impl Iterator<Item = (usize, Change)>,
    ) -> Option<(usize, bool)> {
        let is = |place: &(String, u64), name: &str, id: u64| place.0 == name && place.1 == id;
        let mut next: HashMap<String, u64> = HashMap::new();
        let mut jumps = self.jumps.iter().peekable();
        let (mut wrote, mut deleted) = (None, None);
        // Returns `None` when the line does not write the field, and `Some(None)` when it writes
        // another value than the link has at the end.
        let written = |i: usize, record: &Map<String, Json>| {
            let value = record.get(&link.field)?;
            let (to, is_label) = match label_in(value) {
                Some(label) => (self.known.get(label).map(|target| target.id), true),
                None => (id_in(value), false),
            };
            Some((to == Some(link.to.1)).then_some((i, is_label)))
        };
        for (i, change) in changes {
            match change {
                Change::Insert { collection, record, .. } => {
                    let jump = jumps.next_if(|(line, _)| *line as usize == i);
                    let next = next.entry(collection.clone()).or_default();
                    let id = own_id(&record).or(jump.map(|(_, id)| *id)).unwrap_or(*next);
                    *next = (*next).max(id.saturating_add(1));
                    if is(&link.from, &collection, id) {
                        wrote = written(i, &record).flatten();
                    }
                }
                Change::Update { collection, id, record, .. } => {
                    if is(&link.from, &collection, id)
                        && let Some(line) = written(i, &record)
                    {
                        wrote = line;
                    }
                }
                Change::Delete { collection, id, .. } if is(&link.to, &collection, id) => {
                    deleted = Some((i, false));
                }
                _ => {}
            }
        }
        wrote.or(deleted)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    fn change(text: &str) -> Change {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn the_count_is_never_smaller_than_the_answer() {
        let mut count = Count::default();
        let label = "x".repeat(MAX_LABEL);
        count.add(format!(r#"{{"op":"insert","ref":"{label}"}}"#).as_bytes());
        assert_eq!((count.labels, count.bytes), (1, MAX_LABEL));
        // These have no label of their own.
        for line in [r#"{"record":{"to":{"ref":"a"}}}"#, r#"{"ref":1}"#, "[]", r#"{"a":"ref"}"#] {
            count.add(line.as_bytes());
        }
        // A name can also be written in another way.
        count.add(br#"{"\u0072ef":"t"}"#);
        assert_eq!((count.labels, count.bytes), (2, MAX_LABEL + 1));
        assert_eq!(format!("\"\":\"{}\",", i64::MAX).len(), IN_ANSWER);
    }

    #[test]
    fn a_late_error_finds_its_line() {
        let lines = [
            r#"{"op":"insert","collection":"a","record":{}}"#,
            r#"{"op":"insert","collection":"b","record":{"id":"7","to":"3"}}"#,
            r#"{"op":"insert","collection":"a","ref":"t","record":{}}"#,
            r#"{"op":"insert","collection":"b","record":{"to":{"ref":"t"}}}"#,
            r#"{"op":"update","collection":"b","id":"2","record":{"to":"9"}}"#,
            r#"{"op":"delete","collection":"a","id":"4"}"#,
        ];
        let mut labels = Labels::new(lines.len());
        // A trigger took the ids 41 and 42.
        for (i, id) in [(1, 40), (2, 7), (3, 43), (4, 8)] {
            let mut change = change(lines[i - 1]);
            let label = labels.take(&mut change).unwrap();
            labels.add(i, &change, label, id);
        }
        let find = |from: u64, to: u64| {
            let link =
                BrokenLink { from: ("b".into(), from), field: "to".into(), to: ("a".into(), to) };
            labels.find(&link, (1..).zip(lines.iter().map(|line| change(line))))
        };
        assert_eq!(find(7, 3), Some((2, false)));
        assert_eq!(find(8, 43), Some((4, true)));
        assert_eq!(find(2, 9), Some((5, false)));
        assert_eq!(find(2, 4), Some((6, false)));
        assert_eq!(find(3, 5), None);
        // A trigger or a default changed the link of these lines.
        assert_eq!(find(7, 5), None);
        assert_eq!(find(8, 5), None);
        assert_eq!(find(2, 3), None);
        // The deleted record still has a line.
        assert_eq!(find(7, 4), Some((6, false)));
    }

    #[test]
    fn the_table_of_ids_does_not_grow() {
        let lines = 1000;
        let mut labels = Labels::new(lines);
        let line = change(r#"{"op":"insert","collection":"a","record":{}}"#);
        // A trigger takes an id after each line.
        for i in 0..lines {
            labels.add(i, &line, None, 2 * i as u64 + 1);
        }
        assert_eq!((labels.jumps.len(), labels.jumps.capacity()), (lines, lines));
    }
}
