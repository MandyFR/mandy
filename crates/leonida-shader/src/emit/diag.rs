//! Diagnostic switches that take out one kind of exactness code each, to measure on the
//! card what that code costs. Never for play: most of them change the image.
//!
//! Each switch is an environment variable read once (any value but `0` turns it on):
//! - `LEONIDA_DIAG_PLAIN_MUL` ([`PLAIN_MUL`]): the console's legacy product (`0 × anything =
//!   0`, `v_mul_legacy_f32`, `v_mac_legacy_f32`, `v_mad_legacy_f32`) as the plain product,
//!   without its zero tests and select. Changes the image where a factor is 0 and the other
//!   infinite or NaN.
//! - `LEONIDA_DIAG_PLAIN_MINMAX` ([`PLAIN_MINMAX`]): float minimum and maximum as the host's
//!   FMin/FMax, without the order of -0 below +0. Changes the sign of some zeros.
//! - `LEONIDA_DIAG_NATIVE_F16` ([`NATIVE_F16`]): f32 to f16 as the host's `legacyF32ToF16`
//!   instead of the conversion on the bits. Changes the rounding (the host rounds as it likes)
//!   and NaN payloads.
//! - `LEONIDA_DIAG_NO_UMIN` ([`NO_UMIN`]): no `UMin(offset, 0x7FFFFFC0)` (or element index)
//!   before a buffer access through a descriptor of the heap, whose accesses the host bounds
//!   itself. Root views (no bounds on the host) keep it. Same image while no offset wraps.
//! - `LEONIDA_DIAG_UNIFORM` ([`UNIFORM`]): each SGPR number a scalar instruction or a scalar
//!   load writes taken through `WaveReadLaneFirst`, so the driver sees it as the same in every
//!   lane (a pixel program's helper lanes keep their own, as `v_readfirstlane` does there).
//!   Not done in a program whose scalars written where only some lanes run are read where the
//!   others run too (`lower::scalar_escapes`): there they are not one value per host wave.
//!   Elsewhere every lane of a host wave holds the same number, so the image is the same.
//!
//! `LEONIDA_DIAG_ONLY=<file>`: the switches act only on the programs whose hash (16 hex
//! digits, as the logs name programs) the file lists, one per line; every other program is
//! translated as without them. Without it they act on every program.
//!
//! A program the switches act on is kept apart in the shader cache ([`keyed`]): its key takes
//! the switches, so the arms never share a translation and the plain one stays.

use std::cell::Cell;
use std::collections::HashSet;
use std::sync::OnceLock;

/// `LEONIDA_DIAG_PLAIN_MUL`.
pub const PLAIN_MUL: u32 = 1;
/// `LEONIDA_DIAG_PLAIN_MINMAX`.
pub const PLAIN_MINMAX: u32 = 2;
/// `LEONIDA_DIAG_NATIVE_F16`.
pub const NATIVE_F16: u32 = 4;
/// `LEONIDA_DIAG_NO_UMIN`.
pub const NO_UMIN: u32 = 8;
/// `LEONIDA_DIAG_UNIFORM`.
pub const UNIFORM: u32 = 16;

/// The switches by bit: variable, short name.
pub const NAMES: [(&str, &str); 5] = [
    ("LEONIDA_DIAG_PLAIN_MUL", "plain_mul"),
    ("LEONIDA_DIAG_PLAIN_MINMAX", "plain_minmax"),
    ("LEONIDA_DIAG_NATIVE_F16", "native_f16"),
    ("LEONIDA_DIAG_NO_UMIN", "no_umin"),
    ("LEONIDA_DIAG_UNIFORM", "uniform"),
];

/// What [`counts`] holds besides one count per switch: the guards kept for root views
/// ([`NO_UMIN`]), and whether [`UNIFORM`] was left out for scalar escapes.
pub const KEPT_ROOT: usize = 5;
pub const UNIFORM_LEFT_OUT: usize = 6;

/// The switches set in the environment.
pub fn switches() -> u32 {
    static ON: OnceLock<u32> = OnceLock::new();
    *ON.get_or_init(|| {
        NAMES.iter().enumerate().fold(0, |bits, (k, (name, _))| {
            let on = std::env::var_os(name).is_some_and(|v| !v.is_empty() && v != "0");
            bits | (u32::from(on) << k)
        })
    })
}

/// The programs of `LEONIDA_DIAG_ONLY`, if it names a file; an unreadable file lists none.
pub fn only() -> Option<&'static HashSet<u64>> {
    static ONLY: OnceLock<Option<HashSet<u64>>> = OnceLock::new();
    ONLY.get_or_init(|| {
        let path = std::env::var_os("LEONIDA_DIAG_ONLY").filter(|p| !p.is_empty())?;
        let text = std::fs::read_to_string(path).unwrap_or_default();
        Some(parse_list(&text))
    })
    .as_ref()
}

/// The hashes of a list: the first word of each line, 16 hex digits; other lines are skipped.
fn parse_list(text: &str) -> HashSet<u64> {
    text.lines()
        .filter_map(|l| l.split_whitespace().next())
        .filter(|w| w.len() == 16)
        .filter_map(|w| u64::from_str_radix(w, 16).ok())
        .collect()
}

/// The switches that act on the program of hash `hash` (`by_hash::hash`).
pub fn for_program(hash: u64) -> u32 {
    let on = switches();
    if on == 0 {
        return 0;
    }
    match only() {
        Some(list) if !list.contains(&hash) => 0,
        _ => on,
    }
}

/// One line for the log at the start: the switches on, and the programs listed.
pub fn summary() -> Option<String> {
    let on = switches();
    if on == 0 {
        return None;
    }
    let names: Vec<&str> = NAMES.iter().enumerate().filter(|(k, _)| on >> k & 1 != 0).map(|(_, n)| n.0).collect();
    let scope = match only() {
        Some(list) => format!("only the {} programs of LEONIDA_DIAG_ONLY", list.len()),
        None => "every program (LEONIDA_DIAG_ONLY unset)".to_owned(),
    };
    Some(format!("translator diagnostic switches on (never for play: the image may change): {}; acting on {scope}", names.join(", ")))
}

/// `rules` (`emit::rules_for`) for the shader cache's key of `container`: as it is for a
/// program no switch acts on, else with the switches that act on it.
pub fn keyed(container: &[u8], rules: [u8; 32]) -> [u8; 32] {
    if switches() == 0 {
        return rules;
    }
    let Ok(c) = crate::dxbc::Container::parse(container) else {
        return rules;
    };
    let on = for_program(super::by_hash::hash(&c));
    if on == 0 {
        return rules;
    }
    let mut h = blake3::Hasher::new();
    h.update(b"leonida diag switches");
    h.update(&rules);
    h.update(&on.to_le_bytes());
    *h.finalize().as_bytes()
}

thread_local! {
    /// The switches acting on the program being emitted on this thread ([`enter`]).
    static ACTIVE: Cell<u32> = const { Cell::new(0) };
    /// The hash of that program, and what the switches took out in its last lowering:
    /// one count per switch, then [`KEPT_ROOT`] and [`UNIFORM_LEFT_OUT`].
    static HASH: Cell<u64> = const { Cell::new(0) };
    /// The last program entered that a switch acts on, for [`take_report`].
    static LAST: Cell<u64> = const { Cell::new(0) };
    static COUNTS: Cell<[u32; 7]> = const { Cell::new([0; 7]) };
}

/// Restores the switches that held before [`enter`] when dropped.
pub(super) struct Entered(u32, u64);

impl Drop for Entered {
    fn drop(&mut self) {
        ACTIVE.set(self.0);
        HASH.set(self.1);
    }
}

/// Makes the switches acting on program `hash` the current ones on this thread until the
/// result is dropped; the counts start again.
pub(super) fn enter(hash: u64) -> Entered {
    let on = for_program(hash);
    if on != 0 {
        COUNTS.set([0; 7]);
        LAST.set(hash);
    }
    Entered(ACTIVE.replace(on), HASH.replace(hash))
}

/// Whether `switch` acts on the program being emitted on this thread.
pub(super) fn on(switch: u32) -> bool {
    ACTIVE.get() & switch != 0
}

/// One more of `what` ([`PLAIN_MUL`]... by bit, or [`KEPT_ROOT`]/[`UNIFORM_LEFT_OUT`] by index).
pub(super) fn count_switch(switch: u32) {
    count_at(switch.trailing_zeros() as usize);
}

pub(super) fn count_at(k: usize) {
    COUNTS.with(|c| {
        let mut n = c.get();
        n[k] = n[k].saturating_add(1);
        c.set(n);
    });
}

/// The counts start again (each lowering tried: the last one is the one kept, mostly).
pub(super) fn restart() {
    if ACTIVE.get() != 0 {
        COUNTS.set([0; 7]);
    }
}

/// What the switches took out of the last program emitted on this thread that they acted on,
/// as one line for the log; taken once.
pub fn take_report() -> Option<String> {
    if ACTIVE.get() != 0 {
        return None;
    }
    let hash = LAST.replace(0);
    let n = COUNTS.replace([0; 7]);
    let on = if hash == 0 { 0 } else { for_program(hash) };
    if on == 0 {
        return None;
    }
    let mut parts: Vec<String> = NAMES
        .iter()
        .enumerate()
        .filter(|(k, _)| on >> k & 1 != 0)
        .map(|(k, (_, short))| format!("{short} {}", n[k]))
        .collect();
    if on & NO_UMIN != 0 {
        parts.push(format!("guards kept for root views {}", n[KEPT_ROOT]));
    }
    if on & UNIFORM != 0 && n[UNIFORM_LEFT_OUT] != 0 {
        parts.push("uniform left out (scalars escape lane regions)".to_owned());
    }
    Some(format!("{hash:016x}: {}", parts.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_takes_the_first_word_of_lines_of_16_hex_digits() {
        let l = parse_list("0123456789abcdef 3.4 ms\n# note\n\nfedcba9876543210\nshort\n");
        assert_eq!(l.len(), 2);
        assert!(l.contains(&0x0123_4567_89ab_cdef));
        assert!(l.contains(&0xfedc_ba98_7654_3210));
    }

    #[test]
    fn keys_do_not_change_without_switches() {
        if switches() == 0 {
            assert_eq!(keyed(b"not a container", [7; 32]), [7; 32]);
        }
    }
}
