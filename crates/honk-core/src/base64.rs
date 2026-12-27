//! Base64, for the content of files in JSON.

/// Reads base64 with the usual alphabet (RFC 4648, 4). The `=` at the end can be missing.
pub(crate) fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let text = text.as_bytes();
    let text = match text {
        [rest @ .., b'=', b'='] | [rest @ .., b'='] if text.len().is_multiple_of(4) => rest,
        _ => text,
    };
    let mut out = Vec::with_capacity(text.len() / 4 * 3 + 2);
    for part in text.chunks(4) {
        let mut bits = 0u32;
        for byte in part {
            let value = match byte {
                b'A'..=b'Z' => byte - b'A',
                b'a'..=b'z' => byte - b'a' + 26,
                b'0'..=b'9' => byte - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => return None,
            };
            bits = bits << 6 | u32::from(value);
        }
        let count = match part.len() {
            4 => 3,
            // The bits after the last byte must be 0, so a content has only one text.
            3 if bits.trailing_zeros() >= 2 => 2,
            2 if bits.trailing_zeros() >= 4 => 1,
            _ => return None,
        };
        let bytes = (bits << (32 - 6 * part.len())).to_be_bytes();
        out.extend_from_slice(&bytes[..count]);
    }
    Some(out)
}

/// Writes base64 with the usual alphabet (RFC 4648, 4).
pub fn encode_base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for part in bytes.chunks(3) {
        let bits = part.iter().fold(0, |bits, byte| bits << 8 | u32::from(*byte));
        let bits = bits << (8 * (3 - part.len()));
        for i in 0..4 {
            let letter = ALPHABET[(bits >> (18 - 6 * i)) as usize & 63];
            out.push(if i <= part.len() { letter.into() } else { '=' });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    #[test]
    fn base64_has_one_text_for_each_content() {
        // The examples of RFC 4648, 10.
        for (text, content) in [
            ("", ""),
            ("Zg==", "f"),
            ("Zm8=", "fo"),
            ("Zm9v", "foo"),
            ("Zm9vYg==", "foob"),
            ("Zm9vYmE=", "fooba"),
            ("Zm9vYmFy", "foobar"),
            ("Zg", "f"),
        ] {
            assert_eq!(decode_base64(text).unwrap(), content.as_bytes(), "{text}");
            assert!(encode_base64(content.as_bytes()).starts_with(text));
        }
        assert_eq!(decode_base64("+/+/").unwrap(), [0xFB, 0xFF, 0xBF]);
        assert_eq!(encode_base64(&[0xFB, 0xFF]), "+/8=");
        for wrong in ["Z", "Zh==", "Zm9=", "Zg=", "Z===", "====", "Zm 9v", "Zm9v\n", "-_-_", "é"] {
            assert_eq!(decode_base64(wrong), None, "{wrong}");
        }
    }
}
