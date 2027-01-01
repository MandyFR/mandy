//! The signature of the address book (`address_book.rs`). Places can be lost, and taken by somebody else; the secret half of
//! a key cannot be read at any of them. So a launcher that was given the public half listens to what is signed with it, and
//! to nothing else, however many places say it.
//!
//! The file of a place has, beside the fields the launchers without a key read, `signed`, the book once more as a text, and
//! `signature`, an Ed25519 signature of that text. The text is what is checked and what is then read, never the fields
//! beside it. `launcher/scripts/sign_book.py` writes both.
//!
//! Two keys at most, and either is enough: the second one is a spare, kept apart, for the day the first one is lost.

use anyhow::{Context, Result, ensure};
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};

/// What is signed starts with this: a signature made for something else says nothing of a book.
const OF_A_BOOK: &[u8] = b"mandy address book\n";

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub(crate) struct Seal {
    signed: String,
    /// In hexadecimal.
    signature: String,
}

impl Seal {
    /// That of a place's file.
    pub fn read(file: &[u8]) -> Result<Self> {
        serde_json::from_slice(crate::settings::without_bom(file)).context("it is not signed")
    }

    /// The text that one of `keys` signed.
    pub fn open(&self, keys: &[&str]) -> Result<Vec<u8>> {
        let signature = bytes(&self.signature).context("its signature is not one")?;
        let message = [OF_A_BOOK, self.signed.as_bytes()].concat();
        let signed_by = |key: &&str| bytes(key).is_some_and(|key| UnparsedPublicKey::new(&ED25519, key).verify(&message, &signature).is_ok());
        ensure!(keys.iter().any(signed_by), "it is not signed by Mandy's key");
        Ok(self.signed.clone().into_bytes())
    }
}

fn bytes(digits: &str) -> Option<Vec<u8>> {
    let even = digits.len().is_multiple_of(2) && digits.bytes().all(|b| b.is_ascii_hexdigit());
    even.then(|| (0..digits.len()).step_by(2).filter_map(|at| u8::from_str_radix(&digits[at..at + 2], 16).ok()).collect())
}

#[cfg(test)]
pub(crate) mod tests {
    use ring::signature::{Ed25519KeyPair, KeyPair};

    use super::*;

    fn digits(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn pair(seed: u8) -> Ed25519KeyPair {
        Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).unwrap()
    }

    /// The public half of the made-up key `seed`.
    pub(crate) fn key(seed: u8) -> String {
        digits(pair(seed).public_key().as_ref())
    }

    /// `text` signed with that key.
    pub(crate) fn sealed(text: &str, seed: u8) -> Seal {
        let message = [OF_A_BOOK, text.as_bytes()].concat();
        Seal { signed: text.to_owned(), signature: digits(pair(seed).sign(&message).as_ref()) }
    }

    #[test]
    fn a_text_is_read_when_one_of_the_keys_signed_it() {
        let (ours, spare, other) = (key(1), key(2), key(3));
        for seed in [1, 2] {
            assert_eq!(sealed("text", seed).open(&[&ours, &spare]).unwrap(), b"text");
        }
        assert!(sealed("text", 3).open(&[&ours, &spare]).is_err());
        assert!(sealed("text", 1).open(&[&other]).is_err());
        assert!(sealed("text", 1).open(&[]).is_err(), "no key, nothing signed");
    }

    #[test]
    fn a_text_or_a_signature_that_was_changed_is_refused() {
        let ours = key(1);
        let good = sealed("text", 1);
        assert!(Seal { signed: "texT".into(), ..good.clone() }.open(&[&ours]).is_err());
        let cut = good.signature[2..].to_owned();
        let other = sealed("other", 1).signature;
        for signature in [String::new(), "zz".repeat(64), "é".repeat(64), "0".repeat(128), cut, other] {
            assert!(Seal { signature, ..good.clone() }.open(&[&ours]).is_err());
        }
        // Signed, and not as a book.
        let bare = digits(pair(1).sign(b"text").as_ref());
        assert!(Seal { signature: bare, ..good }.open(&[&ours]).is_err());
    }

    /// What `sign_book.py` wrote with the key of the seed 1 (`launcher/scripts/test_sign_book.py` has the same file).
    #[test]
    fn what_the_script_signs_is_read() {
        let file = include_bytes!("../../scripts/signed-book.example.json");
        let text = Seal::read(file).unwrap().open(&[&key(1)]).unwrap();
        assert!(String::from_utf8(text).unwrap().starts_with(r#"{"seq":1,"#));
    }
}
