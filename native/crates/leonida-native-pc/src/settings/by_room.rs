//! The engine's texture upgrades a frame by the card's free memory (`LEONIDA_TEX_UPGRADES_BY_ROOM=0`: always the engine's own number).
//!
//! The engine makes five textures finer in a frame at the most, a number for the console: a card with memory to spare stays on coarse ones for seconds
//! behind a turn or a load. While there is room the number goes up to 8 on a card of 8 GB, to 10 on one of 12 and to 20 on one of 16, and back to the
//! engine's own as soon as there is none ([`step`]). What the player chose stands above it.
//!
//! How many bytes of them go to the card in one frame is bounded apart (`FINER_A_FRAME` in `render/files_card.rs`).
//!
//! The steps and their limits are those of a GPL-3.0-or-later port. (The usual engine has a rule of the same name with others: none for a card of 8 GB,
//! `crates/leonida-hle/src/settings/by_room.rs`.)

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering::*};

pub(super) const KEY: &str = "texture_upgrades_a_frame";
/// The card's own memory from which on there is a step: cards of 8, 12 and 16 GB, which report a little less than their name.
const SMALL_CARD: u64 = 7 << 30;
const SOME_CARD: u64 = 11 << 30;
const LARGE_CARD: u64 = 15 << 30;
/// The numbers, and how much (%) may be in use for each: of what Windows gives for the first, of that without its reserve ([`target`]) for the others.
const SMALL: u32 = 8;
const SMALL_USE: u64 = 75;
const SOME: u32 = 10;
const SOME_USE: u64 = 86;
const LARGE: u32 = 20;
const LARGE_USE: u64 = 78;
/// So many points less are in use before a step is taken again.
const GAP: u64 = 4;
/// What Windows gives counts as little up to here, however much of it is free: only a card of 8 GB has a step then.
const LITTLE: u64 = 10 << 30;

/// The step in force; 0: the engine's own number.
static STEP: AtomicU32 = AtomicU32::new(0);

/// What the card says of its memory, in bytes.
#[derive(Clone, Copy, Debug)]
struct Memory {
    /// Of its own.
    card: u64,
    used: u64,
    /// What Windows gives, or the player allows; 0: nobody says.
    room: u64,
    /// Little of it is left ([`crate::render::card_memory_short`]).
    short: bool,
}

impl Memory {
    fn now() -> Memory {
        let [used, room] = crate::render::card_memory_used().unwrap_or_default();
        Memory { card: crate::render::card_memory_apart(), used, room, short: crate::render::card_memory_short() }
    }

    /// Less is free than the textures should leave to everybody else: 1.5 GiB, and 1 GiB where Windows gives more than [`LITTLE`]. (With 8 GiB and less
    /// that would be always: there it goes by `short` alone.)
    fn tight(self) -> bool {
        let leave = if self.room <= LITTLE { 1536 << 20 } else { 1 << 30 };
        self.short || self.room > 8 << 30 && self.room.saturating_sub(self.used) < leave
    }
}

/// What may be used of the `room` Windows gives.
fn target(room: u64) -> u64 {
    room.saturating_sub((room / 32).max(160 << 20))
}

/// The step behind `was`: down at once, up again only past [`GAP`].
fn step(was: u32, m: Memory) -> u32 {
    let target = target(m.room);
    if m.card < SMALL_CARD || target == 0 || m.tight() {
        return 0;
    }
    let under = |of: u64, most: u64, number: u32| m.used * 100 < of * if was >= number { most } else { most - GAP };
    if m.card < SOME_CARD {
        return if under(m.room, SMALL_USE, SMALL) { SMALL } else { 0 };
    }
    if m.room <= LITTLE {
        return 0;
    }
    if m.card >= LARGE_CARD && under(target, LARGE_USE, LARGE) {
        LARGE
    } else if under(target, SOME_USE, SOME) {
        SOME
    } else {
        0
    }
}

fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::render::stays_on("LEONIDA_TEX_UPGRADES_BY_ROOM"))
}

/// The number in the place of the engine's `own` with this step; none: its own stays.
fn raised(key: &str, own: f64, step: u32) -> Option<f64> {
    (key == KEY && own < f64::from(step)).then_some(f64::from(step))
}

/// The same with the step in force.
pub(super) fn number(key: &str, own: f64) -> Option<f64> {
    raised(key, own, STEP.load(Relaxed))
}

/// Whether the engine has to hear of a step from `was` to `now`: not where the player chose a number, nor where its own is as high as both. (Before its
/// first settings nothing is known of its own: those get the number as they come.)
fn told(o: &super::Opt, was: u32, now: u32) -> bool {
    o.value().is_none() && o.own.is_some_and(|own| raised(o.def.key, own, was) != raised(o.def.key, own, now))
}

/// Every frame, before changes are given to the engine: the step that goes with the card's memory, queued as a change of the player's is.
pub(super) fn keep_up() {
    if !on() {
        return;
    }
    let (was, m) = (STEP.load(Relaxed), Memory::now());
    let now = step(was, m);
    if now == was {
        return;
    }
    {
        let mut guard = super::state();
        let Some(s) = guard.as_mut() else { return };
        STEP.store(now, Relaxed);
        if !s.opts.iter().any(|o| o.def.key == KEY && told(o, was, now)) {
            return;
        }
        s.changed.push(KEY);
        super::CHANGED.store(true, Release);
    }
    tracing::info!(
        "settings: {KEY} goes by the card's free memory: {}, with {} of {} MiB in use{} (LEONIDA_TEX_UPGRADES_BY_ROOM=0: always the engine's own)",
        if now == 0 { "the engine's own".to_owned() } else { now.to_string() },
        m.used >> 20,
        m.room >> 20,
        if m.tight() { ", which is short" } else { "" }
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1 << 30;

    /// A card of so many GB, which reports a little less; Windows gives one GiB less than its name.
    fn card(gb: u64) -> Memory {
        Memory { card: gb * GIB - (256 << 20), used: 0, room: (gb - 1) * GIB, short: false }
    }

    /// The steps a card goes through with so much (%) of `of` in use, from the engine's own number on.
    fn steps(card: Memory, of: u64, percent: &[u64]) -> Vec<u32> {
        let mut now = 0;
        let one = |p: &u64| {
            now = step(now, Memory { used: (of * p).div_ceil(100), ..card });
            now
        };
        percent.iter().map(one).collect()
    }

    #[test]
    fn a_card_of_8_gb_has_8_below_three_quarters() {
        let m = card(8);
        assert_eq!(steps(m, m.room, &[0, 74, 75, 74, 71, 70, 74, 90]), [8, 8, 0, 0, 0, 8, 8, 0]);
        assert_eq!(steps(card(6), card(6).room, &[0, 10]), [0, 0]);
    }

    /// What a laptop of 8 GB had in use, of how much, in MiB: at its limit it is not told again and again.
    #[test]
    fn a_card_that_hovers_at_its_limit_stays_where_it_is() {
        let mut now = 0;
        let seen = [(1931, 7188), (5391, 7188), (5376, 7188), (5391, 7188), (4490, 7188), (5745, 7142), (5308, 7188), (6197, 7142)];
        let went = seen.map(|(used, room)| {
            now = step(now, Memory { used: used << 20, room: room << 20, ..card(8) });
            now
        });
        assert_eq!(went, [8, 0, 0, 0, 8, 0, 0, 0]);
    }

    #[test]
    fn larger_cards_have_10_and_20_and_go_back_at_once() {
        let (m, l) = (card(12), card(16));
        assert_eq!(steps(m, target(m.room), &[0, 80, 85, 86, 82, 81]), [10, 10, 10, 0, 0, 10]);
        assert_eq!(steps(l, target(l.room), &[70, 77, 78, 85, 86, 82, 81, 74, 73, 90]), [20, 20, 10, 10, 0, 0, 10, 10, 20, 0]);
        let of = |card: u64| step(0, Memory { card, ..l });
        assert_eq!([7, 11, 15].map(|gib| [of(gib * GIB - 1), of(gib * GIB)]), [[0, 8], [8, 10], [10, 20]]);
    }

    #[test]
    fn short_or_unknown_memory_gives_the_engine_its_own_back() {
        for (gb, was) in [(8, 8), (12, 10), (16, 20)] {
            let m = card(gb);
            assert_eq!(step(was, m), was);
            assert_eq!(step(was, Memory { short: true, ..m }), 0);
            assert_eq!(step(was, Memory { room: 0, ..m }), 0);
            // Others took the card: more is in use than Windows gives.
            assert_eq!(step(was, Memory { used: m.room + 1, ..m }), 0);
        }
        // Little of a large card is ours: it has no step, and is no card of 8 GB.
        assert_eq!([step(10, Memory { room: 8 * GIB, ..card(12) }), step(20, Memory { room: 10 * GIB, ..card(16) })], [0, 0]);
        // 1.4 GiB free of 9.
        assert!(Memory { used: 9 * GIB - (1434 << 20), room: 9 * GIB, ..card(8) }.tight());
        assert_eq!([target(11 * GIB), target(4 * GIB), target(0)], [11 * GIB - (352 << 20), 4 * GIB - (160 << 20), 0]);
    }

    #[test]
    fn only_a_lower_number_of_the_engines_is_raised() {
        assert_eq!([0, 8, 10, 20].map(|step| raised(KEY, 5.0, step)), [None, Some(8.0), Some(10.0), Some(20.0)]);
        assert_eq!([(10.0, 10), (40.0, 20)].map(|(own, step)| raised(KEY, own, step)), [None; 2]);
        assert_eq!(raised("grass_lod", 1.0, 20), None);
    }

    #[test]
    fn the_players_number_stands_and_the_engine_hears_only_of_what_changes() {
        let def = super::super::SETTINGS.iter().find(|s| s.key == KEY).expect("the option");
        let opt = |pick: Option<f64>, env, own| super::super::Opt {
            def,
            pick: pick.map(|v| def.choices.iter().position(|c| c.value == v).expect("a choice")),
            env,
            own,
        };
        let free = opt(None, None, Some(5.0));
        assert!(told(&free, 0, 20) && told(&free, 20, 10) && told(&free, 10, 0));
        for v in [1.0, 5.0, 10.0, 40.0] {
            assert!(!told(&opt(Some(v), None, Some(5.0)), 0, 20) && !told(&opt(None, Some(v), Some(5.0)), 20, 0), "{v}");
        }
        assert!(!told(&opt(None, None, Some(40.0)), 0, 20) && !told(&opt(None, None, None), 0, 20));
    }
}
