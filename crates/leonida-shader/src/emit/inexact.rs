//! `LEONIDA_INEXACT_HASHES`: a diagnostic that keeps the translator's inexact or unproven forms
//! to the programs it names, every other program translated exact. For finding the one program
//! (and then the one pass) behind an artefact by halving the set of programs from run to run.
//!
//! The value is a list separated by commas or spaces of program hashes (`by_hash::hash`, the 16
//! hex digits the logs and saved shaders name a program with; `0x` optional, fewer digits read
//! as a number) and of inclusive ranges `<lo>-<hi>` of them. `none` (or a list where nothing
//! parses) names no program: every program is exact. Unset or empty: off, every program as the
//! other switches say.
//!
//! Forced exact for a program not named: `LEONIDA_FLM3`, `LEONIDA_NATIVE_F16`,
//! `LEONIDA_NATIVE_F16_EXT` (and a per-program tune that asks for them), `LEONIDA_JOINED_SCANS`
//! and the plain legacy product of `LEONIDA_LEGACY_MUL`. Not `LEONIDA_HALF_PAIRS`: a vertex and
//! a pixel program must agree on it, so it stays a switch of the whole run.
//!
//! Not one of the translator's switches (`crate::SWITCHES`): only the key of a program forced
//! exact takes it ([`keyed`]), and that mark does not depend on the list. A named program keeps
//! the key of a run without the variable, so moving programs in and out of the list reuses the
//! translations of both sides once each was made.

use std::sync::OnceLock;

/// The programs that keep the inexact forms.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Gate {
    hashes: Vec<u64>,
    ranges: Vec<(u64, u64)>,
}

impl Gate {
    /// Whether program `hash` keeps the inexact forms.
    pub(crate) fn names(&self, hash: u64) -> bool {
        self.hashes.binary_search(&hash).is_ok() || self.ranges.iter().any(|&(lo, hi)| (lo..=hi).contains(&hash))
    }
}

fn hex(token: &str) -> Option<u64> {
    let t = token.trim();
    let t = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")).unwrap_or(t);
    if t.is_empty() || t.len() > 16 {
        return None;
    }
    u64::from_str_radix(t, 16).ok()
}

/// The gate a value of the variable asks for (`None`: off) and the tokens it could not read.
pub(crate) fn parse(value: Option<&str>) -> (Option<Gate>, Vec<String>) {
    let Some(value) = value.map(str::trim).filter(|v| !v.is_empty()) else {
        return (None, Vec::new());
    };
    let mut gate = Gate::default();
    let mut bad = Vec::new();
    for token in value.split(|c: char| c == ',' || c == ';' || c.is_whitespace()).filter(|t| !t.is_empty()) {
        if token.eq_ignore_ascii_case("none") {
            continue;
        }
        let read = match token.split_once('-') {
            Some((lo, hi)) => match (hex(lo), hex(hi)) {
                (Some(lo), Some(hi)) if lo <= hi => {
                    gate.ranges.push((lo, hi));
                    true
                }
                _ => false,
            },
            None => match hex(token) {
                Some(h) => {
                    gate.hashes.push(h);
                    true
                }
                None => false,
            },
        };
        if !read {
            bad.push(token.to_owned());
        }
    }
    gate.hashes.sort_unstable();
    gate.hashes.dedup();
    (Some(gate), bad)
}

#[cfg(test)]
thread_local! {
    /// For tests on this thread: the gate, whatever the environment says.
    static TEST: std::cell::Cell<Option<Option<&'static Gate>>> = const { std::cell::Cell::new(None) };
}

/// The gate of this run (`None`: the variable is off), read once.
fn gate() -> Option<&'static Gate> {
    #[cfg(test)]
    if let Some(gate) = TEST.get() {
        return gate;
    }
    static GATE: OnceLock<Option<Gate>> = OnceLock::new();
    GATE.get_or_init(|| {
        let (gate, bad) = parse(std::env::var("LEONIDA_INEXACT_HASHES").ok().as_deref());
        if let Some(g) = &gate {
            eprintln!(
                "LEONIDA_INEXACT_HASHES: inexact forms kept for {} program(s) and {} range(s), every other program exact",
                g.hashes.len(),
                g.ranges.len()
            );
        }
        if !bad.is_empty() {
            eprintln!("LEONIDA_INEXACT_HASHES: not read (a hash or <lo>-<hi> in hex): {}", bad.join(", "));
        }
        gate
    })
    .as_ref()
}

/// For tests: `f` with `gate` on this thread (`None`: off), whatever the environment says.
#[cfg(test)]
pub(crate) fn with_gate<R>(gate: Option<Gate>, f: impl FnOnce() -> R) -> R {
    let leaked: Option<&'static Gate> = gate.map(|g| &*Box::leak(Box::new(g)));
    crate::ir::scoped(&TEST, Some(leaked), f)
}

/// Whether program `hash` is translated exact because the variable leaves it out.
pub fn forced_exact(hash: u64) -> bool {
    gate().is_some_and(|g| !g.names(hash))
}

/// Whether the program being emitted on this thread is translated exact ([`forced_exact`] of
/// `by_hash::current_hash`).
pub(crate) fn exact_now() -> bool {
    forced_exact(super::by_hash::current_hash())
}

/// `digest` (`by_hash::rules_for`) marked for a program forced exact; as it was otherwise.
pub(crate) fn keyed(digest: [u8; 32], hash: u64) -> [u8; 32] {
    if !forced_exact(hash) {
        return digest;
    }
    let mut f = blake3::Hasher::new();
    f.update(&digest);
    f.update(b"LEONIDA_INEXACT_HASHES: exact");
    *f.finalize().as_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unset_or_empty_is_off() {
        assert_eq!(parse(None), (None, vec![]));
        assert_eq!(parse(Some("  ")), (None, vec![]));
    }

    #[test]
    fn none_names_no_program() {
        let (gate, bad) = parse(Some("none"));
        let gate = gate.unwrap();
        assert!(bad.is_empty());
        assert!(!gate.names(0) && !gate.names(u64::MAX) && !gate.names(0x1234));
    }

    #[test]
    fn reads_hashes_and_ranges() {
        let (gate, bad) = parse(Some("0x03546D9C50D82518, ff6fdf23ce0b9048;8000000000000000-8fffffffffffffff  zz 9-1 12"));
        let gate = gate.unwrap();
        assert_eq!(bad, ["zz", "9-1"]);
        assert!(gate.names(0x0354_6d9c_50d8_2518));
        assert!(gate.names(0xff6f_df23_ce0b_9048));
        assert!(gate.names(0x12));
        assert!(gate.names(0x8000_0000_0000_0000) && gate.names(0x8fff_ffff_ffff_ffff) && gate.names(0x8abc_0000_0000_0001));
        assert!(!gate.names(0x9000_0000_0000_0000) && !gate.names(0x7fff_ffff_ffff_ffff) && !gate.names(0x13));
    }

    #[test]
    fn a_full_range_names_every_program() {
        let gate = parse(Some("0-ffffffffffffffff")).0.unwrap();
        assert!(gate.names(0) && gate.names(u64::MAX));
        assert_eq!(parse(Some("1ffffffffffffffff")).1, ["1ffffffffffffffff"]);
    }

    #[test]
    fn only_programs_forced_exact_change_their_key() {
        let digest = [5; 32];
        let gate = parse(Some("10-1f")).0;
        with_gate(gate, || {
            assert_eq!(keyed(digest, 0x15), digest);
            assert_ne!(keyed(digest, 0x20), digest);
            // (the mark does not depend on the list)
            let other = with_gate(parse(Some("none")).0, || keyed(digest, 0x20));
            assert_eq!(keyed(digest, 0x20), other);
        });
        with_gate(None, || assert_eq!(keyed(digest, 0x20), digest));
    }

    #[test]
    fn the_program_being_emitted_is_looked_up() {
        with_gate(parse(Some("abc")).0, || {
            let _in = crate::emit::by_hash::enter_hash(0xabc);
            assert!(!exact_now());
            let _out = crate::emit::by_hash::enter_hash(0xabd);
            assert!(exact_now());
        });
    }

    #[test]
    fn the_inexact_switches_follow_the_gate() {
        use crate::emit::passes;
        with_gate(parse(Some("abc")).0, || {
            passes::with_flm3(true, || {
                passes::with_joined_scans(true, || {
                    let _in = crate::emit::by_hash::enter_hash(0xabc);
                    assert!(passes::flm3() && passes::joined_scans_on());
                    let _out = crate::emit::by_hash::enter_hash(0x1);
                    assert!(!passes::flm3() && !passes::joined_scans_on());
                    assert!(!passes::native_f16() && !passes::native_f16_ext_on());
                    assert!(!crate::emit::lmul::on());
                });
            });
        });
    }
}
