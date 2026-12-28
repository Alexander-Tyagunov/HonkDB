//! The limits for the text of a `json` value.
//!
//! The file keeps this text as it is, and other programs read it. Some of them fail at a number such as
//! `1e-9999999999999999999999`, or need much memory for it, and then they cannot read the record. Many
//! also stop at some number of lists in each other.

use crate::error::{ErrorCode, InputError};
use crate::{Field, Value};

/// The most lists and objects in each other. An answer has a few more around the value.
pub(crate) const MAX_LEVELS: usize = 64;
/// Each 64-bit float is far inside.
const MAX_EXPONENT: u32 = 400;
/// All digits of a number, also the ones of its exponent.
const MAX_DIGITS: usize = 1000;

/// Checks the `json` values that a write gives to a record. Each write goes through here, also the one
/// of a trigger. Only an undo does not, because it gives back exactly what was there before.
///
/// A value that stays the same is not checked: an earlier version could save it, and it must not stop a
/// change of another field.
///
/// `is_checked` tells for a position that [`check`] saw this value a moment ago, when the writer read it
/// from JSON. A long text would only cost the same time again.
pub(crate) fn check_new(
    fields: &[Field],
    old: Option<&[Value<'_>]>,
    new: &[Value<'_>],
    is_checked: impl Fn(usize) -> bool,
) -> Result<(), InputError> {
    for (f, (field, value)) in fields.iter().zip(new).enumerate() {
        if let Value::Json(text) = value
            && old.is_none_or(|old| old.get(f) != Some(value))
        {
            if is_checked(f) {
                debug_assert!(check(text).is_ok(), "nobody checked '{}'", field.name);
                continue;
            }
            check(text).map_err(|error| error.context(format!("field '{}'", field.name)))?;
        }
    }
    Ok(())
}

/// Refuses JSON with too many levels, or with a number outside the limits. The text must be correct
/// JSON.
pub(crate) fn check(json: &str) -> Result<(), InputError> {
    let mut rest = json.as_bytes();
    let mut levels = 0_usize;
    let starts = |byte: &u8| matches!(byte, b'"' | b'-' | b'0'..=b'9' | b'[' | b']' | b'{' | b'}');
    while let Some(start) = rest.iter().position(starts) {
        rest = &rest[start..];
        let length = match rest[0] {
            b'"' => string_length(rest),
            b'[' | b'{' => {
                levels += 1;
                if levels > MAX_LEVELS {
                    return Err(too_deep());
                }
                1
            }
            b']' | b'}' => {
                levels = levels.saturating_sub(1);
                1
            }
            _ => {
                let is_part =
                    |byte: &u8| matches!(byte, b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E');
                let length = rest.iter().position(|byte| !is_part(byte)).unwrap_or(rest.len());
                check_number(&rest[..length])?;
                length
            }
        };
        rest = &rest[length..];
    }
    Ok(())
}

fn too_deep() -> InputError {
    let error = format!("a json value has more than {MAX_LEVELS} lists or objects in each other");
    InputError::new(error).code(ErrorCode::InvalidValue).hint("keep the inner part as a text")
}

fn check_number(number: &[u8]) -> Result<(), InputError> {
    if number.iter().filter(|byte| byte.is_ascii_digit()).count() > MAX_DIGITS {
        return Err(refused(format!("a number in a json value has more than {MAX_DIGITS} digits")));
    }
    let mut parts = number.splitn(2, |byte| matches!(byte, b'e' | b'E'));
    // Without the zeros in front, a longer exponent is always larger. So no number is too big to read.
    let digits = parts.nth(1).unwrap_or_default().iter().filter(|byte| byte.is_ascii_digit());
    let mut digits = digits.skip_while(|digit| **digit == b'0');
    let exponent = digits.try_fold(0, |sum, digit| {
        Some(sum * 10 + u32::from(digit - b'0')).filter(|sum| *sum <= MAX_EXPONENT)
    });
    exponent.map(|_| ()).ok_or_else(|| {
        let range = format!("-{MAX_EXPONENT} to {MAX_EXPONENT}");
        refused(format!("a number in a json value has an exponent outside {range}"))
    })
}

fn refused(message: String) -> InputError {
    InputError::new(message).code(ErrorCode::InvalidValue).hint("write it as a text, in quotes")
}

/// The number of bytes of the string at the start of the text, with both quotes.
fn string_length(text: &[u8]) -> usize {
    let mut at = 1;
    while let Some(found) = text.get(at..).unwrap_or_default().iter().position(is_mark) {
        at += found;
        if text[at] == b'"' {
            return at + 1;
        }
        at += 2;
    }
    text.len()
}

fn is_mark(byte: &u8) -> bool {
    matches!(byte, b'"' | b'\\')
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;
    use crate::{Database, Error, History, Trigger, Type, Writer, keys, record};

    fn lists(levels: usize) -> Value<'static> {
        Value::Json(format!("{}1{}", "[".repeat(levels), "]".repeat(levels)).into())
    }

    /// Changes a record without a check, as an earlier version did.
    fn put_old(w: &mut Writer<'_>, id: u64, values: &[Value<'_>]) -> crate::Result<()> {
        let notes = w.catalog.collections[0].clone();
        let bytes = record::encode(&notes.fields, values);
        w.txn.put(&notes.records_tree(), &keys::record(id), &bytes)?;
        Ok(())
    }

    #[test]
    fn only_a_new_value_of_a_record_has_the_limit() {
        let dir = std::env::temp_dir().join(format!("honk-levels-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::create(dir.join("a.honk")).unwrap();
        db.change(|w| {
            w.set_history(Some(History { days: None }))?;
            for name in ["notes", "copies"] {
                let fields = vec![Field::new("data", Type::Json), Field::new("n", Type::Int)];
                w.create_collection(name, fields)?;
            }
            Ok(())
        })
        .unwrap();
        let refuse = |result: crate::Result<()>| {
            let Err(Error::Input(error)) = result else { panic!("{result:?}") };
            assert_eq!(error.code, ErrorCode::InvalidValue);
            assert!(error.message.contains("more than 64 lists or objects"), "{}", error.message);
        };
        let last = || db.read().unwrap().changes(None, 1).unwrap()[0].number;
        let undo = |number: u64| db.change(move |w| w.undo(number).map(drop));
        let data = || {
            let snapshot = db.read().unwrap();
            let record = snapshot.get("notes", 1).unwrap().unwrap();
            record.value("data").unwrap().into_owned()
        };

        // A program that uses the library writes the values itself.
        let insert = |levels: usize| {
            db.change(move |w| w.insert("notes", None, &[lists(levels), Value::Null]).map(drop))
        };
        refuse(insert(MAX_LEVELS + 1));
        insert(MAX_LEVELS).unwrap();
        let update = |f: usize, value: Value<'static>| {
            db.change(move |w| w.update("notes", 1, &[(f, value.clone())]))
        };
        refuse(update(0, lists(MAX_LEVELS + 1)));
        assert_eq!(data(), lists(MAX_LEVELS));

        // An old value stays, and no trigger copies it.
        db.change(|w| put_old(w, 1, &[lists(100), Value::Null])).unwrap();
        let rule = "on update do insert copies { data: data }".to_owned();
        let trigger = Trigger { name: "copy".into(), rule };
        db.change(move |w| w.set_triggers("notes", vec![trigger.clone()])).unwrap();
        refuse(update(1, Value::Int(1)));
        // The values of a request are checked already, but not the ones of the trigger that it starts.
        let request = serde_json::json!({ "n": 1 });
        refuse(db.change(move |w| w.update_json("notes", 1, request.as_object().unwrap())));
        db.change(|w| w.set_triggers("notes", Vec::new())).unwrap();
        update(1, Value::Int(2)).unwrap();
        undo(last()).unwrap();
        assert_eq!(data(), lists(100));
        update(0, lists(1)).unwrap();
        undo(last()).unwrap();
        assert_eq!(data(), lists(100));
        db.change(|w| w.delete("notes", 1)).unwrap();
        // The same transaction has the check again after the undo.
        let number = last();
        refuse(db.change(move |w| {
            w.undo(number)?;
            w.insert("notes", None, &[lists(100), Value::Null]).map(drop)
        }));
        undo(number).unwrap();
        assert_eq!(data(), lists(100));
        refuse(insert(100));
        db.check().unwrap();
        // Windows keeps the folder while the file is open.
        drop(db);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The writer does not look twice at a value that came from JSON. That must not count for another
    /// value at the same position: of a trigger, of a default, or of the next record.
    #[test]
    fn a_checked_value_says_nothing_about_another_one() {
        let dir = std::env::temp_dir().join(format!("honk-checked-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::create(dir.join("a.honk")).unwrap();
        db.change(|w| {
            for name in ["notes", "copies"] {
                let fields = vec![Field::new("data", Type::Json), Field::new("n", Type::Int)];
                w.create_collection(name, fields)?;
            }
            w.insert("notes", None, &[lists(1), Value::Null])?;
            put_old(w, 1, &[lists(100), Value::Null])
        })
        .unwrap();
        let refuse = |result: crate::Result<()>| {
            let Err(Error::Input(error)) = result else { panic!("{result:?}") };
            assert!(error.message.contains("more than 64 lists or objects"), "{}", error.message);
        };
        type Object = serde_json::Map<String, serde_json::Value>;
        let good = || serde_json::from_str::<Object>(r#"{ "data": [1], "n": 1 }"#).unwrap();
        let without = || serde_json::from_str::<Object>(r#"{ "n": 1 }"#).unwrap();

        // The trigger writes to the same position of another collection.
        let set = |rule: &str| {
            let trigger = Trigger { name: "copy".into(), rule: rule.to_owned() };
            db.change(move |w| w.set_triggers("notes", vec![trigger.clone()])).unwrap();
        };
        set("on update do insert copies { data: old.data }");
        refuse(db.change(move |w| w.update_json("notes", 1, &good())));
        // This one writes to a record of the same collection.
        set("on insert do update notes where id = 1 set n = 2; insert copies { data: new.data }");
        db.change(move |w| w.insert_json("notes", &good()).map(drop)).unwrap();
        db.change(|w| w.set_triggers("notes", Vec::new())).unwrap();

        // The next record of the same change.
        refuse(db.change(move |w| {
            w.insert_json("notes", &good())?;
            w.insert("notes", None, &[lists(100), Value::Null]).map(drop)
        }));
        refuse(db.change(move |w| {
            w.update_json("notes", 1, &good())?;
            w.update("notes", 1, &[(0, lists(100))])
        }));

        // A default of an earlier version, for a record after one that has its own value.
        refuse(db.change(move |w| {
            w.insert_json("notes", &good())?;
            let Value::Json(text) = lists(100) else { panic!("no json") };
            w.catalog.collections[0].fields[0].default = serde_json::from_str(&text).ok();
            w.insert_json("notes", &without()).map(drop)
        }));
        let count = db.query("notes | agg count()", &crate::QueryOptions::default()).unwrap();
        assert_eq!(count.rows[0][0].to_string(), "2");
        db.check().unwrap();
        // Windows keeps the folder while the file is open.
        drop(db);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_number_has_limits() {
        let zeros = |n: usize| "0".repeat(n);
        let nines = |n: usize| "9".repeat(n);
        let good = [
            "0".to_owned(),
            "-0".to_owned(),
            "1.50".to_owned(),
            "1e400".to_owned(),
            "1E+400".to_owned(),
            "-1.5e-400".to_owned(),
            "0e400".to_owned(),
            "1e0".to_owned(),
            format!("1e-{}400", zeros(900)),
            format!("1e{}", zeros(999)),
            nines(1000),
            format!("-0.{}", nines(999)),
        ];
        let bad = [
            "1e401".to_owned(),
            "1E+401".to_owned(),
            "-1.5e-401".to_owned(),
            "0e401".to_owned(),
            "1e-999999999".to_owned(),
            "1e-9999999999999999999999".to_owned(),
            "0e9999999999999999999999".to_owned(),
            // With an overflow of 32 or 64 bits, these exponents would be 1 and 0.
            "1e4294967297".to_owned(),
            "1e18446744073709551616".to_owned(),
            format!("1e-{}401", zeros(900)),
            format!("1e{}", zeros(1000)),
            nines(1001),
            format!("0.{}", nines(1000)),
        ];
        for (numbers, is_good) in [(&good[..], true), (&bad[..], false)] {
            for number in numbers {
                for json in [
                    number.clone(),
                    format!("[{number}]"),
                    format!(r#"{{"a\\":"\"","b":[1,{number} ,2]}}"#),
                    format!("[\"\\\\\",{number}\n]"),
                ] {
                    let result = check(&json);
                    assert_eq!(result.is_ok(), is_good, "{json:.100}");
                    if let Err(error) = result {
                        assert_eq!(error.code, ErrorCode::InvalidValue);
                        assert!(error.message.len() < 100, "{}", error.message);
                    }
                }
                // In a string, it is a text.
                let text = format!(r#"{{"{number}":"{number}","c":"\"{number}\\"}}"#);
                check(&text).unwrap();
            }
        }
    }

    #[test]
    fn the_levels_have_a_limit() {
        let deep =
            |n: usize, open: &str, close: &str| format!("{}1{}", open.repeat(n), close.repeat(n));
        for (open, close) in [("[", "]"), ("{\"a\":", "}"), ("[ 0, ", ", 2 ]")] {
            check(&deep(MAX_LEVELS, open, close)).unwrap();
            let error = check(&deep(MAX_LEVELS + 1, open, close)).unwrap_err();
            assert_eq!(error.code, ErrorCode::InvalidValue);
            assert!(error.message.contains("64 lists or objects"), "{}", error.message);
        }
        // Lists beside each other are one level, and a text has none.
        check(&format!("[{}[]]", "[],{},".repeat(200))).unwrap();
        check(&format!("[\"\\\"{}\"]", "[{".repeat(200))).unwrap();
        // A level that ended does not count for the next one.
        let two = [deep(MAX_LEVELS - 1, "[", "]"), deep(MAX_LEVELS - 1, "[", "]")].join(",");
        check(&format!("[{two}]")).unwrap();
        assert!(check(&format!("[[{two}]]")).is_err());
    }

    #[test]
    fn a_wrong_text_is_no_panic() {
        for text in [
            "]", "}}", "[\"", "\"", "\"\\", "\"a\\\"", "-", "1e", "1e-", "e5", "1ee9", "1-2e+",
            "é1",
        ] {
            let _ = check(text);
        }
    }
}
