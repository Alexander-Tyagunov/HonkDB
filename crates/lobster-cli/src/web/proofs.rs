//! Shows that a request comes from the page that signed in, and not only from its browser.
//!
//! A browser sends a cookie to each program on the same host, because cookies ignore ports. So each
//! request also needs a proof: a random text that the page has only in its memory and sends in a
//! header. This module has only the hash of it.
//!
//! A page that loads again has lost its proof. At the sign-in, the browser made a private key that
//! no script can read, and that belongs to one origin with its port. The page signs a random text
//! with it, and gets a new proof.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use anyhow::Result;
use aws_lc_rs::constant_time::verify_slices_are_equal;
use aws_lc_rs::signature::{ECDSA_P256_SHA256_FIXED, UnparsedPublicKey};

use crate::token::{hash, hex, random};

/// Each open page has one.
const MOST_PROOFS: usize = 16;
const MOST_CHALLENGES: usize = 8;
const CHALLENGE_TIME: Duration = Duration::from_secs(30);
/// A signature for another purpose is not good here.
const PURPOSE: &str = "lobster web: continue a session";

/// The proofs of one session.
pub struct Proofs {
    /// The public key of the browser: a point of the curve P-256.
    public: Vec<u8>,
    /// Hashes, with the oldest first.
    hashes: VecDeque<String>,
    challenges: VecDeque<(String, Instant)>,
}

impl Proofs {
    /// Returns also the first proof.
    pub fn new(public: Vec<u8>) -> Result<(Self, String)> {
        let mut proofs = Self { public, hashes: VecDeque::new(), challenges: VecDeque::new() };
        let first = proofs.add()?;
        Ok((proofs, first))
    }

    fn add(&mut self) -> Result<String> {
        let proof = hex(&random::<32>()?);
        if self.hashes.len() == MOST_PROOFS {
            self.hashes.pop_front();
        }
        self.hashes.push_back(hash(&proof));
        Ok(proof)
    }

    pub fn has(&self, proof: &str) -> bool {
        let proof = hash(proof);
        let is_same =
            |ours: &String| verify_slices_are_equal(ours.as_bytes(), proof.as_bytes()).is_ok();
        self.hashes.iter().any(is_same)
    }

    /// Returns a random text that the browser must sign.
    pub fn challenge(&mut self, now: Instant) -> Result<String> {
        let text = hex(&random::<32>()?);
        if self.challenges.len() == MOST_CHALLENGES {
            self.challenges.pop_front();
        }
        self.challenges.push_back((text.clone(), now));
        Ok(text)
    }

    /// Returns a new proof for a correct signature. Each challenge is good for one try.
    pub fn resume(&mut self, signed: &Signature<'_>, now: Instant) -> Result<Option<String>> {
        let place = self.challenges.iter().position(|(text, _)| text == signed.challenge);
        let given = place.and_then(|place| self.challenges.remove(place));
        if given.is_none_or(|(_, at)| now.saturating_duration_since(at) > CHALLENGE_TIME) {
            return Ok(None);
        }
        let text = message(signed.origin, signed.challenge);
        let public = UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, &self.public);
        if public.verify(text.as_bytes(), signed.signature).is_err() {
            return Ok(None);
        }
        self.add().map(Some)
    }
}

/// What a page sends to continue its session.
pub struct Signature<'a> {
    /// The address of the page, as the browser says it.
    pub origin: &'a str,
    pub challenge: &'a str,
    pub signature: &'a [u8],
}

fn message(origin: &str, challenge: &str) -> String {
    format!("{PURPOSE}\n{origin}\n{challenge}")
}

/// A browser for tests.
#[cfg(test)]
pub struct Browser(aws_lc_rs::signature::EcdsaKeyPair);

#[cfg(test)]
impl Browser {
    pub fn new() -> Self {
        use aws_lc_rs::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair};
        Self(EcdsaKeyPair::generate(&ECDSA_P256_SHA256_FIXED_SIGNING).expect("a new key"))
    }

    pub fn public(&self) -> Vec<u8> {
        aws_lc_rs::signature::KeyPair::public_key(&self.0).as_ref().to_vec()
    }

    pub fn sign(&self, origin: &str, challenge: &str) -> Vec<u8> {
        let (random, text) = (aws_lc_rs::rand::SystemRandom::new(), message(origin, challenge));
        self.0.sign(&random, text.as_bytes()).expect("a signature").as_ref().to_vec()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    const ORIGIN: &str = "http://localhost:7700";

    /// WEB-26
    #[test]
    fn only_the_key_of_the_session_gets_a_new_proof() {
        let (ours, other, now) = (Browser::new(), Browser::new(), Instant::now());
        let (mut proofs, first) = Proofs::new(ours.public()).unwrap();
        let (mut others, _) = Proofs::new(other.public()).unwrap();
        let resume = |proofs: &mut Proofs, challenge: &str, signature: &[u8], now| {
            let signed = Signature { origin: ORIGIN, challenge, signature };
            proofs.resume(&signed, now).unwrap()
        };
        let text = proofs.challenge(now).unwrap();
        let signed = ours.sign(ORIGIN, &text);
        assert!(resume(&mut others, &text, &signed, now).is_none(), "another session");
        let second = resume(&mut proofs, &text, &signed, now).unwrap();
        assert!(proofs.has(&second));
        assert!(proofs.has(&first), "another tab continues");
        assert!(resume(&mut proofs, &text, &signed, now).is_none(), "used one time");

        let mut refused = |signature: &dyn Fn(&str) -> Vec<u8>, after| {
            let text = proofs.challenge(now).unwrap();
            let signature = signature(&text);
            resume(&mut proofs, &text, &signature, now + after).is_none()
        };
        let soon = Duration::ZERO;
        assert!(refused(&|text| other.sign(ORIGIN, text), soon), "another key");
        assert!(refused(&|text| ours.sign("http://localhost:7701", text), soon), "another origin");
        assert!(refused(&|_| Vec::new(), soon));
        let late = CHALLENGE_TIME + Duration::from_secs(1);
        assert!(refused(&|text| ours.sign(ORIGIN, text), late), "too late");
        assert!(resume(&mut proofs, "own", &ours.sign(ORIGIN, "own"), now).is_none());
    }

    #[test]
    fn the_lists_have_an_end() {
        let (mut proofs, first) = Proofs::new(Vec::new()).unwrap();
        for _ in 0..100 {
            proofs.challenge(Instant::now()).unwrap();
            proofs.add().unwrap();
        }
        assert_eq!((proofs.hashes.len(), proofs.challenges.len()), (MOST_PROOFS, MOST_CHALLENGES));
        assert!(!proofs.has(&first));
    }
}
