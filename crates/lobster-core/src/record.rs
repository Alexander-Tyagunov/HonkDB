//! The stored form of a record: one tagged value for each field, in schema order.
//!
//! A record can have fewer values than the schema has fields. The missing
//! values are null, so a new field needs no rewrite of old records.

use std::borrow::Cow;

use lobster_store::Error as StoreError;

use crate::{Appointment, Choices, Date, Decimal, Field, File, Result, Timestamp, Value, Zone};

const NULL: u8 = 0;
const FALSE: u8 = 1;
const TRUE: u8 = 2;
const INT: u8 = 3;
const FLOAT: u8 = 4;
const DECIMAL: u8 = 5;
const DATE: u8 = 6;
const TIMESTAMP: u8 = 7;
const STRING: u8 = 8;
const JSON: u8 = 9;
const APPOINTMENT: u8 = 11;
const FILE: u8 = 12;

/// The most bytes of a varint: 128 bits with 7 bits in each byte.
const MAX_VARINT: usize = 19;

/// Writes one value for each field.
pub(crate) fn encode(fields: &[Field], values: &[Value<'_>]) -> Vec<u8> {
    let mut out = Vec::with_capacity(values.len() * 8);
    for (field, value) in fields.iter().zip(values) {
        put(&Choices::encode(value, &field.ty), &mut out);
    }
    out
}

/// Returns `true` when a record has more than `count` values. Only a damaged file has one with more
/// values than fields.
pub(crate) fn has_more_values(bytes: &[u8], count: usize) -> Result<bool> {
    let mut reader = Reader::new(bytes, 0);
    for _ in 0..count {
        reader.skip()?;
    }
    Ok(reader.position() < bytes.len())
}

/// Adds stored values after the first `count` values of a record, which has at most this many.
pub(crate) fn append(bytes: &[u8], count: usize, tail: &[u8]) -> Result<Vec<u8>> {
    let mut reader = Reader::new(bytes, 0);
    let mut missing = 0;
    for _ in 0..count {
        missing += usize::from(reader.position() >= bytes.len());
        reader.skip()?;
    }
    let mut out = Vec::with_capacity(bytes.len() + missing + tail.len());
    out.extend_from_slice(bytes);
    out.resize(bytes.len() + missing, NULL);
    out.extend_from_slice(tail);
    Ok(out)
}

/// Writes values that a reader without the fields can understand: a choice is its text.
pub(crate) fn encode_plain(values: &[Value<'_>], out: &mut Vec<u8>) {
    values.iter().for_each(|value| put(value, out));
}

fn put(value: &Value<'_>, out: &mut Vec<u8>) {
    match value {
        Value::Null => out.push(NULL),
        Value::Bool(v) => out.push(if *v { TRUE } else { FALSE }),
        Value::Int(v) => number(INT, i128::from(*v), out),
        Value::Float(v) => {
            out.push(FLOAT);
            out.extend_from_slice(&v.to_le_bytes());
        }
        Value::Decimal(v) => number(DECIMAL, v.0, out),
        Value::Date(v) => number(DATE, i128::from(v.0), out),
        Value::Timestamp(v) => number(TIMESTAMP, i128::from(v.0), out),
        Value::Str(v) | Value::Choice(_, v) => text(STRING, v, out),
        Value::Json(v) => text(JSON, v, out),
        Value::Appointment(v) => {
            number(APPOINTMENT, i128::from(v.local().0), out);
            let zone = v.zone().name();
            varint(zone.len() as u128, out);
            out.extend_from_slice(zone.as_bytes());
        }
        Value::File(file) => {
            out.push(FILE);
            out.extend_from_slice(&file.hash);
            varint(file.size.into(), out);
            for text in [&file.name, &file.media_type] {
                varint(text.len() as u128, out);
                out.extend_from_slice(text.as_bytes());
            }
        }
    }
}

fn number(tag: u8, v: i128, out: &mut Vec<u8>) {
    out.push(tag);
    varint(((v << 1) ^ (v >> 127)) as u128, out);
}

fn text(tag: u8, v: &str, out: &mut Vec<u8>) {
    out.push(tag);
    varint(v.len() as u128, out);
    out.extend_from_slice(v.as_bytes());
}

fn varint(mut v: u128, out: &mut Vec<u8>) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

/// Compares a stored value with a text and does not decode it. `None` means that this is not
/// possible, for example for a long text.
pub(crate) fn stored_text_is(stored: &[u8], text: &str) -> Option<bool> {
    let len = u8::try_from(text.len()).ok().filter(|len| *len < 0x80)?;
    match stored {
        [] | [NULL] => Some(false),
        // A length from 128 has more than one byte, so it is not equal to `len`.
        [STRING, stored_len, stored @ ..] => Some(*stored_len == len && stored == text.as_bytes()),
        _ => None,
    }
}

/// Reads values from the bytes of a record.
#[derive(Clone, Copy)]
pub(crate) struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(bytes: &'a [u8], at: usize) -> Self {
        Self { bytes, at }
    }

    /// Reads field `index`, counted from the current position.
    pub(crate) fn nth(mut self, index: usize) -> Result<Value<'a>> {
        for _ in 0..index {
            self.skip()?;
        }
        self.value()
    }

    /// The position of the next value.
    pub(crate) fn position(&self) -> usize {
        self.at
    }

    pub(crate) fn value(&mut self) -> Result<Value<'a>> {
        // A record that ends early has null in the remaining fields.
        let Some(&tag) = self.bytes.get(self.at) else { return Ok(Value::Null) };
        self.at += 1;
        Ok(match tag {
            NULL => Value::Null,
            FALSE => Value::Bool(false),
            TRUE => Value::Bool(true),
            INT => Value::Int(i64::try_from(self.number()?).map_err(|_| damaged())?),
            FLOAT => {
                let bytes = self.take(8)?;
                Value::Float(f64::from_le_bytes(std::array::from_fn(|i| bytes[i])))
            }
            DECIMAL => Value::Decimal(Decimal(self.number()?)),
            DATE => {
                let days = i64::try_from(self.number()?).ok().and_then(Date::from_days);
                Value::Date(days.ok_or_else(damaged)?)
            }
            TIMESTAMP => {
                let micros = i64::try_from(self.number()?).ok().and_then(Timestamp::from_micros);
                Value::Timestamp(micros.ok_or_else(damaged)?)
            }
            STRING => Value::Str(self.text()?),
            JSON => Value::Json(self.text()?),
            APPOINTMENT => {
                let local = i64::try_from(self.number()?).ok().and_then(Timestamp::from_micros);
                let local = local.ok_or_else(damaged)?;
                let zone = Zone::find(&self.text()?).map_err(|_| {
                    StoreError::Corrupt("this program does not know a time zone in a record".into())
                })?;
                Value::Appointment(Box::new(Appointment::new(local, zone)))
            }
            FILE => {
                let hash = self.take(32)?;
                let size = self.len()? as u64;
                let (name, media_type) = (self.text()?, self.text()?);
                let hash = std::array::from_fn(|i| hash[i]);
                let file = File::stored(&name, &media_type, size, hash);
                Value::File(Box::new(file.ok_or_else(damaged)?))
            }
            _ => return Err(damaged()),
        })
    }

    #[inline]
    pub(crate) fn skip(&mut self) -> Result<()> {
        let Some(&tag) = self.bytes.get(self.at) else { return Ok(()) };
        self.at += 1;
        match tag {
            NULL | FALSE | TRUE => {}
            FLOAT => {
                self.take(8)?;
            }
            INT | DECIMAL | DATE | TIMESTAMP => {
                // Look at eight bytes together: the last byte of a number has no high bit.
                if let Some(bytes) = self.bytes.get(self.at..).and_then(<[u8]>::first_chunk) {
                    let ends = !u64::from_le_bytes(*bytes) & 0x8080_8080_8080_8080;
                    if ends != 0 {
                        self.at += ends.trailing_zeros() as usize / 8 + 1;
                        return Ok(());
                    }
                }
                let limit = self.at + MAX_VARINT;
                while *self.bytes.get(self.at).ok_or_else(damaged)? >= 0x80 {
                    self.at += 1;
                    if self.at == limit {
                        return Err(damaged());
                    }
                }
                self.at += 1;
            }
            STRING | JSON => {
                let len = self.len()?;
                self.take(len)?;
            }
            APPOINTMENT => {
                self.varint()?;
                let len = self.len()?;
                self.take(len)?;
            }
            FILE => {
                self.take(32)?;
                self.len()?;
                for _ in 0..2 {
                    let len = self.len()?;
                    self.take(len)?;
                }
            }
            _ => return Err(damaged()),
        }
        Ok(())
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8]> {
        let end = self.at.checked_add(len).ok_or_else(damaged)?;
        let bytes = self.bytes.get(self.at..end).ok_or_else(damaged)?;
        self.at = end;
        Ok(bytes)
    }

    fn text(&mut self) -> Result<Cow<'a, str>> {
        let len = self.len()?;
        let text = std::str::from_utf8(self.take(len)?).map_err(|_| damaged())?;
        Ok(Cow::Borrowed(text))
    }

    fn len(&mut self) -> Result<usize> {
        // Most texts have less than 128 bytes.
        if let Some(&len) = self.bytes.get(self.at).filter(|b| **b < 0x80) {
            self.at += 1;
            return Ok(len.into());
        }
        usize::try_from(self.varint()?).map_err(|_| damaged())
    }

    fn number(&mut self) -> Result<i128> {
        let v = self.varint()?;
        Ok((v >> 1) as i128 ^ -((v & 1) as i128))
    }

    fn varint(&mut self) -> Result<u128> {
        // Most numbers have less than 64 bits, and steps with 64 bits are faster.
        let (mut small, mut shift) = (0u64, 0);
        while let Some(&b) = self.bytes.get(self.at).filter(|_| shift < 63) {
            self.at += 1;
            small |= u64::from(b & 0x7F) << shift;
            if b < 0x80 {
                return Ok(small.into());
            }
            shift += 7;
        }
        let mut v = u128::from(small);
        while let Some(&b) = self.bytes.get(self.at).filter(|_| shift < 128) {
            self.at += 1;
            v |= u128::from(b & 0x7F) << shift;
            if b < 0x80 {
                return Ok(v);
            }
            shift += 7;
        }
        Err(damaged())
    }
}

fn damaged() -> crate::Error {
    StoreError::Corrupt("a record has a wrong layout".into()).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_text_compares_like_its_value() {
        let field = Field::new("x", crate::Type::String);
        let long = "a".repeat(200);
        let texts = ["", "a", "ab", "é", &long[..127], &long[..128], &long];
        for stored in texts {
            let bytes = encode(std::slice::from_ref(&field), &[Value::Str(stored.into())]);
            for text in texts {
                if let Some(is_equal) = stored_text_is(&bytes, text) {
                    assert_eq!(is_equal, stored == text, "{stored} {text}");
                }
            }
        }
        assert_eq!(stored_text_is(&[], ""), Some(false));
        assert_eq!(stored_text_is(&[NULL], ""), Some(false));
        assert_eq!(stored_text_is(&[INT, 2], "a"), None);
    }

    #[test]
    fn all_types_survive_a_round_trip() {
        let values = [
            Value::Null,
            Value::Bool(true),
            Value::Int(i64::MIN),
            Value::Float(-1.25),
            Value::Decimal(Decimal(i128::MIN)),
            Value::Decimal(Decimal(i128::MAX)),
            Value::Date(Date(-5)),
            Value::Timestamp(Timestamp(1 << 50)),
            Value::Appointment(Box::new(Appointment::new(
                Timestamp(1 << 50),
                Zone::find("Europe/Paris").unwrap(),
            ))),
            Value::Str("héllo".into()),
            Value::Json("{\"a\":1}".into()),
            Value::File(Box::new(File::new("a.pdf", None, vec![7; 300]).unwrap())),
        ];
        let field = Field::new("x", crate::Type::Json);
        let bytes = encode(&vec![field; values.len()], &values);
        for (i, value) in values.iter().enumerate() {
            assert_eq!(&Reader::new(&bytes, 0).nth(i).unwrap(), value);
        }
        assert_eq!(Reader::new(&bytes, 0).nth(values.len()).unwrap(), Value::Null);
        // A number outside the range of its type must not become a different number.
        for tag in [INT, DATE, TIMESTAMP] {
            let mut bytes = Vec::new();
            number(tag, i128::MAX, &mut bytes);
            assert!(Reader::new(&bytes, 0).value().is_err());
        }
        // To read and to skip a number must accept the same bytes.
        for len in 1..25 {
            let bytes = [&[DECIMAL][..], &vec![0x80; len - 1], &[1]].concat();
            let (mut read, mut skipped) = (Reader::new(&bytes, 0), Reader::new(&bytes, 0));
            assert_eq!(read.value().is_ok(), len <= MAX_VARINT);
            assert_eq!(skipped.skip().is_ok(), len <= MAX_VARINT);
            assert!(len > MAX_VARINT || read.position() == skipped.position());
        }
        assert!(Reader::new(&bytes[..bytes.len() - 1], 0).nth(values.len() - 1).is_err());
    }
}
