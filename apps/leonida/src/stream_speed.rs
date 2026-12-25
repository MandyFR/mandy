//! Finer textures at high speed (the `sharp_at_speed` option of F1, `LEONIDA_SHARP_AT_SPEED`; off by default).
//!
//! While the player drives fast the title takes a streamed texture up to a lower level than it wants
//! ([`Rule::Off`]): what is passed by is not loaded in full, and the street stays soft. That one choice is let go
//! where the card's memory and the reads have room ([`Rule::Auto`]), or always ([`Rule::Always`]). Only the choice
//! of a level that rises is changed: the speed itself is shared with the title's other rules and stays untouched.
//!
//! It takes memory of the card, so the menu offers it, and its file is followed, on a card of more than 8 GB alone
//! ([`leonida_hle::settings::sharp_at_speed`]). With the option off nothing of the title is changed.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md).

use std::sync::OnceLock;

use leonida_hle::modules::dstorage::oldest;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rule {
    /// The title's own.
    Off,
    /// Let go while the card is under its target and the reads come at once.
    Auto,
    Always,
}

/// The oldest read may wait this long, in microseconds, for the reads to be said to come at once.
const AT_ONCE_US: u64 = 25_000;

impl Rule {
    fn of(value: u32) -> Self {
        match value {
            1 => Self::Auto,
            2 => Self::Always,
            _ => Self::Off,
        }
    }

    fn applies(self, wanted: u8, current: u8, at_speed: impl FnOnce() -> bool) -> bool {
        wanted > current && self != Self::Always && at_speed()
    }

    fn limit(
        self,
        wanted: u8,
        current: u8,
        large: bool,
        side: bool,
        room: bool,
        age_us: u64,
    ) -> u8 {
        if self == Self::Auto && room && age_us <= AT_ONCE_US {
            return wanted.min(if large { 3 } else { 2 });
        }
        let title = if !large {
            0
        } else if side {
            1
        } else {
            wanted.min(2)
        };
        // A transient backlog can postpone an upgrade, but must not undo
        // the preceding one and force another load on recovery.
        if self == Self::Auto {
            title.max(current)
        } else {
            title
        }
    }
}

/// Where the title keeps its motion, and the rule of this run.
static MOTION: OnceLock<(usize, Rule)> = OnceLock::new();

/// Whether the player drives, at a speed the title's rule is for or above.
fn at_speed(state: usize) -> bool {
    // SAFETY: the exact build's mapped motion globals, naturally aligned.
    unsafe {
        ((state + 0x1d) as *const u8).read_volatile() == 1
            && ((state + 0x10) as *const f32).read_volatile()
                >= ((state + 0x30) as *const f32).read_volatile()
    }
}

/// In place of the title's limit on a texture's rising level: the level `wanted`, the one it has (`current`), and the
/// thing that wears it, or null.
extern "system" fn choose(wanted: u8, current: u8, object: usize) -> u32 {
    let Some(&(state, rule)) = MOTION.get() else {
        return u32::from(wanted);
    };
    if !rule.applies(wanted, current, || at_speed(state)) {
        return u32::from(wanted);
    }
    // SAFETY: callers pass a resolved object or null. The original's
    // unordered comparison takes the large arm for a NaN.
    let large = object != 0
        && unsafe {
            let value = ((object + 0xc8) as *const f32).read_unaligned();
            value >= 7.0 || value.is_nan()
        };
    // SAFETY: the mapped motion state's direction flag.
    let side = large && unsafe { ((state + 0x20) as *const u8).read_volatile() != 0 };
    u32::from(rule.limit(
        wanted,
        current,
        large,
        side,
        leonida_hle::cardmem::has_room(),
        oldest::us(),
    ))
}

/// Replaces the title's limit in the image at `base` where the option asks for it. Call before the title runs, after
/// the settings are loaded.
pub fn install(blake3_hex: &str, base: usize) {
    let rule = Rule::of(leonida_hle::settings::sharp_at_speed());
    if rule == Rule::Off {
        return;
    }
    let Some((f, motion)) = leonida_game::hooks::hooks(blake3_hex)
        .and_then(|h| Some((h.stream_speed.as_ref()?, h.mip_counts.as_ref()?.motion)))
    else {
        tracing::warn!(
            "hook: none for this build (textures at speed): sharp_at_speed does nothing"
        );
        return;
    };
    // Before the jump: the function answers for the title from its first call.
    let _ = MOTION.set((base + motion, rule));
    // SAFETY: the table is for this exact image (its hash), mapped at `base`, its entry compared by the call; the
    // replacement has the function's signature (two bytes and an object, a level in eax, for one caller passes the
    // whole register on) and no title code runs yet.
    match unsafe { leonida_loader::replace(base + f.rva, &f.entry, choose as *const () as usize) } {
        Ok(()) => {
            if rule == Rule::Auto {
                oldest::observe();
            }
            tracing::info!(
                ?rule,
                "hook: textures are taken up at speed too (sharp_at_speed, title+{:#x})",
                f.rva
            );
        }
        Err(e) => tracing::warn!(
            "hook: textures at speed left as the title has them (title+{:#x}): {e}",
            f.rva
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_and_levels_that_do_not_rise_are_the_titles() {
        assert_eq!(
            [0, 1, 2, 3].map(Rule::of),
            [Rule::Off, Rule::Auto, Rule::Always, Rule::Off]
        );
        for rule in [Rule::Off, Rule::Auto, Rule::Always] {
            assert!(!rule.applies(2, 3, || unreachable!()));
            assert!(!rule.applies(2, 2, || unreachable!()));
        }
        assert!(!Rule::Always.applies(3, 0, || unreachable!()));
        assert!(!Rule::Auto.applies(3, 0, || false));
        assert!(Rule::Off.applies(3, 0, || true));
        assert_eq!(
            leonida_hle::settings::sharp_at_speed(),
            0,
            "nothing is asked for by itself"
        );
    }

    #[test]
    fn auto_only_relaxes_a_healthy_queue_and_never_exceeds_demand() {
        for (large, side, title, auto) in [
            (false, false, 0, 2),
            (true, false, 2, 3),
            (true, true, 1, 3),
        ] {
            assert_eq!(Rule::Off.limit(3, 0, large, side, true, 0), title);
            assert_eq!(Rule::Auto.limit(3, 0, large, side, true, 25_000), auto);
            assert_eq!(Rule::Auto.limit(3, 0, large, side, true, 25_001), title);
            assert_eq!(Rule::Auto.limit(3, 0, large, side, false, 0), title);
            assert_eq!(Rule::Auto.limit(1, 0, large, side, true, 0), 1);
        }
    }

    #[test]
    fn auto_keeps_level_two_when_a_three_request_meets_backlog_or_a_full_card() {
        for (large, side) in [(false, false), (true, true), (true, false)] {
            assert_eq!(Rule::Auto.limit(3, 2, large, side, true, 25_001), 2);
            assert_eq!(Rule::Auto.limit(3, 2, large, side, false, 0), 2);
        }
        assert_eq!(Rule::Auto.limit(3, 2, true, true, true, 0), 3);
        assert_eq!(Rule::Off.limit(3, 2, false, false, true, 0), 0);
    }

    #[test]
    fn vehicle_flag_and_inclusive_speed_threshold_are_both_required() {
        let mut state = [0u32; 13];
        let sample = |v: &[u32; 13]| at_speed(v.as_ptr() as usize);
        state[12] = 28f32.to_bits();
        state[4] = 28f32.to_bits();
        assert!(!sample(&state));
        state[7] = 1 << 8;
        assert!(sample(&state));
        state[4] = 27.9f32.to_bits();
        assert!(!sample(&state));
        state[4] = f32::NAN.to_bits();
        assert!(!sample(&state));
    }
}
