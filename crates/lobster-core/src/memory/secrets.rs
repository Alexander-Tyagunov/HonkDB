//! Finds texts that look like a password or a key, so that they do not go into the memory by mistake.
//!
//! This is a net for accidents and no protection: a secret can have any form.

/// The start of a key of a known service, and the fewest characters after it.
const STARTS: [(&str, usize); 19] = [
    ("lob_", 20),
    ("sk-", 20),
    ("sk_live_", 10),
    ("rk_live_", 10),
    ("ghp_", 20),
    ("gho_", 20),
    ("ghs_", 20),
    ("github_pat_", 20),
    ("glpat-", 16),
    ("xoxb-", 16),
    ("xoxp-", 16),
    ("ghu_", 20),
    ("ghr_", 20),
    ("xoxa-", 16),
    ("AKIA", 16),
    ("ASIA", 16),
    ("AIza", 30),
    ("eyJhbGciOi", 20),
    ("eyJ0eXAi", 20),
];

pub(super) fn is_in(text: &str) -> bool {
    if text.contains("-----BEGIN ") && text.contains("PRIVATE KEY-----") {
        return true;
    }
    let is_part = |c: char| c.is_ascii_alphanumeric() || "_-.".contains(c);
    text.split(|c| !is_part(c)).any(|word| {
        STARTS.iter().any(|(start, rest)| {
            word.strip_prefix(start)
                .is_some_and(|key| key.len() >= *rest && key.contains(|c: char| c.is_ascii_digit()))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_found_and_a_sentence_is_not() {
        let key = format!("use sk-{}, please", "a1b2c3d4".repeat(4));
        assert!(is_in(&key));
        assert!(is_in("-----BEGIN RSA PRIVATE KEY-----\nMIIE"));
        for text in ["The key is in the safe.", "sk-", "Ask for lob_ tokens", "AKIA is a prefix"] {
            assert!(!is_in(text), "{text}");
        }
    }
}
