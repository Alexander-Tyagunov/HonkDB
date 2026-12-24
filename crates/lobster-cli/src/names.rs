//! Looks at JSON before another part reads it. A short text can need much memory, and a name can be
//! two times in one object: the library keeps the last value, and another program can keep the first
//! one.

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::HashSet;
use std::fmt;

use serde::de::{DeserializeSeed, Deserializer, Error, MapAccess, SeqAccess, Visitor};

pub const REPEATED: &str = "a name is two times in one object";

/// The most values in one list.
pub const MAX_LIST: usize = 100_000;
/// The most names in one object. A record has at most 1,000 fields, and a query 1,000 parameters.
pub const MAX_NAMES: usize = 2000;
/// The most values in all lists and objects together. A list and an object are values too.
pub const MAX_VALUES: usize = 200_000;
/// The most lists and objects inside each other.
pub const MAX_DEPTH: usize = 64;
/// The most values in a message to `/mcp`. The library makes several copies of them, and an agent
/// never writes so many.
pub const MAX_AGENT_VALUES: usize = 50_000;
const TOO_MANY: &str = "too many values";

/// Returns the number of values. It is an error when they are more than the limits, when a name is
/// two times in one object, and when the text is not JSON. It builds nothing from the values.
pub fn check(json: &[u8]) -> serde_json::Result<usize> {
    let mut reader = serde_json::Deserializer::from_slice(json);
    let count = Cell::new(0);
    Names { count: &count, depth: 0 }.deserialize(&mut reader)?;
    reader.end()?;
    Ok(count.get())
}

/// Returns `true` when smaller requests would be correct.
pub fn is_too_large(error: &serde_json::Error) -> bool {
    error.to_string().starts_with(TOO_MANY)
}

#[derive(Clone, Copy)]
struct Names<'c> {
    count: &'c Cell<usize>,
    /// The lists and objects around this value.
    depth: usize,
}

impl Names<'_> {
    /// For the values in a list or an object.
    fn inside<E: Error>(self) -> Result<Self, E> {
        if self.depth == MAX_DEPTH {
            return Err(E::custom(format_args!(
                "more than {MAX_DEPTH} lists or objects in another"
            )));
        }
        Ok(Self { depth: self.depth + 1, ..self })
    }
}

impl<'de> DeserializeSeed<'de> for Names<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, from: D) -> Result<(), D::Error> {
        self.count.set(self.count.get() + 1);
        if self.count.get() > MAX_VALUES {
            return Err(D::Error::custom(format_args!(
                "{TOO_MANY}: one request can have {MAX_VALUES}"
            )));
        }
        from.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Names<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("JSON")
    }

    fn visit_bool<E>(self, _: bool) -> Result<(), E> {
        Ok(())
    }

    fn visit_i64<E>(self, _: i64) -> Result<(), E> {
        Ok(())
    }

    fn visit_u64<E>(self, _: u64) -> Result<(), E> {
        Ok(())
    }

    fn visit_f64<E>(self, _: f64) -> Result<(), E> {
        Ok(())
    }

    fn visit_str<E>(self, _: &str) -> Result<(), E> {
        Ok(())
    }

    fn visit_unit<E>(self) -> Result<(), E> {
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<(), A::Error> {
        let inside = self.inside()?;
        let mut length = 0;
        while list.next_element_seed(inside)?.is_some() {
            length += 1;
            if length > MAX_LIST {
                let error = format_args!("{TOO_MANY}: one list can have {MAX_LIST}");
                return Err(A::Error::custom(error));
            }
        }
        Ok(())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut object: A) -> Result<(), A::Error> {
        let inside = self.inside()?;
        let mut names = HashSet::new();
        while let Some(name) = object.next_key_seed(Name)? {
            if !names.insert(name) {
                return Err(A::Error::custom(REPEATED));
            }
            if names.len() > MAX_NAMES {
                let error = format_args!("{TOO_MANY}: one object can have {MAX_NAMES}");
                return Err(A::Error::custom(error));
            }
            object.next_value_seed(inside)?;
        }
        Ok(())
    }
}

/// A name without a copy, when it has no `\`.
struct Name;

impl<'de> DeserializeSeed<'de> for Name {
    type Value = Cow<'de, str>;

    fn deserialize<D: Deserializer<'de>>(self, from: D) -> Result<Self::Value, D::Error> {
        from.deserialize_str(self)
    }
}

impl<'de> Visitor<'de> for Name {
    type Value = Cow<'de, str>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a name")
    }

    fn visit_borrowed_str<E>(self, name: &'de str) -> Result<Self::Value, E> {
        Ok(Cow::Borrowed(name))
    }

    fn visit_str<E>(self, name: &str) -> Result<Self::Value, E> {
        Ok(Cow::Owned(name.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_in_an_object_only_once() {
        for good in
            [r#"{"a": 1, "b": {"a": [1.5, -1, null, true, "x"]}}"#, "[]", "1", r#"{"a":1,"A":2}"#]
        {
            assert!(check(good.as_bytes()).is_ok(), "{good}");
        }
        for bad in [
            r#"{"a": 1, "a": 1}"#,
            r#"[{"b": {"a": 1, "c": 2, "a": 3}}]"#,
            // The same name in another form.
            r#"{"a": 1, "\u0061": 2}"#,
        ] {
            assert!(check(bad.as_bytes()).unwrap_err().to_string().starts_with(REPEATED), "{bad}");
        }
        let deep = "[".repeat(100_000);
        assert!(check(deep.as_bytes()).is_err());
        assert!(check(b"{} {}").is_err());
    }

    #[test]
    fn the_values_have_limits() {
        assert_eq!(check(br#"{"a": [1, {"b": null}], "c": []}"#).unwrap(), 6);
        let list = |n: usize| format!("[{}1]", "1,".repeat(n - 1));
        assert_eq!(check(list(MAX_LIST).as_bytes()).unwrap(), MAX_LIST + 1);
        let object = |n: usize| {
            let fields: Vec<_> = (0..n).map(|i| format!(r#""{i}":0"#)).collect();
            format!("{{{}}}", fields.join(","))
        };
        assert_eq!(check(object(MAX_NAMES).as_bytes()).unwrap(), MAX_NAMES + 1);
        let half = list(MAX_LIST);
        for (large, why) in [
            (list(MAX_LIST + 1), "one list can have 100000"),
            (object(MAX_NAMES + 1), "one object can have 2000"),
            (format!("[{half},{half}]"), "one request can have 200000"),
            (format!("[{}[]]", "[],".repeat(MAX_LIST)), "one list can have 100000"),
        ] {
            let error = check(large.as_bytes()).unwrap_err();
            assert!(is_too_large(&error) && error.to_string().contains(why), "{error}");
        }
        for (open, close) in [("[", "]"), (r#"{"a":"#, "}")] {
            let deep = |n: usize| format!("{}1{}", open.repeat(n), close.repeat(n));
            assert!(check(deep(MAX_DEPTH).as_bytes()).is_ok());
            let error = check(deep(MAX_DEPTH + 1).as_bytes()).unwrap_err();
            assert!(!is_too_large(&error) && error.to_string().contains("more than 64"), "{error}");
        }
    }
}
