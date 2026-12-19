//! Diagnostics: the constants a compute program reads, at its dispatch:
//! `LEONIDA_CB_PEEK=<program hash>:<offset>,<offset>,...`, off by default.
//!
//! At each dispatch of the program named (its translated stage's hash, as
//! the log and the pipeline lists show it), once a minute at most, a line
//! at INFO gives, for every constant buffer the dispatch binds (each root
//! view, and each constant view in the first [`TABLE_ENTRIES`] entries of
//! each root table), the 32-bit words at the offsets asked that lie inside
//! it. A root view's kind is not told apart: a root shader-resource view's
//! bytes are given too, under its parameter. The bytes are read on the CPU
//! from title memory when the title records the dispatch (where the
//! runtime's views show them whole and no mapping change is under way; else
//! the view is said unread), not as the card reads them: constants written
//! later in the frame are not seen.
//!
//! Off, one check of a value read once at startup per dispatch.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// The entries of a root table searched for constant views.
pub(crate) const TABLE_ENTRIES: u64 = 32;
/// The most offsets the switch takes.
const MOST_OFFSETS: usize = 32;
const EVERY: Duration = Duration::from_secs(60);

/// What `LEONIDA_CB_PEEK` asks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Peek {
    /// The program's hash, lower case.
    pub(crate) hash: String,
    /// Byte offsets, each a multiple of 4.
    pub(crate) offsets: Vec<u32>,
}

/// `LEONIDA_CB_PEEK`: unset, empty or an off word: off; else
/// `hash:offset,offset,...` (offsets hexadecimal with `0x`, else decimal;
/// multiples of 4). Anything else is off, with a warning.
pub(crate) fn parse(value: Option<&str>) -> (Option<Peek>, Option<String>) {
    let Some(raw) = value else { return (None, None) };
    let said = raw.trim();
    if matches!(said.to_ascii_lowercase().as_str(), "" | "0" | "off" | "false" | "no") {
        return (None, None);
    }
    let bad = || (None, Some(format!("{said:?} is not `hash:offset,offset,...` (offsets multiples of 4); off")));
    let Some((hash, list)) = said.split_once(':') else { return bad() };
    let hash = hash.trim().to_ascii_lowercase();
    if hash.is_empty() || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return bad();
    }
    let mut offsets = Vec::new();
    for o in list.split(',') {
        let o = o.trim();
        let value = match o.strip_prefix("0x").or_else(|| o.strip_prefix("0X")) {
            Some(hex) => u32::from_str_radix(hex, 16).ok(),
            None => o.parse::<u32>().ok(),
        };
        match value {
            Some(v) if v % 4 == 0 => offsets.push(v),
            _ => return bad(),
        }
    }
    if offsets.is_empty() || offsets.len() > MOST_OFFSETS {
        return bad();
    }
    (Some(Peek { hash, offsets }), None)
}

/// The switch, read once; its line said then.
pub(crate) fn wanted() -> Option<&'static Peek> {
    static READ: OnceLock<Option<Peek>> = OnceLock::new();
    READ.get_or_init(|| {
        let (peek, warning) = parse(std::env::var("LEONIDA_CB_PEEK").ok().as_deref());
        if let Some(w) = warning {
            tracing::warn!("LEONIDA_CB_PEEK: {w}");
        }
        if let Some(p) = &peek {
            tracing::info!(
                program = %p.hash,
                offsets = ?p.offsets.iter().map(|o| format!("{o:#x}")).collect::<Vec<_>>(),
                "constant peek: on; the words at these offsets of the constants the program's dispatches bind, said \
                 once a minute at most (LEONIDA_CB_PEEK)"
            );
        }
        peek
    })
    .as_ref()
}

/// Whether a line is due now (and, if so, the next one in a minute).
pub(crate) fn due() -> bool {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let now = Instant::now();
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.is_some_and(|at| now.saturating_duration_since(at) < EVERY) {
        return false;
    }
    *last = Some(now);
    true
}

/// The words at `offsets` inside `size` bytes, from `read` (which gives
/// the word at an offset, or None where it cannot): `offset=value` each,
/// `offset=?` where unread; offsets past the size left out.
pub(crate) fn words(offsets: &[u32], size: u64, mut read: impl FnMut(u32) -> Option<u32>) -> String {
    let mut out = String::new();
    for &o in offsets.iter().filter(|&&o| u64::from(o) + 4 <= size) {
        if !out.is_empty() {
            out.push(' ');
        }
        match read(o) {
            Some(v) => out.push_str(&format!("{o:#x}={v:#010x} ({})", f32::from_bits(v))),
            None => out.push_str(&format!("{o:#x}=?")),
        }
    }
    out
}

/// The words at `offsets` of the `size` bytes of title memory at
/// `address`, read now on the CPU.
pub(crate) fn title_words(offsets: &[u32], address: u64, size: u64) -> String {
    let len = offsets.iter().map(|&o| u64::from(o) + 4).filter(|&e| e <= size).max().unwrap_or(0);
    if len == 0 {
        return String::new();
    }
    let Some(_held) = crate::watch::title_memory_reading_now(address as usize, len as usize)
        .filter(|_| crate::titleviews::shown(address as usize, len as usize))
    else {
        return words(offsets, size, |_| None);
    };
    words(offsets, size, |o| {
        // SAFETY: title memory the runtime's views show whole, mapped while
        // `_held` lives; read unaligned, as a copy (the title may write it).
        Some(unsafe { ((address + u64::from(o)) as *const u32).read_unaligned() })
    })
}

#[cfg(test)]
mod tests {
    use super::{Peek, parse, words};

    #[test]
    fn the_switch_reads_a_hash_and_offsets() {
        for off in [None, Some(""), Some("0"), Some(" off ")] {
            assert_eq!(parse(off), (None, None), "{off:?}");
        }
        assert_eq!(
            parse(Some("71883E40620A567A:0x274,0xa0, 136,0x8c")),
            (Some(Peek { hash: "71883e40620a567a".to_owned(), offsets: vec![0x274, 0xa0, 0x88, 0x8c] }), None)
        );
        for bad in ["71883e40620a567a", "xyz:0x10", ":0x10", "71883e40620a567a:0x2", "71883e40620a567a:", "a:0xzz"] {
            let (p, warning) = parse(Some(bad));
            assert!(p.is_none() && warning.is_some(), "{bad}");
        }
    }

    #[test]
    fn words_inside_the_size_are_given_and_unread_ones_marked() {
        let line = words(&[0x0, 0x8, 0x10], 0x10, |o| (o == 0).then_some(1.0f32.to_bits()));
        assert_eq!(line, "0x0=0x3f800000 (1) 0x8=?");
        assert_eq!(words(&[0x10], 0x10, |_| Some(0)), "");
    }

    /// The peek is asked at both dispatch paths: the direct one and the
    /// indirect one (after its compute bind succeeded), where the reflection
    /// passes go.
    #[test]
    fn both_dispatch_paths_peek() {
        let code = include_str!("draw.rs").replace("\r\n", "\n");
        let body = |name: &str| {
            let at = code.find(&format!("pub(crate) fn {name}(")).unwrap_or_else(|| panic!("{name} not found"));
            let rest = &code[at..];
            let end = ["\n    pub(crate) fn ", "\n    fn ", "\n    pub fn "]
                .iter()
                .filter_map(|m| rest[1..].find(m))
                .min()
                .unwrap_or(rest.len() - 1);
            &rest[..end + 1]
        };
        for name in ["dispatch", "execute_indirect"] {
            assert!(body(name).contains("crate::cbpeek::wanted()"), "{name} does not peek");
        }
        let indirect = body("execute_indirect");
        let bind = indirect.find("DISPATCH => self.bind(list, p, true)").expect("indirect compute bind");
        let gate = indirect[bind..].find("if !ran {").map(|i| i + bind).expect("ran test");
        let peek = indirect.find("crate::cbpeek::wanted()").expect("peek");
        assert!(peek > gate, "the indirect peek comes after the bind and its test");
    }
}
