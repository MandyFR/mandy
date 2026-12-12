//! Cheaper forms of the console's legacy product (`0 × anything = +0`: `v_mul_legacy_f32`,
//! `v_mac_legacy_f32`, `v_mad_legacy_f32`) that give the same bits as the form the
//! translation makes without them (`Lower::legacy_mul`). Off unless asked for.
//!
//! `LEONIDA_LEGACY_MUL=<bits>` (decimal or `0x` hex; unset or `0`: off):
//! - [`FOLD`] (1): the plain product where the factors' own instructions prove it equal to the
//!   legacy one: a positive normal constant times a factor that is never -0 nor a negative
//!   denormal (an integer converted to float, an absolute value, a square), or two factors
//!   that are never negative and never infinite or NaN (integers converted unsigned). No zero
//!   test and no select.
//! - [`MIN_TEST`] (2): for two factors neither of which is a constant, one zero test
//!   `FMin(|a|, |b|) == 0` instead of `a == 0 || b == 0` (`FMin` returns the number of a
//!   number and a NaN, as D3D asks of it). The same instructions on a host whose compiler
//!   takes the `or` into its compare, one fewer on one that does not; a factor that is never
//!   negative goes in without its `FAbs`.
//!
//! The proofs, case by case over ±0, denormals, infinities and NaNs under both denormal
//! modes, are in `lower.rs` (`legacy_mul_tests`), which runs the forms on the CPU.
//!
//! `LEONIDA_DIAG_ONLY=<file>`: the switch acts only on the programs whose hash (16 hex digits,
//! as the logs name programs) the file lists, one per line, for an A/B on those programs
//! alone; every other program is translated as without it. Without it, it acts on every
//! program.
//!
//! A program the switch acts on is kept apart in the shader cache ([`keyed`]): its key takes
//! the switch, so the arms never share a translation and the entries without it stay.

use std::cell::Cell;
use std::collections::HashSet;
use std::sync::OnceLock;

/// The plain product where it is proven to give the legacy product's bits.
pub const FOLD: u32 = 1;
/// One `FMin(|a|, |b|) == 0` zero test for two factors that are not constants.
pub const MIN_TEST: u32 = 2;
/// Every form.
pub const ALL: u32 = FOLD | MIN_TEST;

/// The forms `LEONIDA_LEGACY_MUL` asks for.
pub fn switches() -> u32 {
    static ON: OnceLock<u32> = OnceLock::new();
    *ON.get_or_init(|| parse(std::env::var("LEONIDA_LEGACY_MUL").ok().as_deref()))
}

/// `LEONIDA_LEGACY_MUL`'s value as forms; none when unset or unreadable.
fn parse(value: Option<&str>) -> u32 {
    value
        .map(str::trim)
        .and_then(|v| match v.strip_prefix("0x") {
            Some(hex) => u32::from_str_radix(hex, 16).ok(),
            None => v.parse().ok(),
        })
        .map_or(0, |n| n & ALL)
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

/// The forms that act on the program of hash `hash` (`by_hash::hash`).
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

/// One line for the log at the start, when the switch is on.
pub fn summary() -> Option<String> {
    let on = switches();
    if on == 0 {
        return None;
    }
    let scope = match only() {
        Some(list) => format!("only the {} programs of LEONIDA_DIAG_ONLY", list.len()),
        None => "every program".to_owned(),
    };
    Some(format!("LEONIDA_LEGACY_MUL={on}: exact cheaper legacy products (1 plain where proven, 2 one FMin zero test), on {scope}"))
}

/// `rules` (`emit::rules_for`) for the shader cache's key of `container`: as it is for a
/// program the switch does not act on, else with the forms that act on it.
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
    h.update(b"leonida legacy product forms");
    h.update(&rules);
    h.update(&on.to_le_bytes());
    *h.finalize().as_bytes()
}

thread_local! {
    /// The forms acting on the program being emitted on this thread ([`enter`]).
    static ACTIVE: Cell<u32> = const { Cell::new(0) };
    /// For tests on this thread: the forms, whatever the environment and [`enter`] say.
    #[cfg(test)]
    static TEST: Cell<Option<u32>> = const { Cell::new(None) };
}

/// Restores the forms that held before [`enter`] when dropped.
pub(super) struct Entered(u32);

impl Drop for Entered {
    fn drop(&mut self) {
        ACTIVE.set(self.0);
    }
}

/// Makes the forms acting on program `hash` the current ones on this thread until the result
/// is dropped.
pub(super) fn enter(hash: u64) -> Entered {
    Entered(ACTIVE.replace(for_program(hash)))
}

/// Whether `form` acts on the program being emitted on this thread.
pub(super) fn on(form: u32) -> bool {
    #[cfg(test)]
    if let Some(bits) = TEST.get() {
        return bits & form != 0;
    }
    ACTIVE.get() & form != 0
}

/// For tests: the forms on this thread (`None`: as the environment says); the old setting.
#[cfg(test)]
pub(super) fn set_test(bits: Option<u32>) -> Option<u32> {
    TEST.replace(bits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_and_lists_read_as_documented() {
        assert_eq!(parse(None), 0);
        assert_eq!(parse(Some("0")), 0);
        assert_eq!(parse(Some(" 1 ")), FOLD);
        assert_eq!(parse(Some("2")), MIN_TEST);
        assert_eq!(parse(Some("0x3")), ALL);
        assert_eq!(parse(Some("255")), ALL);
        assert_eq!(parse(Some("on")), 0);
        let l = parse_list("0123456789abcdef 3.4 ms\n# note\n\nfedcba9876543210\nshort\n");
        assert_eq!(l.len(), 2);
        assert!(l.contains(&0x0123_4567_89ab_cdef));
        assert!(l.contains(&0xfedc_ba98_7654_3210));
    }

    #[test]
    fn keys_do_not_change_without_the_switch() {
        if switches() == 0 {
            assert_eq!(keyed(b"not a container", [7; 32]), [7; 32]);
        }
    }
}
