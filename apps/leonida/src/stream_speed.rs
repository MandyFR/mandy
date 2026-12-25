//! Finer textures at high speed (the `sharp_at_speed` option of F1, `LEONIDA_SHARP_AT_SPEED`; off by default).
//!
//! While the player drives fast the title takes a streamed texture up to a lower level than it wants
//! ([`Rule::Off`]): what is passed by is not loaded in full, and the street stays soft. That one choice is let go
//! where the card's memory and the reads have room ([`Rule::Auto`]), or always ([`Rule::Always`]). Only the choice
//! of a level that rises is changed: the speed itself is shared with the title's other rules and stays untouched.
//!
//! It takes memory of the card, so the menu offers it, and its file is followed, on a card of more than 8 GB alone
//! ([`leonida_hle::settings::sharp_at_speed`]). There F1 changes it in play: the title's limit goes through [`choose`]
//! from the start, which with the option off is that limit, comparison for comparison. On another card, and where F1
//! cannot change it, nothing of the title is changed with the option off.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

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

/// Where the title keeps its motion.
static MOTION: OnceLock<usize> = OnceLock::new();
/// The option's value as it is now ([`Rule::of`]).
static RULE: AtomicU32 = AtomicU32::new(0);

/// F1 has the option at `value` now: the next texture that rises goes by it.
fn changed(value: Option<f64>) {
    let value = value.unwrap_or(0.0) as u32;
    if Rule::of(value) == Rule::Auto {
        oldest::observe();
    }
    RULE.store(value, Relaxed);
}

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
    let Some(&state) = MOTION.get() else {
        return u32::from(wanted);
    };
    let rule = Rule::of(RULE.load(Relaxed));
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
    // (The title's own limit asks for neither.)
    let auto = rule == Rule::Auto;
    let (room, age_us) = (auto && leonida_hle::cardmem::has_room(), if auto { oldest::us() } else { 0 });
    u32::from(rule.limit(wanted, current, large, side, room, age_us))
}

/// Replaces the title's limit in the image at `base` where the option asks for it, or F1 may in play. Call before the
/// title runs, after the settings are loaded.
pub fn install(blake3_hex: &str, base: usize) {
    let value = leonida_hle::settings::sharp_at_speed();
    let (rule, changes) = (Rule::of(value), leonida_hle::settings::sharp_at_speed_changes());
    if rule == Rule::Off && !changes {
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
    let _ = MOTION.set(base + motion);
    changed(Some(f64::from(value)));
    // SAFETY: the table is for this exact image (its hash), mapped at `base`, its entry compared by the call; the
    // replacement has the function's signature (two bytes and an object, a level in eax, for one caller passes the
    // whole register on) and no title code runs yet.
    match unsafe { leonida_loader::replace(base + f.rva, &f.entry, choose as *const () as usize) } {
        Ok(()) => {
            if changes {
                leonida_hle::settings::taken_by(leonida_game::settings::Target::SharpAtSpeed, changed);
            }
            tracing::info!(
                ?rule,
                follows_f1 = changes,
                "hook: textures taken up at speed (sharp_at_speed, title+{:#x})",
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

    /// Off, the function in the title's place answers as the title's own does, which it stands for on a large card from
    /// the start: every level against every other, at speed and not, for each kind of thing. And F1's change is the next
    /// answer's.
    #[test]
    fn off_is_the_titles_limit_and_a_change_is_the_next_answer() {
        // (The motion's 0x34 bytes: a speed at +0x10, "drives" at +0x1d, a direction at +0x20, a threshold at +0x30.)
        static STATE: [AtomicU32; 13] = [const { AtomicU32::new(0) }; 13];
        assert!(MOTION.set(STATE.as_ptr() as usize).is_ok());
        let put = |at: usize, value: u32| STATE[at / 4].store(value, Relaxed);
        put(0x30, 28f32.to_bits());
        let thing = |size: f32| {
            let mut words = [0u32; 0x34];
            words[0xc8 / 4] = size.to_bits();
            words
        };
        let (large, small, odd) = (thing(7.0), thing(6.99), thing(f32::NAN));
        let title = |wanted: u8, current: u8, drives: bool, speed: f32, side: bool, size: Option<f32>| -> u8 {
            // The title's own, as its instructions go.
            if wanted <= current || !drives || speed.is_nan() || speed < 28.0 {
                return wanted;
            }
            match size {
                None => 0,
                Some(size) if 7.0 > size => 0,
                Some(_) if side => 1,
                Some(_) => wanted.min(2),
            }
        };
        changed(None);
        for (drives, speed, side) in [(false, 40.0, false), (true, 27.9, true), (true, 28.0, false), (true, 40.0, true), (true, f32::NAN, true)] {
            put(0x10, f32::to_bits(speed));
            put(0x1c, u32::from(drives) << 8);
            put(0x20, u32::from(side));
            for (object, size) in [(0, None), (large.as_ptr() as usize, Some(7.0)), (small.as_ptr() as usize, Some(6.99)), (odd.as_ptr() as usize, Some(f32::NAN))] {
                for (wanted, current) in (0..=3).flat_map(|w| (0..=3).map(move |c| (w, c))) {
                    let own = title(wanted, current, drives, speed, side, size);
                    assert_eq!(choose(wanted, current, object), u32::from(own), "{wanted} {current} {drives} {speed} {side} {size:?}");
                }
            }
        }
        // At speed, something small: the title's is 0, and what is asked for once F1 has "always".
        put(0x10, 40f32.to_bits());
        let small = small.as_ptr() as usize;
        assert_eq!(choose(3, 0, small), 0);
        changed(Some(2.0));
        assert_eq!(choose(3, 0, small), 3);
        changed(None);
        assert_eq!(choose(3, 0, small), 0);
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
