//! The title's texture upgrades a frame by the card's free memory (`LEONIDA_TEX_UPGRADES_BY_ROOM`).
//!
//! The title makes five textures finer in a frame at the most, a number for the console: a card with memory to spare
//! stays on coarse ones for seconds behind a turn or a load. While there is room the cap goes up to 10, on a card of
//! 16 GB to 20, and back to the title's as soon as there is none ([`step`]). The player's own number, in F1 or in the
//! launcher, stands above it. Off in a benchmark, unless the variable asks for it ([`enabled`]).
//!
//! What a burst of them costs in one frame is bounded apart (`LEONIDA_MIPS_PACED`, `leonida_gpu` `mips/pace.rs`).
//!
//! The steps are after a GPL-3.0-or-later port (docs/credits.md).

use std::ffi::OsStr;
use std::sync::atomic::Ordering;
use std::sync::{Mutex, OnceLock};

const KEY: &str = "texture_upgrades_a_frame";
/// The card's memory (MiB) from which on the cap goes to 10, and to 20: cards of 12 and of 16 GB, which report a
/// little less than their name.
const SOME_CARD: u64 = 11 << 10;
const LARGE_CARD: u64 = 15 << 10;
/// The most of what may be used (%) that is in use for 10, and for 20; four points less to take a step again.
const SOME_USE: u64 = 80;
const LARGE_USE: u64 = 70;
const GAP: u64 = 4;

/// The cap behind `was`, for a card of `card` MiB with `used` bytes in use of the `target` it may use. 0: the title's.
fn step(was: u32, card: u64, room: Option<(u64, u64)>) -> u32 {
    let Some((used, target)) = room.filter(|&(_, target)| target != 0) else { return 0 };
    let under = |most: u64, now: u32| u128::from(used) * 100 < u128::from(target) * u128::from(if was >= now { most } else { most - GAP });
    if card >= LARGE_CARD && under(LARGE_USE, 20) {
        20
    } else if card >= SOME_CARD && under(SOME_USE, 10) {
        10
    } else {
        0
    }
}

fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let benchmark = std::env::var_os("LEONIDA_BENCHMARK_DLL").is_some();
        let on = enabled(benchmark, std::env::var_os("LEONIDA_TEX_UPGRADES_BY_ROOM").as_deref());
        if benchmark && !on {
            tracing::info!("settings: the texture upgrades a frame do not go by the card's free memory in this benchmark (LEONIDA_TEX_UPGRADES_BY_ROOM)");
        }
        on
    })
}

/// What the variable's `value` comes to. A benchmark's passes are to run with one number: there, unset or empty is off.
/// A value reads as anywhere else: an off word is off, an on word is on, and so is an unknown one, with a warning.
fn enabled(benchmark: bool, value: Option<&OsStr>) -> bool {
    (!benchmark && value.is_none_or(|v| v.to_string_lossy().trim().is_empty())) || leonida_core::switch::value_on("LEONIDA_TEX_UPGRADES_BY_ROOM", value)
}

/// Every frame, where changes are given to the title ([`super::asking`]): the cap that goes with the card's memory, as
/// the option's own default ([`super::Opt`]'s `auto`), queued when it has moved.
pub(super) fn keep_up() {
    if !on() {
        return;
    }
    static LAST: Mutex<u32> = Mutex::new(0);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let room = leonida_gpu::cardmem::use_and_target();
    // (Not known just now: another thread looks.)
    if room.is_none() {
        return;
    }
    let next = step(*last, super::recommend::hardware().vram_mb, room);
    if next == *last {
        return;
    }
    let mut guard = super::state();
    let Some(o) = guard.as_mut().and_then(|s| s.opts.iter_mut().find(|o| o.def.key == KEY)) else { return };
    // Before the title's first apply its own number is not known.
    let Some(title) = o.title else { return };
    *last = next;
    if !give(o, next, title) {
        return;
    }
    super::QUEUED.store(true, Ordering::Release);
    let (used, target) = room.unwrap_or_default();
    tracing::info!(
        upgrades_a_frame = if f64::from(next) > title { f64::from(next) } else { title },
        used_mib = used >> 20,
        target_mib = target >> 20,
        "settings: the title's texture upgrades a frame go by the card's free memory (LEONIDA_TEX_UPGRADES_BY_ROOM)"
    );
}

/// The option's default from here on, and whether the title is to be told. Never less than the title's own, and that
/// one written out once a step was in force: what its blocks carry is then no longer read as its own.
fn give(o: &mut super::Opt, step: u32, title: f64) -> bool {
    let auto = Some(title.max(f64::from(step)));
    if o.auto == auto || o.auto.is_none() && auto == Some(title) {
        return false;
    }
    o.auto = auto;
    if o.env.is_some() || o.running.is_some() || o.preset.is_some() {
        return false;
    }
    o.queued.get_or_insert(None);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1 << 30;

    #[test]
    fn the_cap_goes_up_with_room_and_back_at_once() {
        let at = |was, card, percent: u64| step(was, card, Some((percent * GIB / 10, 10 * GIB)));
        // 8 GB: the title's, however empty.
        assert_eq!(at(0, 8188, 10), 0);
        // 12 GB, which reports 11.99: 10 below 76 %, held up to 80.
        assert_eq!([75, 77].map(|p| at(0, 12282, p)), [10, 0]);
        assert_eq!([79, 80].map(|p| at(10, 12282, p)), [10, 0]);
        // 16 GB: 20 below 66 %, held up to 70, then 10.
        assert_eq!([65, 67].map(|p| at(0, 16376, p)), [20, 10]);
        assert_eq!([69, 71, 85].map(|p| at(20, 16376, p)), [20, 10, 0]);
        assert_eq!(step(20, 16376, None), 0);
        assert_eq!(step(20, 16376, Some((0, 0))), 0);
    }

    #[test]
    fn off_in_a_benchmark_unless_asked_for() {
        let values = [None, Some(""), Some("1"), Some("0")];
        let at = |benchmark| values.map(|v| enabled(benchmark, v.map(OsStr::new)));
        assert_eq!(at(false), [true, true, true, false]);
        assert_eq!(at(true), [false, false, true, false]);
    }

    #[test]
    fn the_players_number_and_the_titles_own_stand() {
        let def = leonida_game::settings::SETTINGS.iter().find(|s| s.key == KEY).expect("the option");
        let opt = || super::super::Opt {
            def,
            wanted: None,
            running: None,
            queued: None,
            title: Some(5.0),
            env: None,
            auto: None,
            preset: None,
            own: None,
        };
        let mut o = opt();
        assert!(!give(&mut o, 0, 5.0), "nothing was in force");
        assert!(give(&mut o, 20, 5.0));
        assert_eq!((o.written(), o.queued), (Some(20.0), Some(None)));
        assert!(!give(&mut o, 20, 5.0));
        // Back: the title's own number is written, not left for what is in its block.
        o.queued = None;
        assert!(give(&mut o, 0, 5.0));
        assert_eq!((o.written(), o.queued), (Some(5.0), Some(None)));
        // A choice of the player's.
        let ten = def.choices.iter().position(|c| c.value == 10.0);
        let mut o = super::super::Opt { running: ten, wanted: ten, ..opt() };
        assert!(!give(&mut o, 20, 5.0));
        assert_eq!((o.written(), o.queued), (Some(10.0), None));
        // One chosen a moment ago and not given yet stays.
        let mut o = super::super::Opt { wanted: ten, queued: Some(ten), ..opt() };
        assert!(give(&mut o, 20, 5.0));
        assert_eq!(o.queued, Some(ten));
    }
}
