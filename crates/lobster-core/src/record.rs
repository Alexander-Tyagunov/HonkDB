//! The stored form of a record: one tagged value for each field, in schema order.
//!
//! A record can have fewer values than the schema has fields. The missing
//! values are null, so a new field needs no rewrite of old records.

use std::borrow::Cow;

use lobster_store::Error as StoreError;

use crate::{Date, Decimal, Result, Timestamp, Value};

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

pub(crate) fn encode(values: &[Value<'_>]) -> Vec<u8> {
    let mut out = Vec::with_capacity(values.len() * 8);
    for value in values {
        match value {
            Value::Null => out.push(NULL),
            Value::Bool(v) => out.push(if *v { TRUE } else { FALSE }),
            Value::Int(v) => number(INT, i128::from(*v), &mut out),
            Value::Float(v) => {
                out.push(FLOAT);
                out.extend_from_slice(&v.to_le_bytes());
            }
            Value::Decimal(v) => number(DECIMAL, v.0, &mut out),
            Value::Date(v) => number(DATE, i128::from(v.0), &mut out),
            Value::Timestamp(v) => number(TIMESTAMP, i128::from(v.0), &mut out),
            Value::Str(v) => text(STRING, v, &mut out),
            Value::Json(v) => text(JSON, v, &mut out),
        }
    }
    out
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
            INT => Value::Int(self.number()? as i64),
            FLOAT => {
                let bytes = self.take(8)?;
                Value::Float(f64::from_le_bytes(std::array::from_fn(|i| bytes[i])))
            }
            DECIMAL => Value::Decimal(Decimal(self.number()?)),
            DATE => Value::Date(Date(self.number()? as i32)),
            TIMESTAMP => Value::Timestamp(Timestamp(self.number()? as i64)),
            STRING => Value::Str(self.text()?),
            JSON => Value::Json(self.text()?),
            _ => return Err(damaged()),
        })
    }

    pub(crate) fn skip(&mut self) -> Result<()> {
        let Some(&tag) = self.bytes.get(self.at) else { return Ok(()) };
        self.at += 1;
        match tag {
            NULL | FALSE | TRUE => {}
            FLOAT => {
                self.take(8)?;
            }
            INT | DECIMAL | DATE | TIMESTAMP => {
                self.varint()?;
            }
            STRING | JSON => {
                let len = self.varint()? as usize;
                self.take(len)?;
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
        let len = self.varint()? as usize;
        let text = std::str::from_utf8(self.take(len)?).map_err(|_| damaged())?;
        Ok(Cow::Borrowed(text))
    }

    fn number(&mut self) -> Result<i128> {
        let v = self.varint()?;
        Ok((v >> 1) as i128 ^ -((v & 1) as i128))
    }

    fn varint(&mut self) -> Result<u128> {
        let (mut v, mut shift) = (0u128, 0);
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
    fn all_types_survive_a_round_trip() {
        let values = [
            Value::Null,
            Value::Bool(true),
            Value::Int(i64::MIN),
            Value::Float(-1.25),
            Value::Decimal(Decimal(i128::MIN)),
            Value::Decimal(Decimal(i128::MAX)),
            Value::Date(Date(-5)),
            Value::Timestamp(Timestamp(i64::MAX)),
            Value::Str("héllo".into()),
            Value::Json("{\"a\":1}".into()),
        ];
        let bytes = encode(&values);
        for (i, value) in values.iter().enumerate() {
            assert_eq!(&Reader::new(&bytes, 0).nth(i).unwrap(), value);
        }
        assert_eq!(Reader::new(&bytes, 0).nth(values.len()).unwrap(), Value::Null);
        assert!(Reader::new(&bytes[..bytes.len() - 1], 0).nth(values.len() - 1).is_err());
    }
}
