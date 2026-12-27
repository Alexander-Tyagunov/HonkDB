//! Order-preserving keys: byte order is the same as value order.
//!
//! A value starts with a tag: 0 for null, 1 for all other values. Null comes first.

use crate::Value;

const NULL: u8 = 0;
const PRESENT: u8 = 1;
const SIGN: u8 = 0x80;

/// Adds the key bytes of `value`. All values in one position must have the same type.
pub(crate) fn encode(value: &Value<'_>, out: &mut Vec<u8>) {
    if value.is_null() {
        out.push(NULL);
        return;
    }
    out.push(PRESENT);
    match value {
        Value::Null => {}
        Value::Bool(v) => out.push(u8::from(*v)),
        // The position in the list, and not the number: the order of the list is the order here.
        Value::Choice(position, _) => out.extend_from_slice(&position.to_be_bytes()),
        Value::Int(v) => signed(v.to_be_bytes(), out),
        Value::Decimal(v) => signed(v.0.to_be_bytes(), out),
        Value::Date(v) => signed(v.0.to_be_bytes(), out),
        Value::Timestamp(v) => signed(v.0.to_be_bytes(), out),
        Value::Float(v) => {
            // Adding zero changes -0.0 to 0.0, so the two are one key.
            let bits = (v + 0.0).to_bits();
            let ordered = if bits >> 63 == 1 { !bits } else { bits | 1 << 63 };
            out.extend_from_slice(&ordered.to_be_bytes());
        }
        Value::Str(v) | Value::Json(v) => {
            escape(v, out);
            out.extend_from_slice(&[0, 0]);
        }
        // Only for groups: an appointment cannot have an index, because its moment can change.
        Value::Appointment(v) => {
            signed(v.moment().0.to_be_bytes(), out);
            signed(v.local().0.to_be_bytes(), out);
            escape(v.zone().name(), out);
            out.extend_from_slice(&[0, 0]);
        }
        // A file field cannot have an index.
        Value::File(file) => out.extend_from_slice(&file.sha256()),
    }
}

/// Flips the sign bit of a big-endian integer, so negative numbers come first.
fn signed<const N: usize>(mut bytes: [u8; N], out: &mut Vec<u8>) {
    bytes[0] ^= SIGN;
    out.extend_from_slice(&bytes);
}

/// A zero byte becomes `00 FF`, so the end marker `00 00` stays unique.
fn escape(text: &str, out: &mut Vec<u8>) {
    if !text.as_bytes().contains(&0) {
        out.extend_from_slice(text.as_bytes());
        return;
    }
    for &b in text.as_bytes() {
        out.push(b);
        if b == 0 {
            out.push(0xFF);
        }
    }
}

/// The start of the key of each string that starts with `prefix`.
pub(crate) fn string_prefix(prefix: &str) -> Vec<u8> {
    let mut out = vec![PRESENT];
    escape(prefix, &mut out);
    out
}

/// The first key after all null keys.
pub(crate) fn after_nulls() -> Vec<u8> {
    vec![PRESENT]
}

/// The first key after all keys that start with `prefix`.
pub(crate) fn successor(mut prefix: Vec<u8>) -> Option<Vec<u8>> {
    while let Some(last) = prefix.pop() {
        if last < 0xFF {
            prefix.push(last + 1);
            return Some(prefix);
        }
    }
    None
}

/// The key of a record: its id in big-endian order.
pub(crate) fn record(id: u64) -> [u8; 8] {
    id.to_be_bytes()
}

/// An index key is the value and then the record id.
pub(crate) fn index(value: &Value<'_>, id: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(24);
    encode(value, &mut out);
    out.extend_from_slice(&record(id));
    out
}

/// The record id at the end of a record key or an index key.
pub(crate) fn id_of(bytes: &[u8]) -> Option<u64> {
    bytes.last_chunk().map(|id| u64::from_be_bytes(*id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Date, Decimal};

    #[test]
    fn byte_order_is_value_order() {
        let text = |s: &'static str| Value::Str(s.into());
        let sorted: [Vec<Value<'_>>; 5] = [
            vec![
                Value::Null,
                text(""),
                text("\0"),
                text("\0a"),
                text("a"),
                text("a\0"),
                text("ab"),
            ],
            [i64::MIN, -300, -1, 0, 1, 255, 256, i64::MAX].map(Value::Int).to_vec(),
            [f64::MIN, -1.5, -1e-300, 0.0, 1e-300, 2.0, f64::MAX].map(Value::Float).to_vec(),
            [i128::MIN, -1, 0, 7, i128::MAX].map(|v| Value::Decimal(Decimal(v))).to_vec(),
            [-700_000, -1, 0, 20_000].map(|v| Value::Date(Date(v))).to_vec(),
        ];
        for values in sorted {
            // A large id must not change the order of the values.
            let keys: Vec<_> = values.iter().map(|v| index(v, u64::MAX)).collect();
            assert!(keys.is_sorted_by(|a, b| a < b), "{values:?}");
        }
        assert_eq!(index(&Value::Float(-0.0), 1), index(&Value::Float(0.0), 1));
    }
}
