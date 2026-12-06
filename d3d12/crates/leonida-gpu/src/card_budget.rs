// Portions copied from larp (https://github.com/gamingwithhomie/larp), commit 459db13, GPL-3.0-or-later, by its contributors; modified 2026-12-06 for Mandy.

//! The card's memory as one budget (`LEONIDA_CARD_BUDGET=1`, off by default).
//!
//! What a store's trim does elsewhere, [`keep`] does here through the host copies' sweep, adapted to this layer.
//!
//! The system does not refuse what goes past the card's budget: it moves the excess to the PC's memory,
//! the card reads it from there, and frames take seconds until the device is removed. Mandy's bounds
//! on this are several (88 / 85 / 95 percent in `host::vram_keep`, 90 percent in `resource::room`, 85
//! percent in `pool::room`). With the switch on, they answer to one **target**: the budget less a
//! sixteenth of it (at least [`MARGIN_LEAST`]).
//!
//! **Classes**, in the order they are given up ([`Class`]):
//! - a cache: host copies idle for a moment and the free space of the texture blocks; let go first
//!   (`resource::let_go_idle` goes by [`keep`]);
//! - placeable: card copies of title buffers, which can stay in the PC's memory instead;
//! - the title's demand: textures it streams; not touched, the title bounds it (new host copies are
//!   refused by `resource::room` past the target);
//! - required: everything else, never refused.
//!
//! **Who wins.** `LEONIDA_TEXTURE_BUDGET_MB` and `LEONIDA_HOST_COPY_CAP_MB` are explicit limits of the
//! person running the game and stay in force: each is checked first and the tighter rule wins
//! (`resource::tighter_keep`; a cap met in `room` refuses whatever the target says). The target only
//! replaces the scattered percentages (88 / 85 / 95, 90, 85); `LEONIDA_TEXTURE_ROOM_PERCENT` and the
//! 4 GiB without a budget are ignored while it is on. `LEONIDA_VRAM_MARGIN_MB` still comes off the
//! budget first (it is part of what `Host::video_memory` reports), and `LEONIDA_CARD_BUDGET_MB=<n>` may
//! name a lower budget still, for a card others share or to try a small card on a large one.
//!
//! **The target is wider than what it replaces**: 15/16 of the budget, 93.75 percent, where the host copies' keep rule
//! held at 88 percent, the block pools at 85 and the room for new copies at 90. A card that held steady under the
//! old figures sits closer to its budget with the switch on; the card's own spares and the sweep (`Class::Cache`)
//! are given up first as it nears the target, and the line says how often the use was over it.
//!
//! What was given up is counted and said once in a while ([`line`]), whatever the memory line.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// The least margin between the budget and the target.
pub(crate) const MARGIN_LEAST: u64 = 256 << 20;
/// The bounds of [`reserve`].
pub(crate) const RESERVE_LEAST: u64 = 256 << 20;
pub(crate) const RESERVE_MOST: u64 = 1 << 30;

/// How long (ms) a host copy must be idle to go while the use is over the target, and the shortest
/// that protects a copy a draw used a moment ago (as `host::vram_keep`'s).
pub(crate) const IDLE_OVER_MS: u64 = 1_500;
/// How long a copy is kept while the use is under the target.
pub(crate) const KEPT_MS: u64 = 600_000;

/// `LEONIDA_CARD_BUDGET=1`: one target for the card's memory instead of the scattered percentages (module
/// comment). Off unless set and not `0`; read once.
pub(crate) fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LEONIDA_CARD_BUDGET").is_some_and(|v| v != "0"))
}

/// A lower budget the person asked for, in bytes (`LEONIDA_CARD_BUDGET_MB`), if any.
fn asked() -> Option<u64> {
    static ASKED: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *ASKED.get_or_init(|| {
        let mb = std::env::var("LEONIDA_CARD_BUDGET_MB").ok()?.trim().parse::<u64>().ok().filter(|&m| m > 0)?;
        mb.checked_mul(1 << 20)
    })
}

/// The budget the layer goes by: the system's (as planned, `Host::video_memory`), or the lower one asked for.
pub(crate) fn budget(system: u64) -> u64 {
    asked().map_or(system, |a| system.min(a))
}

/// What the layer aims to stay under: the budget less a sixteenth of it, at least [`MARGIN_LEAST`].
pub(crate) fn target(budget: u64) -> u64 {
    budget.saturating_sub((budget / 16).max(MARGIN_LEAST))
}

/// The free space kept while the use is near the target: a sixteenth of the budget, between
/// [`RESERVE_LEAST`] and [`RESERVE_MOST`].
pub(crate) fn reserve(budget: u64) -> u64 {
    (budget / 16).clamp(RESERVE_LEAST, RESERVE_MOST)
}

/// The keep rule of the host copies of textures (as `host::vram_keep`: the idle time, and how many bytes
/// go at most, the longest idle first): nothing but ten minutes' idle while the use is under the target;
/// over it, copies idle for [`IDLE_OVER_MS`] go, enough to come down to the target less the [`reserve`].
pub(crate) fn keep(budget: u64, used: u64) -> (u64, u64) {
    if budget == 0 {
        return (IDLE_OVER_MS, u64::MAX);
    }
    let t = target(budget);
    if used < t {
        (KEPT_MS, u64::MAX)
    } else {
        (IDLE_OVER_MS, used - t.saturating_sub(reserve(budget)))
    }
}

/// Whether more host copies of textures may be made: the use (what the caller counts as used) is under
/// the target.
pub(crate) fn room(budget: u64, used: u64) -> bool {
    used < target(budget)
}

/// Whether the texture blocks may grow by `bytes` on speculation (blocks made ahead): the use with them
/// stays at or under the target. A block a texture waits for is never refused here.
pub(crate) fn may_grow(budget: u64, used: u64, bytes: u64) -> bool {
    used.saturating_add(bytes) <= target(budget)
}

/// How many empty texture blocks stay: many while the use is under the target, else few.
pub(crate) fn spares_kept(budget: u64, used: u64) -> bool {
    u128::from(used) < u128::from(target(budget))
}

/// What may be done with a pool's memory when the use nears the target, in the order it is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Class {
    Cache = 0,
    Placeable,
    TitleDemand,
    Required,
}

/// Every class, in [`Class`]'s order, with its name in the line.
pub(crate) const CLASSES: [(Class, &str); 4] = [
    (Class::Cache, "cache"),
    (Class::Placeable, "placeable"),
    (Class::TitleDemand, "the title's streaming"),
    (Class::Required, "required"),
];

/// The classes' bytes from the named parts: what the rest of `used` is, is required.
pub(crate) fn by_class(used: u64, cache: u64, placeable: u64, demand: u64) -> [u64; 4] {
    let named = cache.saturating_add(placeable).saturating_add(demand);
    [cache, placeable, demand, used.saturating_sub(named)]
}

// What was given up since the last line.
pub(crate) const LOOKS: usize = 0;
pub(crate) const LOOKS_OVER: usize = 1;
/// Host copies let go for the target (counted by the sweep), their bytes.
pub(crate) const LET_GO: usize = 2;
pub(crate) const LET_GO_BYTES: usize = 3;
/// Host copies refused for the target.
pub(crate) const REFUSED: usize = 4;
/// Speculative texture blocks not made for the target.
pub(crate) const BLOCKS_REFUSED: usize = 5;
const COUNTS: usize = 6;

static COUNT: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

/// Counts `n` of `what`.
pub(crate) fn add(what: usize, n: u64) {
    COUNT[what].fetch_add(n, Relaxed);
}

/// The line: target, use, bytes by class, what was given up since the last line (counts reset).
pub(crate) fn line(budget: u64, used: u64, classes: [u64; 4]) -> String {
    let c: [u64; COUNTS] = std::array::from_fn(|i| COUNT[i].swap(0, Relaxed));
    let mb = |b: u64| b >> 20;
    let t = target(budget);
    let by = CLASSES.iter().map(|&(class, name)| format!("{name} {}", mb(classes[class as usize]))).collect::<Vec<_>>().join(", ");
    format!(
        "card budget: target {} MB of a budget of {} MB, the use {} it by {} MB; by class (MB): {by}; since the last line: \
         {} of {} looks over the target, {} host copies let go for it ({} MB), {} refused, {} speculative blocks not made",
        mb(t),
        mb(budget),
        if used > t { "over" } else { "under" },
        mb(used.abs_diff(t)),
        c[LOOKS_OVER],
        c[LOOKS],
        c[LET_GO],
        mb(c[LET_GO_BYTES]),
        c[REFUSED],
        c[BLOCKS_REFUSED],
    )
}

/// Looks at the system's figures `[budget, used, ..]` once in a while (about every 10 s) and says [`line`]
/// with the bytes of the named parts. Counts a look over the target. Called with the sweep.
#[cfg(windows)]
pub(crate) fn look(memory: Option<[u64; 4]>, used: u64, cache: u64, placeable: u64, demand: u64) {
    use std::sync::atomic::AtomicU64 as Last;
    static AT: Last = Last::new(0);
    let Some([system, ..]) = memory else { return };
    let budget = self::budget(system);
    // `used` has the texture blocks' free space (`cache`) taken off, for the target; the classes split the
    // use with it, or it would be taken off twice and "required" be short by it.
    let by_all = used.saturating_add(cache);
    add(LOOKS, 1);
    if used > target(budget) {
        add(LOOKS_OVER, 1);
    }
    let now = crate::host::now_ms();
    let before = AT.load(Relaxed);
    if now.saturating_sub(before) < 10_000 || AT.compare_exchange(before, now, Relaxed, Relaxed).is_err() {
        return;
    }
    tracing::info!("{}", line(budget, used, by_class(by_all, cache, placeable, demand)));
}

#[cfg(test)]
mod tests {
    use super::*;
    const GIB: u64 = 1 << 30;

    #[test]
    fn target_is_a_sixteenth_under_the_budget() {
        assert_eq!(target(16 * GIB), 15 * GIB);
        assert_eq!(target(8 * GIB), 8 * GIB - 512 * (1 << 20));
    }

    #[test]
    fn margin_has_a_floor() {
        // A sixteenth of 2 GiB is 128 MiB: the floor of 256 MiB holds.
        assert_eq!(target(2 * GIB), 2 * GIB - MARGIN_LEAST);
        assert_eq!(target(100), 0);
    }

    #[test]
    fn reserve_is_clamped() {
        assert_eq!(reserve(GIB), RESERVE_LEAST);
        assert_eq!(reserve(8 * GIB), 512 << 20);
        assert_eq!(reserve(64 * GIB), RESERVE_MOST);
    }

    #[test]
    fn keep_holds_under_the_target_and_trims_to_it_less_the_reserve() {
        let b = 8 * GIB;
        assert_eq!(keep(b, target(b) - 1), (KEPT_MS, u64::MAX));
        let (ms, most) = keep(b, target(b) + GIB);
        assert_eq!(ms, IDLE_OVER_MS);
        assert_eq!(most, GIB + reserve(b));
        assert_eq!(keep(0, 5).1, u64::MAX);
    }

    #[test]
    fn room_and_growth_stop_at_the_target() {
        let b = 8 * GIB;
        assert!(room(b, target(b) - 1));
        assert!(!room(b, target(b)));
        assert!(may_grow(b, target(b) - 64, 64));
        assert!(!may_grow(b, target(b) - 63, 64));
        assert!(!may_grow(b, u64::MAX, 64));
        assert!(spares_kept(b, 0));
        assert!(!spares_kept(b, b));
    }

    #[test]
    fn what_no_pool_names_is_required() {
        assert_eq!(by_class(10, 1, 2, 3), [1, 2, 3, 4]);
        assert_eq!(by_class(5, 4, 4, 4), [4, 4, 4, 0]);
    }

    #[test]
    fn the_line_names_every_class() {
        let l = line(8 * GIB, 9 * GIB, [1 << 20, 2 << 20, 3 << 20, 4 << 20]);
        for (_, name) in CLASSES {
            assert!(l.contains(name), "{l}");
        }
        assert!(l.contains("over"), "{l}");
    }
}
