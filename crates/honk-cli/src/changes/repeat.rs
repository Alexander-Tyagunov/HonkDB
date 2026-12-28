//! A write with a key. When the client sends it again, it gets the answer of the first try.

#![allow(dead_code, reason = "the fuzz target does not use it")]

use honk_core::{
    Access, Catalog, Database, ErrorCode, InputError, Known, RequestKey, Result, SavedAnswer,
    Timestamp, Writer,
};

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
/// The key comes before each name in the request, because a name can be another one now. `can_repeat`
/// says if the client still has the rights for this answer.
pub fn find(
    writer: &Writer<'_>,
    key: &RequestKey,
    now: Timestamp,
    can_repeat: impl FnOnce(&SavedAnswer) -> Result<bool>,
) -> Result<Option<Once<SavedAnswer>>> {
    match writer.known(key, now)? {
        Known::New => {
            let has_place = writer.has_place_for_answer(key, now)?;
            Ok((!has_place).then_some(Once::Full))
        }
        Known::OtherRequest => Ok(Some(Once::OtherRequest)),
        Known::Saved(answer) if can_repeat(&answer)? => Ok(Some(Once::Repeated(answer))),
        Known::Saved(_) => Err(answer_unavailable().into()),
    }
}

/// The error for a client that can't have the answer of its saved write any more.
pub fn answer_unavailable() -> InputError {
    InputError::new("This write was saved earlier. Its answer can't be shown.")
        .code(ErrorCode::SavedAnswerUnavailable)
        .hint("do not send the write again with a new key, because it is saved")
}

/// Looks for the key of a client whose role is gone, before the error about the role. When the write is
/// saved, the client must learn it, or it sends the write again with another key. A client whose role
/// does not work gets only the error about the role.
pub fn check_saved(
    writer: &Writer<'_>,
    author: &Author,
    key: &RequestKey,
    now: Timestamp,
) -> Result<()> {
    let is_gone = |access: &Access| !has_role(writer.catalog(), access);
    if author.sight.access.as_ref().is_some_and(is_gone) {
        find(writer, key, now, |_| Ok(false))?;
    }
    Ok(())
}

/// Returns `false` when the owner removed the role of a client.
pub fn has_role(catalog: &Catalog, access: &Access) -> bool {
    catalog.roles.iter().any(|role| role.name == access.role)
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
            Change::Remember(_) | Change::Forget(_) => writer.check_note_right(),
            _ => change.check_client(self.author, self.is_dry),
        };
        right.map_err(|error| at(error, i))
    }

    /// Returns `true` when the client can still do a change of this kind. The collections of the
    /// records are in the saved answer.
    pub fn can_repeat(&self, change: &Change) -> bool {
        change.check_client(self.author, false).is_ok()
    }
}

impl Change {
    /// The same as [`Run::can_repeat`] for the name in the request. It is only for an answer that has
    /// no numbers of collections.
    pub fn can_repeat_name(&self, writer: &Writer<'_>) -> bool {
        match self {
            Self::Insert { collection, .. }
            | Self::Update { collection, .. }
            | Self::Delete { collection, .. } => writer.can_repeat(collection),
            _ => true,
        }
    }
}

impl Changes {
    /// The same as [`Changes::save_as`], but the changes run only once for each key. `now` is the clock
    /// for the age of the keys.
    pub fn save_once(
        mut self,
        db: &Database,
        author: Author,
        form: Form,
        key: RequestKey,
        now: impl Fn() -> Timestamp + Send + 'static,
    ) -> Result<Once<String>> {
        if self.dry_run {
            return self.show(db, &author, form).map(Once::New);
        }
        if self.needs_vectors(db, &author)? {
            self.add_vectors(&author)?;
        }
        let has_role = author.sight.access.is_some();
        let is_alone = self.needs_turn();
        commit(db, is_alone, move |writer: &mut Writer<'_>| {
            let now = now();
            check_saved(writer, &author, &key, now)?;
            let run = self.start(writer, &author, form)?;
            let found = find(writer, &key, now, |answer| {
                let has_rights = self.changes.iter().all(|change| run.can_repeat(change));
                let by_name = || self.changes.iter().all(|change| change.can_repeat_name(writer));
                Ok(has_rights && writer.can_have_answer(answer).unwrap_or_else(by_name))
            })?;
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
}
