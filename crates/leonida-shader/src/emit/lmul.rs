//! The console's legacy product (`0 × anything = +0`: `v_mul_legacy_f32`, `v_mac_legacy_f32`,
//! `v_mad_legacy_f32`) as the plain product where the factors' own instructions prove that it
//! gives the same bits as the form with a zero test (`Lower::legacy_mul`): a positive normal
//! constant times a factor that is never -0 nor a negative denormal (an integer converted to
//! float, an absolute value, a square, a select of those), or two factors that are finite
//! numbers never below +0 and never denormal (integers converted unsigned, +0, positive
//! normal constants). No zero test and no select for those.
//!
//! On by default; `LEONIDA_LEGACY_MUL=0` (or `off`) keeps the zero test on every legacy
//! product, for an A/B. The proof, case by case over ±0, denormals, infinities and NaNs with
//! the program's denormals kept or flushed, is in `lower.rs` (`legacy_mul_tests`), which runs
//! both forms on the CPU.
//!
//! The setting is part of every program's key in the shader cache ([`keyed`]): the two
//! settings never share a translation.

use std::sync::OnceLock;

/// Whether the plain product is taken where it is proven (unless `LEONIDA_LEGACY_MUL=0`).
pub fn plain_where_proven() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| parse(std::env::var("LEONIDA_LEGACY_MUL").ok().as_deref()))
}

/// `LEONIDA_LEGACY_MUL`'s value: on unless it is `0` or `off`.
fn parse(value: Option<&str>) -> bool {
    value
        .map(str::trim)
        .is_none_or(|v| v != "0" && !v.eq_ignore_ascii_case("off"))
}

/// One line for the log at the start, when the switch turns the plain product off.
pub fn summary() -> Option<&'static str> {
    (!plain_where_proven())
        .then_some("LEONIDA_LEGACY_MUL=0: every legacy product keeps its zero test (no plain product where proven)")
}

/// `rules` (`emit::rules_for`) for the shader cache's key of a program: as they are with the
/// switch off, else with a mark of the plain products, so that a translation made with one
/// setting is never served to the other.
pub fn keyed(rules: [u8; 32]) -> [u8; 32] {
    if !plain_where_proven() {
        return rules;
    }
    let mut h = blake3::Hasher::new();
    h.update(b"leonida legacy product: plain where proven");
    h.update(&rules);
    *h.finalize().as_bytes()
}

#[cfg(test)]
thread_local! {
    /// For tests on this thread: the setting, whatever the environment says.
    static TEST: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Whether the plain product is taken where it is proven, for the program being lowered.
pub(super) fn on() -> bool {
    #[cfg(test)]
    if let Some(on) = TEST.get() {
        return on;
    }
    plain_where_proven()
}

/// For tests: the setting on this thread (`None`: as the environment says); the old setting.
#[cfg(test)]
pub(super) fn set_test(on: Option<bool>) -> Option<bool> {
    TEST.replace(on)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_read_as_documented() {
        assert!(parse(None));
        assert!(parse(Some("1")));
        assert!(parse(Some("")));
        assert!(!parse(Some("0")));
        assert!(!parse(Some(" 0 ")));
        assert!(!parse(Some("OFF")));
    }

    #[test]
    fn the_key_is_the_rules_with_the_switch_off_and_differs_with_it_on() {
        let rules = [7; 32];
        if plain_where_proven() {
            assert_ne!(keyed(rules), rules);
            assert_ne!(keyed(rules), keyed([8; 32]));
        } else {
            assert_eq!(keyed(rules), rules);
        }
    }
}
