//! Reads a plain `.ini` file and changes values in it. Everything else stays byte for byte: comments, blanks, the order, each line's end, the byte order
//! mark, and the letters of any code page that has ASCII in it.
//!
//! Section and key names are compared without regard to case; the nth `key=` of a section is known by its number.
//!
//! Adapted from a GPL-3.0-or-later launcher (docs/credits.md).

use std::{collections::HashMap, ops::Range};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

/// The largest file read: settings are well under it.
pub const MOST_BYTES: u64 = 1024 * 1024;
const LONGEST_VALUE: usize = 1024;
const BOM: &[u8] = b"\xEF\xBB\xBF";

/// One `key=value` of a file.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Entry {
    /// As its header writes it; empty before the first one.
    pub section: String,
    pub key: String,
    /// Which of the section's lines with this key.
    pub nth: usize,
    pub value: String,
}

impl Entry {
    fn same_place(&self, other: &Self) -> bool {
        self.section.eq_ignore_ascii_case(&other.section) && self.key.eq_ignore_ascii_case(&other.key) && self.nth == other.nth
    }
}

struct Line<'a> {
    whole: &'a [u8],
    /// Its `key=value`, and where the value is in `whole`; none for a comment, a header, an empty line, and one that is not UTF-8 where it is read.
    entry: Option<(Entry, Range<usize>)>,
}

/// None when it is not plain `.ini`: binary, UTF-16, or with a line that is no section, comment or `key=value`.
fn parse(body: &[u8]) -> Option<Vec<Line<'_>>> {
    if body.len() as u64 > MOST_BYTES || body.contains(&0) {
        return None;
    }
    let text = |bytes: &[u8]| std::str::from_utf8(bytes).ok().map(str::to_owned);
    // (Of a section whose name is not UTF-8 nothing is read.)
    let mut section = Some(String::new());
    let mut seen: HashMap<(String, String), usize> = HashMap::new();
    let mut lines = Vec::new();
    for whole in body.split_inclusive(|byte| *byte == b'\n') {
        let line = whole.trim_ascii();
        let mut entry = None;
        if line.is_empty() || matches!(line[0], b';' | b'#') {
        } else if line[0] == b'[' {
            let close = line.iter().position(|byte| *byte == b']')?;
            let rest = line[close + 1..].trim_ascii();
            if !rest.is_empty() && !matches!(rest[0], b';' | b'#') {
                return None;
            }
            section = text(line[1..close].trim_ascii());
        } else {
            let equals = whole.iter().position(|byte| *byte == b'=')?;
            let name = whole[..equals].trim_ascii();
            if name.is_empty() {
                return None;
            }
            let at = value_in(whole, equals + 1);
            if let (Some(section), Some(key)) = (&section, text(name)) {
                let nth = seen.entry((section.to_ascii_lowercase(), key.to_ascii_lowercase())).or_default();
                if let Some(value) = text(&whole[at.clone()]) {
                    entry = Some((Entry { section: section.clone(), key, nth: *nth, value }, at));
                }
                *nth += 1;
            }
        }
        lines.push(Line { whole, entry });
    }
    Some(lines)
}

/// Where the value is that begins at `from`: without the blanks around it, and without a comment, which is a `;` behind a blank.
fn value_in(line: &[u8], from: usize) -> Range<usize> {
    let rest = &line[from..];
    let blanks = rest.len() - rest.trim_ascii_start().len();
    let rest = rest.trim_ascii();
    if rest.is_empty() || blanks > 0 && rest[0] == b';' {
        return from..from;
    }
    let comment = (1..rest.len()).find(|at| rest[*at] == b';' && rest[at - 1].is_ascii_whitespace()).unwrap_or(rest.len());
    let start = from + blanks;
    start..start + rest[..comment].trim_ascii_end().len()
}

fn without_mark(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(BOM).unwrap_or(bytes)
}

/// The values of a file, in its order; none when it is not plain `.ini`.
pub fn read(bytes: &[u8]) -> Option<Vec<Entry>> {
    Some(parse(without_mark(bytes))?.into_iter().filter_map(|line| Some(line.entry?.0)).collect())
}

/// The file with the values of `changes`, and all else as it was.
pub fn write(bytes: &[u8], changes: &[Entry]) -> Result<Vec<u8>> {
    let body = without_mark(bytes);
    let lines = parse(body).context("This file is not a plain .ini")?;
    let is_utf8 = std::str::from_utf8(body).is_ok();
    for Entry { key, value, .. } in changes {
        let plain = value.len() <= LONGEST_VALUE && value.trim_ascii() == value && !value.contains(char::is_control);
        // (In another code page, letters written as UTF-8 would come out as others.)
        ensure!(plain && (is_utf8 || value.is_ascii()), "[mod-value] {key} cannot have this value");
    }
    let mut out = bytes[..bytes.len() - body.len()].to_vec();
    let mut done = 0;
    for line in lines {
        let change = line.entry.as_ref().and_then(|(entry, at)| Some((changes.iter().find(|change| change.same_place(entry))?, at)));
        let Some((change, at)) = change else {
            out.extend(line.whole);
            continue;
        };
        done += 1;
        out.extend(&line.whole[..at.start]);
        out.extend(change.value.as_bytes());
        out.extend(&line.whole[at.end..]);
    }
    ensure!(done == changes.len(), "[mod-since] A setting is no longer in the file");
    // A value that would be read as something else: with a comment in it, for one.
    let now = read(&out).unwrap_or_default();
    for change in changes {
        ensure!(now.iter().any(|entry| entry.same_place(change) && entry.value == change.value), "[mod-value] {} cannot have this value", change.key);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(section: &str, key: &str, nth: usize, value: &str) -> Entry {
        Entry { section: section.into(), key: key.into(), nth, value: value.into() }
    }

    #[test]
    fn only_the_value_that_is_named_changes() {
        // A byte order mark, both kinds of line ends, a comment behind a value, a key twice, a letter of another code page, and no end of line at the end.
        let file = b"\xEF\xBB\xBF; head\r\ntop=1\n\r\n[ Main ] ; note\r\n\tKey = 2 ; note\r\nkey=3\r\nraw=\xe9\r\n# x=1\r\nempty=\r\nlast=x";
        let all = read(file).unwrap();
        let wanted = [one("", "top", 0, "1"), one("Main", "Key", 0, "2"), one("Main", "key", 1, "3"), one("Main", "empty", 0, ""), one("Main", "last", 0, "x")];
        assert_eq!(all, wanted);
        assert_eq!(write(file, &[]).unwrap(), file);
        for entry in &all {
            assert_eq!(write(file, std::slice::from_ref(entry)).unwrap(), file, "its own value");
        }
        let changed = write(file, &[one("main", "KEY", 1, "30"), one("main", "empty", 0, "a b"), one("", "top", 0, "")]).unwrap();
        let expected = b"\xEF\xBB\xBF; head\r\ntop=\n\r\n[ Main ] ; note\r\n\tKey = 2 ; note\r\nkey=30\r\nraw=\xe9\r\n# x=1\r\nempty=a b\r\nlast=x";
        assert_eq!(changed, expected, "{}", String::from_utf8_lossy(&changed));
    }

    #[test]
    fn a_value_that_would_be_read_as_another_is_refused() {
        let file = "[a]\nname=José\nx=1;2\ny= ; note\n".as_bytes();
        assert_eq!(read(file).unwrap()[1].value, "1;2");
        for bad in ["a\nb", " padded", "padded ", "a ; b", "a\0", "\u{1b}", &"x".repeat(2000)] {
            let error = write(file, &[one("a", "x", 0, bad)]).unwrap_err().to_string();
            assert!(error.starts_with("[mod-value]"), "{bad:?}: {error}");
        }
        assert_eq!(write(file, &[one("a", "name", 0, "Zoé")]).unwrap(), "[a]\nname=Zoé\nx=1;2\ny= ; note\n".as_bytes());
        assert_eq!(write(file, &[one("a", "y", 0, "5")]).unwrap(), "[a]\nname=José\nx=1;2\ny=5 ; note\n".as_bytes());
        assert!(write(file, &[one("a", "x", 1, "5")]).unwrap_err().to_string().starts_with("[mod-since]"));
        // Another code page: its own letters stay, and none is added.
        assert!(write(b"a=\xe9\nb=1\n", &[one("", "b", 0, "\u{e9}")]).is_err());
        assert_eq!(write(b"a=\xe9\nb=1\n", &[one("", "b", 0, "2")]).unwrap(), b"a=\xe9\nb=2\n");
    }

    #[test]
    fn what_is_no_plain_ini_is_left_alone() {
        for bad in [&b"MZ\x90\0\x03"[..], b"\xff\xfea\0=\0", b"just some text", b"[open\nx=1", b"=5", b"[a] x\n"] {
            assert_eq!(read(bad), None, "{bad:?}");
            assert!(write(bad, &[]).is_err());
        }
        assert_eq!(read(b"").unwrap(), []);
    }
}
