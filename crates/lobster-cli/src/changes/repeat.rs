//! A write with a key. When the client sends it again, it gets the answer of the first try.

#![allow(dead_code, reason = "the fuzz target does not use it")]

use lobster_core::{Database, Known, RequestKey, Result, SavedAnswer, Timestamp, Writer};

use super::{Author, Change, Changes, Form, Run, at, commit, start_of};

/// What happened to a write with a key.
pub enum Once<T> {
    /// It is saved now.
    New(T),
    /// It was saved before, and nothing happened now.
    Repeated(T),
    /// The client used the key for another request, and nothing happened now.
    OtherRequest,
    /// The client must wait, because the file has too many of its keys. Nothing happened now.
    Full,
}

/// Looks for the key in the transaction of the write. Returns `None` when the write can run.
///
/// `check_rights` looks at the rights that the write needs, with the errors of a new write. It comes
/// before each result that tells about the key.
pub fn find(
    writer: &Writer<'_>,
    key: &RequestKey,
    now: Timestamp,
    check_rights: impl FnOnce() -> Result<()>,
) -> Result<Option<Once<SavedAnswer>>> {
    let known = writer.known(key, now)?;
    if known == Known::New {
        let has_place = writer.has_place_for_answer(key, now)?;
        return Ok((!has_place).then_some(Once::Full));
    }
    check_rights()?;
    Ok(Some(match known {
        Known::Saved(answer) => Once::Repeated(answer),
        _ => Once::OtherRequest,
    }))
}

impl Run<'_> {
    /// Checks the right to do a change, but not the change: its record can be another one now.
    pub fn check_right(&self, writer: &Writer<'_>, i: usize, change: &Change) -> Result<()> {
        let right = match change {
            Change::Insert { collection, .. } => writer.check_right(collection, None),
            Change::Update { collection, expected, .. }
            | Change::Delete { collection, expected, .. } => {
                writer.check_right(collection, expected.as_ref())
            }
            _ => change.check_client(self.author, self.is_dry),
        };
        right.map_err(|error| at(error, i))
    }
}

impl Changes {
    /// The same as [`Changes::save_as`], but the changes run only once for each key. `now` is the clock
    /// for the age of the keys.
    pub fn save_once(
        self,
        db: &Database,
        author: Author,
        form: Form,
        key: RequestKey,
        now: impl Fn() -> Timestamp + Send + 'static,
    ) -> Result<Once<String>> {
        if self.dry_run {
            return self.show(db, &author, form).map(Once::New);
        }
        let has_role = author.access.is_some();
        let is_alone = self.needs_turn();
        commit(db, is_alone, move |writer: &mut Writer<'_>| {
            let now = now();
            let run = self.start(writer, &author, form)?;
            let found = find(writer, &key, now, || self.check_rights(&run, writer))?;
            Ok(match found {
                None => {
                    let mut saved = self.count_time(|| self.run_all(run, writer))?;
                    let defaults = saved.defaults_json(writer.catalog(), form)? + &self.note();
                    writer.keep_answer(&key, now, saved.answer.clone())?;
                    Once::New(saved.json(&defaults, form, has_role))
                }
                Some(Once::New(answer) | Once::Repeated(answer)) => {
                    let answer = writer.answer_for_client(answer)?;
                    let mut json = start_of(&answer, form, has_role);
                    if answer.had_defaults {
                        json.push_str(r#","defaults_complete":false"#);
                    }
                    json.push_str(&self.note());
                    json.push('}');
                    Once::Repeated(json)
                }
                Some(Once::OtherRequest) => Once::OtherRequest,
                Some(Once::Full) => Once::Full,
            })
        })
    }

    /// As in a new write, the comparisons come first.
    fn check_rights(&self, run: &Run<'_>, writer: &Writer<'_>) -> Result<()> {
        let all = || self.changes.iter().enumerate();
        let mut in_order = all().filter(|(_, change)| change.has_expected()).chain(all());
        in_order.try_for_each(|(i, change)| run.check_right(writer, i, change))
    }
}
