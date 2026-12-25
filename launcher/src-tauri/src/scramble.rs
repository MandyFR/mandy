//! The files the launcher reads at Mandy's places (`address_book.rs`, `message.rs`), written so that a search of the web or
//! of a forge finds none of them: under a name of its own at each place, and without a word of what they say, not the same
//! twice. A place found by a search does not give the others away.
//!
//! This hides them from a search and from nobody else: what undoes it is here. What guards a book is agreement.
//!
//! The file: in hexadecimal, eight bytes drawn for it, then each byte of the text changed by the one of a stream made of
//! those eight. `launcher/scripts/scramble.py` writes one.

use std::borrow::Cow;

use sha2::{Digest, Sha256};

const DRAWN: usize = 8;

/// What a file of a place says: the text it was written from, or the file as it is when it is not such a one (every file
/// was plain until 2.2.1).
pub(crate) fn plain(bytes: &[u8]) -> Cow<'_, [u8]> {
    read(bytes).map_or(Cow::Borrowed(bytes), Cow::Owned)
}

fn read(bytes: &[u8]) -> Option<Vec<u8>> {
    let digits: Vec<u8> = bytes.iter().copied().filter(|b| !b.is_ascii_whitespace()).collect();
    let byte = |pair: &[u8]| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok();
    let hex = digits.len().is_multiple_of(2) && digits.iter().all(u8::is_ascii_hexdigit);
    let bytes: Vec<u8> = hex.then(|| digits.chunks(2).filter_map(byte).collect())?;
    let (drawn, text) = bytes.split_at_checked(DRAWN)?;
    Some(changed(text, drawn))
}

fn changed(text: &[u8], drawn: &[u8]) -> Vec<u8> {
    let stream = (0u32..).flat_map(|n| Sha256::new().chain_update(drawn).chain_update(n.to_le_bytes()).finalize());
    text.iter().zip(stream).map(|(byte, change)| byte ^ change).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// As `scramble.py` writes it.
    pub(crate) fn scrambled(text: &[u8], drawn: [u8; DRAWN]) -> Vec<u8> {
        let bytes = drawn.into_iter().chain(changed(text, &drawn));
        bytes.map(|byte| format!("{byte:02x}")).collect::<String>().into_bytes()
    }

    #[test]
    fn a_file_is_read_whether_it_is_scrambled_or_plain() {
        let text = br#"{"id":"mandy","url":"https://mandy.example/"}"#;
        let one = scrambled(text, [1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(plain(&one), text.as_slice());
        // With the line breaks an editor or a forge may add.
        let lines: Vec<u8> = one.chunks(64).flat_map(|line| [line, b"\r\n"].concat()).collect();
        assert_eq!(plain(&lines), text.as_slice());
        for file in [text.as_slice(), b"", b"  ", b"0102", b"<html>", b"\xEF\xBB\xBF{}", b"010203040506070"] {
            assert_eq!(plain(file), file);
        }
    }

    #[test]
    fn nothing_of_it_is_found_by_a_search_and_two_places_have_nothing_alike() {
        let text = br#"{"hosts":["https://one.example/mandy-win64.zip"]}"#;
        let (one, two) = (scrambled(text, [0; 8]), scrambled(text, [0, 0, 0, 0, 0, 0, 0, 1]));
        let alike = one.chunks(8).zip(two.chunks(8)).skip(2).filter(|(a, b)| a == b).count();
        assert!(alike == 0 && one.is_ascii(), "{alike}");
        for word in ["mandy", "https", "zip"] {
            assert!(!String::from_utf8_lossy(&one).contains(word));
        }
    }

    /// The same file as the script's own test has (`launcher/scripts/test_scramble.py`).
    #[test]
    fn the_script_writes_what_the_launcher_reads() {
        const FILE: &str = "01020304050607083a6cfd275cbf237501a7946454da029d56821722b55ffc526bb46fb8413c";
        assert_eq!(plain(FILE.as_bytes()), br#"{"seq": 1, "version": "2.2.1"}"#.as_slice());
    }
}
