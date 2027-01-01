//! The card's memory as one budget for the whole layer: what the system
//! allows, what the layer aims to stay under, and what each pool may be
//! asked to give up for it.
//!
//! The system accounts a budget of the card's own memory to the process and
//! does not refuse what goes past it: it moves the excess to the PC's
//! memory, the card then reads it from there, and frames take seconds until
//! the device is removed (two release runs on a card with a budget of
//! 7.1 GB, as a Series S: 11.8 and 13.6 GB in use at the removal). Nothing
//! of the title's sizes itself by the host's card (its budgets are constants
//! by console), so the bound is the layer's to keep. `crate::hostmem` is
//! the account of what each pool holds; this module is what is done with it.
//!
//! **The figures.** The system's budget and use ([`figures`]) are asked once
//! a frame and held: every reader in a frame goes by the same figures, and
//! a copy made on a title thread costs no call into the system. The launch
//! may name a lower budget (`leonida run --card-budget`, [`ask`]): for a
//! card other programs share, and for a run on a large card that is to
//! behave as a small one. It does not bring the small card's margin below
//! with it: the margin goes by what the card is, and is not taken off
//! this budget, so such a run names a budget with the margin taken off.
//! That makes the planners match a small card's, not the rest: what goes
//! by the budget before the margin (the account's line over the budget,
//! how long copies of windows in the card's memory are kept, the alias
//! pool's sharing) then goes by that lower budget, where a real small card
//! goes by the system's. The title's automatic stream budget is the one of
//! a card of the size named ([`limit`], `crate::pager`).
//!
//! **A small card's margin.** On a card with under [`LARGE_CARD_MEMORY`]
//! of its own memory (8 GB cards and smaller, [`small_card`]), the budget
//! the layer plans with is the system's less [`margin`] (512 MB,
//! `LEONIDA_VRAM_MARGIN_MB`; [`planned`]), taken off each budget the system
//! gives, never under 2 GiB, on top of the target's own margin: more room
//! on the cards that run nearest their budget. The title's automatic
//! stream budget (`crate::pager`, [`Figures::unplanned`]), the account's
//! line over the budget ([`Figures::over_budget`]), how long copies of
//! windows in the card's memory are kept (`crate::shadow`,
//! [`Figures::before_margin`]), the alias pool's sharing ([`share_pool`]),
//! `Host::video_memory` and the panel keep the figures before it.
//!
//! **The target** is the budget less a margin ([`Figures::target`]): the
//! system's budget moves by hundreds of MB while a title runs, and what no
//! pool names (the runtime's and the driver's own) grows with it. The layer
//! aims to keep the use at or under the target.
//!
//! **The classes.** A pool is of one class ([`Class`]), which says what is
//! done with it when the use nears the target, in this order:
//! - a cache is dropped (the kept mip textures, `crate::mips` `Store::trim`;
//!   free space of the layer's heaps);
//! - what can be placed in the PC's memory instead is placed there
//!   ([`may_place`], asked when a copy is made);
//! - the title's own demand is left to the title, which bounds it by its
//!   stream budget: that budget stepped down while the world ran had the
//!   title retry refused loads tens of thousands of times a frame and shed
//!   slowly, so nothing here moves it (on a small card `crate::pager`'s
//!   elastic budget moves it between its automatic third and the title's
//!   own, never under its use); the player can ask for coarser
//!   streamed textures (the texture detail, [`ask_texture_drop`]), which the
//!   title then streams by its own level choice;
//! - the rest is required and is never refused.
//!
//! What was given up is counted in every build and said with the account's
//! line ([`line`]).

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use crate::hostmem::Pool;

/// What may be done with a pool's memory when the use nears the target
/// (module comment), in the order it is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Class {
    /// Held to save work, made again from what the title or the layer still
    /// has: dropped first.
    Cache = 0,
    /// On the card for speed, with a variant in the PC's memory.
    Placeable,
    /// What the title streams, bounded by its own stream budget.
    TitleDemand,
    /// What the title's frame cannot do without.
    Required,
}

/// Every class, in [`Class`]'s order, with its name in the line.
pub(crate) const CLASSES: [(Class, &str); 4] = [
    (Class::Cache, "cache"),
    (Class::Placeable, "placeable"),
    (Class::TitleDemand, "the title's streaming"),
    (Class::Required, "required"),
];

/// The class of `pool`'s memory on the card. The streamed textures are two
/// classes in one pool: the kept ones are a cache, counted apart by the
/// caller (`crate::mips::kept_bytes`).
pub(crate) fn class(pool: Pool) -> Class {
    match pool {
        Pool::Streamed | Pool::Geometry => Class::TitleDemand,
        Pool::Copies | Pool::Bind => Class::Placeable,
        Pool::Textures
        | Pool::FedHeap
        | Pool::RayTracing
        | Pool::FrameGen
        | Pool::Sharpen
        | Pool::Upload
        | Pool::ReadBack
        | Pool::Diagnostics
        | Pool::AliasPool => Class::Required,
    }
}

/// The budget asked for, of the whole card, in bytes; 0: the system's.
static ASKED: AtomicU64 = AtomicU64::new(0);
/// The one the launch asked for, whatever the menu says since: what is chosen once for the run goes by it.
static LAUNCHED: AtomicU64 = AtomicU64::new(0);

/// The launch names a budget of the card's memory (`leonida run
/// --card-budget`), in bytes: it takes the place of the system's (less a
/// small card's margin, [`planned`]) where it is lower. It is of the whole
/// card: what other programs hold there comes off it ([`whole`]). Call
/// before the title runs.
pub fn ask(budget: Option<u64>) {
    LAUNCHED.store(budget.unwrap_or(0), Relaxed);
    ASKED.store(budget.unwrap_or(0), Relaxed);
    if let Some(b) = budget {
        tracing::info!(
            "card memory: budget {} MB (--card-budget); the lower of it and the system's (less a small card's margin) \
             holds",
            b >> 20
        );
    }
}

/// What is the title's of the budget asked for, by the launch or by the menu since ([`change`]), in bytes; 0: none.
pub(crate) fn asked() -> u64 {
    whole::of(ASKED.load(Relaxed))
}

/// The budget asked for, by the launch or by the menu since ([`change`]), in bytes: as it was named, of the whole card,
/// and what of it is the title's ([`whole`]); 0 of both: none. The first says what size of card is to be behaved as, the
/// second how much there is.
pub(crate) fn limit() -> [u64; 2] {
    let limit = ASKED.load(Relaxed);
    [limit, whole::of(limit)]
}

/// The menu's budget of the card while the title runs, in bytes (none: the system's): the next frame's figures go by
/// it, and with them all that places memory or gives it back, and the streaming budget the card has by itself.
pub fn change(budget: Option<u64>) {
    ASKED.store(budget.unwrap_or(0), Relaxed);
    crate::pager::card_budget_changed();
}

/// Whether [`change`] is all there is to it in this run. On a card of 10 GB or more the budget of the start also
/// chooses how the title's pool of targets is laid out ([`share_pool`]), which is for good: a change waits there, but
/// where the launch's limit had it shared, which suits every other one.
pub fn change_follows() -> bool {
    tight_budget() || LAUNCHED.load(Relaxed) != 0 && share_pool()
}

/// The card's memory as the layer goes by it, in bytes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Figures {
    /// The budget: the system's less a small card's margin ([`planned`]),
    /// or the launch's where that is lower.
    pub(crate) budget: u64,
    /// The budget before a small card's margin: the system's, or the
    /// launch's where that is lower. What the margin is not to move goes by
    /// it, as it did before the margin: the title's automatic stream budget
    /// (`crate::pager`), the account's line over the budget
    /// ([`Self::over_budget`]), how long copies of windows in the card's
    /// memory are kept ([`Self::before_margin`], `crate::shadow`) and the
    /// alias pool's sharing ([`share_pool`]).
    pub(crate) unplanned: u64,
    /// The system's own budget.
    pub(crate) system: u64,
    /// What a small card's margin took off the system's budget (0: none).
    pub(crate) margin: u64,
    /// The card's own memory in use, by the system's count.
    pub(crate) used: u64,
}

impl Figures {
    /// These with the target brought down to `most`, where it is higher ([`aim`]):
    /// by the budget, which all that gives memory back goes by.
    fn aimed(self, most: u64) -> Figures {
        let budget = most.saturating_add((most / 15).max(MARGIN_LEAST));
        Figures { budget: self.budget.min(budget), ..self }
    }

    /// What the layer aims to stay under: the budget less a sixteenth of
    /// it, at least [`MARGIN_LEAST`].
    pub(crate) fn target(&self) -> u64 {
        self.budget.saturating_sub((self.budget / 16).max(MARGIN_LEAST))
    }

    /// The free space the streamed textures' heaps are held at while the
    /// use is near the target (`crate::mips` `Store::trim`): what the
    /// textures of the next frames take with no heap made. A sixteenth of
    /// the budget, between [`RESERVE_LEAST`] and [`RESERVE_MOST`].
    pub(crate) fn reserve(&self) -> u64 {
        (self.budget / 16).clamp(RESERVE_LEAST, RESERVE_MOST)
    }

    /// Whether the card's use is over its budget before a small card's
    /// margin ([`Self::unplanned`]: the system's, or the launch's where
    /// that is lower), as `crate::hostmem`'s line says it: that line shows
    /// the system's figures beside it, and a use over the planned budget
    /// but under the system's is not over the budget it shows.
    pub(crate) fn over_budget(&self) -> bool {
        self.used > self.unplanned
    }

    /// These figures with the budget before a small card's margin
    /// ([`Self::unplanned`]), for what the margin is not to move: their
    /// [`Self::target`] and [`Self::reserve`] are what they were without it.
    pub(crate) fn before_margin(&self) -> Figures {
        Figures {
            budget: self.unplanned,
            margin: 0,
            ..*self
        }
    }
}

/// The least margin between the budget and the target.
const MARGIN_LEAST: u64 = 256 << 20;
/// The bounds of [`Figures::reserve`].
const RESERVE_LEAST: u64 = 256 << 20;
const RESERVE_MOST: u64 = 1 << 30;

/// Cards with less dedicated memory than this are small ([`small_card`])
/// and planned under their budget by [`margin`]: 8 GB cards and smaller.
/// 9,000 MiB, the line between 8 GB cards and 10-12 GB ones in
/// `docs/recommended-settings.md` (drivers report a little under the
/// nominal size: a 10 GB card some 9.8 GiB). The card's own memory, not
/// the system's budget, which moves with other programs and as a title
/// runs: a 10 GB card started while other programs hold some of it is not
/// an 8 GB one, an 8 GB card whose first budget is 7.5 GiB or more is one,
/// and a card does not go in and out of the margin as its budget moves.
const LARGE_CARD_MEMORY: u64 = 9000 << 20;

/// The card memory taken off a small card's budget ([`small_card`]) before
/// the planners use it, in bytes: `LEONIDA_VRAM_MARGIN_MB` in MiB
/// ([`margin_mb`]), 512 when unset, empty or not a number, at most 2048;
/// `0`, `off`, `false` or `no` turns it off. Larger cards keep the
/// system's budget. On by default, as the players it is for set no
/// variable.
///
/// The planners here (the target, the copies placed in the card's memory,
/// the streamed textures' heaps, the unused mips kept) weigh the process's
/// whole use, the upscaler's and the swap chain's included, against the
/// budget, and the target already keeps a sixteenth of it (at least
/// 256 MB) free. The margin adds room on the cards that run nearest their
/// budget, which the system can lower as a title runs (from 11,242 MB to
/// some 10,300 MB with the first world frame in seven runs on a large
/// card, `Host::video_memory`; not measured on an 8 GB card): what is made
/// after a planner's look and such drops then have room under it.
/// What it costs there: more of the title's buffers kept in the PC's
/// memory, unused mips let go sooner, heaps made past the target sooner.
/// Not measured on this base.
///
/// After Darner (TrustNo1/Darner, GPL-3.0-or-later,
/// `crates/darner-gpu/src/host.rs`, `small_card_headroom` and
/// `planned_budget`, itself from a community patch), as Mandy had it.
/// Darner's planners counted only what they made: an RTX 4050 Laptop 6 GB
/// sat over its budget for the rest of a run with 419-436 MB they did not
/// count, and frames fell to about 12 a second; with 512 MB off, 10-18
/// instead of 3-13 fps (their numbers, one card). Those do not carry over.
fn margin() -> u64 {
    static BYTES: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *BYTES.get_or_init(|| margin_bytes(std::env::var("LEONIDA_VRAM_MARGIN_MB").ok().as_deref()))
}

/// [`margin`] in bytes for the variable's text `given`: [`margin_mb`] MiB.
fn margin_bytes(given: Option<&str>) -> u64 {
    margin_mb(given) << 20
}

/// [`margin`]'s value in MiB for the variable's text `given`, trimmed: 0
/// for `0`, `off`, `false` or `no` (any case); a number of MiB, at most
/// 2048 (so `1` is a 1 MiB margin, not "on"); 512 when unset, empty or not
/// a number. Not `leonida_core::switch`'s reading, where an empty value is
/// off and `1` on: this variable is a number with a default.
fn margin_mb(given: Option<&str>) -> u64 {
    let Some(v) = given.map(str::trim) else {
        return 512;
    };
    let off = ["off", "false", "no"];
    if off.iter().any(|w| v.eq_ignore_ascii_case(w)) {
        return 0;
    }
    v.parse::<u64>().unwrap_or(512).min(2048)
}

/// Whether a card with `physical` bytes of dedicated memory is small: under
/// [`LARGE_CARD_MEMORY`]. Not known (0): not small, no margin.
fn small_card(physical: u64) -> bool {
    physical != 0 && physical < LARGE_CARD_MEMORY
}

/// The lower of a card's own memory and the budget the launch asked for (0: none), in bytes: a card held to 8 GB is a
/// card of 8 GB to what is cut into small pieces for those.
fn held_to(physical: u64, launched: u64) -> u64 {
    if launched == 0 { physical } else { physical.min(launched) }
}

/// Whether the host's card is small ([`small_card`]), by itself or by the launch's budget, asked of it once; false
/// while there is no host.
pub(crate) fn small_host_card() -> bool {
    static SMALL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if let Some(&small) = SMALL.get() {
        return small;
    }
    let Some(host) = crate::host::host_if_initialized() else { return false };
    *SMALL.get_or_init(|| small_card(held_to(host.adapter_memory(), LAUNCHED.load(Relaxed))))
}

/// Whether the card's budget is under [`SHARE_UNDER`] (8 GB cards), by the
/// first figures there are and then for the run.
pub(crate) fn tight_budget() -> bool {
    static TIGHT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    match TIGHT.get() {
        Some(&tight) => tight,
        None => figures().is_some_and(|f| *TIGHT.get_or_init(|| f.unplanned < SHARE_UNDER)),
    }
}

/// The budget planned with for a system budget of `system` bytes, on a card
/// found `small` ([`small_card`]), with a margin of `margin` bytes: `system`
/// less `margin`, never under 2 GiB nor over `system`; on other cards (or
/// with no budget known, or no margin) `system`. Asked at every look with
/// the system's budget then, so the planned budget follows it by the same
/// steps.
fn planned(system: u64, small: bool, margin: u64) -> u64 {
    if !small || system == 0 || margin == 0 {
        return system;
    }
    system.saturating_sub(margin).max(2048 << 20).min(system)
}

/// Whether this card is small ([`small_card`]), for a system budget of
/// `system` bytes and the card's dedicated memory as `physical` gives it.
/// Said once in the log.
fn small(system: u64, physical: impl FnOnce() -> u64) -> bool {
    static SMALL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    small_at(&SMALL, system, physical, margin())
}

/// [`small`] with its answer kept in `decided`: decided once, by the card's
/// own memory, which does not move in a run, at the first budget the
/// system gives (0 decides nothing), which the log's line says with it.
/// The margin is then taken off every budget the system gives ([`planned`]).
fn small_at(
    decided: &std::sync::OnceLock<bool>,
    system: u64,
    physical: impl FnOnce() -> u64,
    margin: u64,
) -> bool {
    if system == 0 {
        return false;
    }
    *decided.get_or_init(|| {
        let physical = physical();
        let small = small_card(physical);
        tracing::info!("{}", margin_said(system, physical, small, margin));
        small
    })
}

/// The log's line for [`small`]'s answer: the margin taken off a system
/// budget of `system` bytes on a card with `physical` bytes of its own
/// (0: not known) found `small`, or why none is.
fn margin_said(system: u64, physical: u64, small: bool, margin: u64) -> String {
    let budget = planned(system, small, margin);
    let mb = |b: u64| b >> 20;
    if !small && physical == 0 {
        format!(
            "card memory margin: none, the card's own memory is not known (the system's budget is {} MB)",
            mb(system)
        )
    } else if !small {
        format!(
            "card memory margin: none, not a small card (the system's budget is {} MB, the card's own memory \
             {} MB; LEONIDA_VRAM_MARGIN_MB is for cards with under {} MB of their own)",
            mb(system),
            mb(physical),
            mb(LARGE_CARD_MEMORY)
        )
    } else if margin == 0 {
        format!(
            "card memory margin: none, turned off (LEONIDA_VRAM_MARGIN_MB); the layer plans with the system's \
             budget of {} MB",
            mb(system)
        )
    } else if budget == system {
        format!(
            "card memory margin: none, the system's budget of {} MB is at or under the 2048 MB the margin keeps",
            mb(system)
        )
    } else {
        format!(
            "card memory margin: {} MB taken from the system's budget of {} MB, the layer plans with {} MB unless \
             --card-budget is lower (LEONIDA_VRAM_MARGIN_MB, 512 by default on a small card, 0 turns it off)",
            mb(system - budget),
            mb(system),
            mb(budget)
        )
    }
}

/// The use of the card the layer is asked to come down to, in bytes; `u64::MAX`: none
/// asked.
static AIM: AtomicU64 = AtomicU64::new(u64::MAX);

/// Asks the layer to come down to `most` bytes of the card, where it aims for more, so
/// that something larger finds room (`crate::roomfirst::ask`); `None`: its own aim
/// again. From the next frame's figures on.
pub(crate) fn aim(most: Option<u64>) {
    AIM.store(most.unwrap_or(u64::MAX), Relaxed);
}

/// Whether [`aim`] asks for room now.
pub(crate) fn aims_lower() -> bool {
    AIM.load(Relaxed) != u64::MAX
}

/// The figures for the system's `system` budget and `used` bytes, with the
/// launch's `asked` budget (0: none), on a card found `small` with a margin
/// of `margin` bytes: the planned budget ([`planned`]), or the launch's
/// where that is lower.
fn figures_of(system: u64, used: u64, asked: u64, small: bool, margin: u64) -> Figures {
    let budget = planned(system, small, margin);
    let lower = |b: u64| if asked == 0 { b } else { b.min(asked) };
    Figures {
        budget: lower(budget),
        unplanned: lower(system),
        system,
        margin: system - budget,
        used,
    }
}

/// How long figures are held when no frame begins (a load).
const HELD: Duration = Duration::from_millis(50);

/// The last look at the system: the frame and the time of it, what it
/// gave, and the bytes of the streamed textures' heaps then.
struct Look {
    frame: u64,
    at: Option<Instant>,
    figures: Option<Figures>,
    heaps: u64,
}

static LOOK: Mutex<Look> = Mutex::new(Look { frame: 0, at: None, figures: None, heaps: 0 });

/// The figures of this frame and the streamed textures' heaps' bytes at the
/// look that gave them; the system is asked at the first call of a frame
/// (and after [`HELD`] where none begins). `None`: the system reports none,
/// or no host is made yet (the frame line's telemetry asks too, and must
/// not make one).
fn look() -> (Option<Figures>, u64) {
    let (figures, heaps, _) = look_seen();
    (figures, heaps)
}

/// [`look`], and the look the answer is from: its frame and time (`None`
/// where no look was kept).
fn look_seen() -> (Option<Figures>, u64, Option<(u64, Instant)>) {
    // Before the look is kept: a later caller with a host gets its own.
    let Some(host) = crate::host::host_if_initialized() else {
        return (None, 0, None);
    };
    let frame = crate::frame::current();
    if ASKED.load(Relaxed) != 0 {
        // (Once a frame has begun nobody waits for it.)
        whole::begin(frame == 0);
    }
    let mut l = LOOK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if still_held(l.frame, l.at, frame, Instant::now()) {
        return (l.figures, l.heaps, l.at.map(|at| (l.frame, at)));
    }
    let asked = asked();
    l.figures = host.video_memory().map(|[system, used, ..]| {
        figures_of(
            system,
            used,
            asked,
            small(system, || host.adapter_memory()),
            margin(),
        )
        .aimed(AIM.load(Relaxed))
    });
    l.heaps = crate::texheap::bytes().map_or(0, |[heaps, _]| heaps);
    PLACED_SINCE.store(0, Relaxed);
    (l.frame, l.at) = (frame, Some(Instant::now()));
    add(LOOKS, 1);
    if l.figures.is_some_and(|f| f.used > f.target()) {
        add(LOOKS_OVER, 1);
    }
    let looked = (l.figures, l.heaps, l.at.map(|at| (l.frame, at)));
    drop(l);
    if let Some(f) = looked.0 {
        reserve::look(host, f.budget);
    }
    looked
}

pub(crate) mod placeline;
mod reserve;
mod whole;

/// Tests: what `f` gives with the menu's `limit` for the whole card, of which others hold `others` bytes. (One at a time;
/// the launch's stays none, which other tests go by.)
#[cfg(test)]
pub(crate) fn with_limit<R>(limit: Option<u64>, others: u64, f: impl FnOnce() -> R) -> R {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    whole::others_hold(others);
    change(limit);
    let got = f();
    change(None);
    whole::others_hold(0);
    got
}

/// Whether a look made in frame `looked` at `at` still holds in `frame` at
/// `now`: the same frame, and less than [`HELD`] since.
fn still_held(looked: u64, at: Option<Instant>, frame: u64, now: Instant) -> bool {
    looked == frame && at.is_some_and(|at| now.saturating_duration_since(at) < HELD)
}

/// A thread's copy of the last look it got ([`figures`]): its frame, its
/// time and its figures. Plain data, no destructor.
#[derive(Clone, Copy)]
struct Seen {
    frame: u64,
    at: Option<Instant>,
    figures: Option<Figures>,
}

thread_local! {
    static SEEN: std::cell::Cell<Seen> = const { std::cell::Cell::new(Seen { frame: 0, at: None, figures: None }) };
}

/// `LEONIDA_FIGURES_PER_THREAD` (on unless `0`, `off`, `false`, `no`): each
/// thread keeps the figures of the last look it got and uses them again
/// while that look holds (the same frame, under [`HELD`]), as [`look`]
/// would give them, without taking [`LOOK`]'s lock. Submission, streaming,
/// the mip worker and the draws ask for the figures many times a frame;
/// they all queued on that one lock for the same answer.
fn figures_per_thread() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = !std::env::var("LEONIDA_FIGURES_PER_THREAD").is_ok_and(|v| {
            ["0", "off", "false", "no"].iter().any(|w| v.trim().eq_ignore_ascii_case(w))
        });
        tracing::info!(on, "card memory: figures kept by each thread while the frame's look holds (LEONIDA_FIGURES_PER_THREAD)");
        on
    })
}

/// The card's memory as the layer goes by it this frame; `None`: the
/// system reports no figures.
pub(crate) fn figures() -> Option<Figures> {
    if !figures_per_thread() {
        return look().0;
    }
    let frame = crate::frame::current();
    if let Ok(seen) = SEEN.try_with(std::cell::Cell::get)
        && seen.figures.is_some()
        && still_held(seen.frame, seen.at, frame, Instant::now())
    {
        return seen.figures;
    }
    let (figures, _, seen) = look_seen();
    if let Some((frame, at)) = seen {
        let _ = SEEN.try_with(|s| s.set(Seen { frame, at: Some(at), figures }));
    }
    figures
}

/// The figures of the last look, if it is under a second old, without
/// asking the system and without waiting: `None` while another thread
/// looks. For a thread off the frame (`crate::agetrim`) that must never
/// make a frame's thread wait for it.
pub(crate) fn figures_held() -> Option<Figures> {
    let l = LOOK.try_lock().ok()?;
    l.at.filter(|at| at.elapsed() < Duration::from_secs(1))?;
    l.figures
}

/// The figures of the last look, however old, without asking the system and
/// without waiting: `None` while another thread looks.
pub(crate) fn figures_last() -> Option<Figures> {
    LOOK.try_lock().ok()?.figures
}

/// What the making of `what` did to the card's own memory, for the log: of a look before and of one after, the budget and
/// the use in bytes ([`crate::host::Host::video_memory_groups`]). Other threads may ask for memory meanwhile.
pub(crate) fn taken(what: &str, before: [u64; 4], after: [u64; 4]) -> String {
    let [budget, used, budget_after, used_after] = [before[0], before[1], after[0], after[1]].map(|bytes| bytes >> 20);
    format!(
        "{what}: the card's own memory in use {used} of {budget} MB before it was made, {used_after} of {budget_after} MB after"
    )
}

/// Whether the card is under its target, by a look of less than a second ago and without waiting: no where that is
/// not known just now. For a choice that may ask for more of its memory (`apps/leonida` `stream_speed.rs`).
pub fn has_room() -> bool {
    figures_held().is_some_and(|f| f.used <= f.target())
}

/// The bytes in use on the card and those it is to stay under, by a look of less than a second ago and without
/// waiting: `None` where that is not known just now. For a number that grows with the room (`leonida_hle` `settings`).
pub fn use_and_target() -> Option<(u64, u64)> {
    figures_held().map(|f| (f.used, f.target()))
}

/// The texture detail the player asked for (`leonida_game` `settings.rs`
/// `Target::TextureDetail`): how many levels below the title's choice every
/// streamed texture is asked for, 0 to 2. The title's own band choice is
/// replaced whole by one that takes this many bands off its answer
/// (`apps/leonida` `hooks.rs` `stream_band`); the title then drops the
/// levels through its own jobs and sets its own views. Textures loaded
/// whole with their resource have no bands and keep every level.
static TEXTURE_DROP: AtomicU64 = AtomicU64::new(0);

/// Whether the title's band choice is the layer's (`stream_band` placed).
static TEXTURE_DROP_PLACED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The player's texture detail: `levels` below the title's choice.
pub fn ask_texture_drop(levels: u32) {
    let levels = levels.min(MOST_TEXTURE_DROP);
    if TEXTURE_DROP.swap(u64::from(levels), Relaxed) != u64::from(levels) {
        tracing::info!("card memory: streamed textures {levels} levels below the title's choice");
    }
}

/// The most levels [`ask_texture_drop`] takes: the bands are four, and the
/// coarsest stays.
const MOST_TEXTURE_DROP: u32 = 2;

/// The levels below the title's choice; read at every band the title
/// chooses.
pub fn texture_drop() -> u32 {
    TEXTURE_DROP.load(Relaxed) as u32
}

/// The title's band choice is the layer's: [`ask_texture_drop`] reaches it.
pub fn texture_drop_placed() {
    TEXTURE_DROP_PLACED.store(true, Relaxed);
}

/// The texture detail's line for the menu: empty when it takes effect.
pub fn texture_drop_status() -> String {
    if TEXTURE_DROP_PLACED.load(Relaxed) {
        String::new()
    } else {
        leonida_core::i18n::text("status.texture_drop_inactive").to_owned()
    }
}

/// Whether the streamed textures' heaps may grow by `bytes`: the use, with
/// what those heaps grew by since the frame's look, stays at or under the
/// target. With no figures, they may.
///
/// With `LEONIDA_GROW_COUNTS_COPIES=1` (off by default), the copies of title
/// memory [`may_place`] let onto the card since the look are counted too, as
/// [`may_place`] counts them: both land on the card before the next look
/// shows them in the use.
pub(crate) fn may_grow(bytes: u64) -> bool {
    let (Some(f), at_look) = look() else { return true };
    let grown = crate::texheap::bytes().map_or(0, |[heaps, _]| heaps.saturating_sub(at_look));
    let placed = if grow_counts_copies() { PLACED_SINCE.load(Relaxed) } else { 0 };
    let may = fits_growth(f.target(), f.used, grown, placed, bytes);
    if !may && placed > 0 && fits_growth(f.target(), f.used, grown, 0, bytes) {
        add(GROW_REFUSED_FOR_COPIES, 1);
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::info!(
                placed_mb = placed >> 20,
                "card memory: a texture heap's growth refused for the copies of title memory let onto the card \
                 this frame (LEONIDA_GROW_COUNTS_COPIES); said once, counted on the card's budget line"
            );
        });
    }
    may
}

/// Whether `bytes` more fit under `target` with the card's `used` bytes at
/// the look, what the textures' heaps `grown` by and the copies `placed`
/// since; no sum wraps.
fn fits_growth(target: u64, used: u64, grown: u64, placed: u64, bytes: u64) -> bool {
    u128::from(used) + u128::from(grown) + u128::from(placed) + u128::from(bytes) <= u128::from(target)
}

/// `LEONIDA_GROW_COUNTS_COPIES`: [`may_grow`] counts the copies admitted
/// since the look. Read once.
fn grow_counts_copies() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on("LEONIDA_GROW_COUNTS_COPIES");
        if on {
            tracing::info!(
                "card memory: the texture heaps' growth counts the copies of title memory let onto the card since \
                 the frame's look (LEONIDA_GROW_COUNTS_COPIES)"
            );
        }
        on
    })
}

#[cfg(test)]
#[test]
fn a_growth_counts_the_copies_placed_since_the_look() {
    let (target, used, grown) = (6_000u64 << 20, 5_000u64 << 20, 200u64 << 20);
    let room = target - used - grown;
    assert!(fits_growth(target, used, grown, 0, room), "the line itself fits");
    assert!(!fits_growth(target, used, grown, 0, room + 1));
    assert!(!fits_growth(target, used, grown, 1, room), "a copy placed since takes its share");
    assert!(fits_growth(target, used, grown, 300 << 20, room - (300 << 20)));
    assert!(!fits_growth(u64::MAX, u64::MAX, u64::MAX, u64::MAX, u64::MAX), "no sum wraps");
    assert!(fits_growth(u64::MAX, u64::MAX, 0, 0, 0));
}

/// Whether a copy of title memory of `bytes` may be made in the card's
/// memory instead of the PC's (`crate::shadow`): with it the use stays
/// under four fifths of the budget. Copies are made as the world loads,
/// before its textures and targets are on the card: the fifth is theirs.
/// With no figures, it may. What was allowed since the frame's look is
/// counted with the use: a load makes many copies between two looks.
///
/// `LEONIDA_COPY_ADMIT_RESERVE_MB` lowers that line on a tight card
/// ([`copy_placement_cap`]): the copies refused are made in the PC's memory,
/// as they are past the line without it, and hold the same bytes.
pub(crate) fn may_place(bytes: u64) -> bool {
    let Some(f) = figures() else { return true };
    let may = f.used + PLACED_SINCE.load(Relaxed) + bytes <= copies_line(&f);
    if may {
        PLACED_SINCE.fetch_add(bytes, Relaxed);
    }
    let i = if may { 0 } else { 2 };
    ADMITTED[i].fetch_add(1, Relaxed);
    ADMITTED[i + 1].fetch_add(bytes, Relaxed);
    may
}

/// The use [`may_place`] lets copies take the card to, by `f`.
fn copies_line(f: &Figures) -> u64 {
    let cap = f.budget / 10 * 8;
    copy_reserve().map_or(cap, |asked| {
        copy_placement_cap(f.unplanned, crate::dlssfg::generated_each() > 0, asked).min(cap)
    })
}

/// The bytes [`may_place`] would let onto the card now; none with no figures
/// (nothing is refused then).
fn placement_room() -> u64 {
    figures().map_or(0, |f| copies_line(&f).saturating_sub(f.used + PLACED_SINCE.load(Relaxed)))
}

/// Copies admitted in the card's memory since the start and their bytes, then
/// those refused and theirs ([`may_place`]; a copy refused may ask again).
static ADMITTED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// For `crate::cardsave`: [`ADMITTED`].
pub(crate) fn admitted() -> [u64; 4] {
    std::array::from_fn(|i| ADMITTED[i].load(Relaxed))
}

/// `LEONIDA_COPY_ADMIT_RESERVE_MB`, in bytes: `None` unset, empty, `0` or a
/// word that is no number; `Some(None)` for `auto` (the line's own choice).
fn copy_reserve() -> Option<Option<u64>> {
    static ASKED: std::sync::OnceLock<Option<Option<u64>>> = std::sync::OnceLock::new();
    *ASKED.get_or_init(|| {
        let asked = parse_copy_reserve(std::env::var("LEONIDA_COPY_ADMIT_RESERVE_MB").ok().as_deref());
        if let Some(reserve) = asked {
            tracing::info!(
                reserve_mb = reserve.map(|b| b >> 20),
                "card memory: copies of title memory go to the card under a lower line on a tight card \
                 (LEONIDA_COPY_ADMIT_RESERVE_MB)"
            );
        }
        asked
    })
}

fn parse_copy_reserve(value: Option<&str>) -> Option<Option<u64>> {
    match value?.trim() {
        v if v.eq_ignore_ascii_case("auto") => Some(None),
        v => v.parse::<u64>().ok().filter(|&mb| mb != 0).map(|mb| Some(mb.saturating_mul(1 << 20))),
    }
}

/// The card use under which a copy is placed on the card, for a `budget`
/// before a small card's margin: the placement reserve is apart from texture
/// pressure and compaction. With no `reserve` said: none on a card that is
/// not tight, 768 MB with frame generation on, else 512.
fn copy_placement_cap(budget: u64, frame_generation: bool, reserve: Option<u64>) -> u64 {
    let room = match reserve {
        Some(bytes) => bytes,
        None if budget >= SHARE_UNDER => 0,
        None if frame_generation => 768 << 20,
        None => 512 << 20,
    };
    (budget / 10 * 8).saturating_sub(room).max(budget / 2)
}

#[cfg(test)]
#[test]
fn the_copies_line_is_lower_only_on_a_tight_card_or_where_said() {
    for off in [None, Some(""), Some("0"), Some("no")] {
        assert_eq!(parse_copy_reserve(off), None, "{off:?}");
    }
    assert_eq!(parse_copy_reserve(Some(" Auto ")), Some(None));
    assert_eq!(parse_copy_reserve(Some("256")), Some(Some(256 << 20)));
    let tight = 7_000 << 20;
    assert_eq!(copy_placement_cap(tight, false, None), (5_600 - 512) << 20);
    assert_eq!(copy_placement_cap(tight, true, None), (5_600 - 768) << 20);
    assert_eq!(copy_placement_cap(tight, true, Some(256 << 20)), (5_600 - 256) << 20);
    assert_eq!(copy_placement_cap(tight, true, Some(u64::MAX)), tight / 2, "never under half the budget");
    assert_eq!(copy_placement_cap(20_000 << 20, true, None), 16_000 << 20);
}

/// Whether the host copies of the title's alias pool share memory as the
/// title's resources share pages (`crate::poolheap`): on a card whose
/// budget before a small card's margin is under [`SHARE_UNDER`], or under the
/// line `LEONIDA_ALIAS_SHARE_UNDER_GB` says where the copies are laid out in
/// tiles ([`shares`]). Sharing saves memory and nothing else, so a card with
/// room keeps a host copy of its own for each resource.
/// `LEONIDA_ALIAS_SHARE=1` or `0` (also `true`/`on`/`yes` or `false`/`off`/`no`)
/// says it for the run, whatever the card.
pub(crate) fn share_pool() -> bool {
    static ASKED: std::sync::LazyLock<Option<bool>> =
        std::sync::LazyLock::new(|| parse_alias_share_override(std::env::var_os("LEONIDA_ALIAS_SHARE").as_deref()));
    // By the first figures there are, and then for the run: the budget
    // moves while the title runs, and a pool laid out is not taken apart.
    static BY_BUDGET: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    ASKED.unwrap_or_else(|| match BY_BUDGET.get() {
        Some(&share) => share,
        None => figures().is_some_and(|f| *BY_BUDGET.get_or_init(|| shares(&f))),
    })
}

/// Whether the alias pool's host copies share memory by `f`
/// ([`share_pool`]): by the budget before a small card's margin
/// ([`Figures::unplanned`], the system's or the launch's lower one), as
/// before the margin. A card small by its own memory whose budget is over
/// the line (an integrated one can be) keeps a host copy for each
/// resource.
fn shares(f: &Figures) -> bool {
    let line = share_line(std::env::var("LEONIDA_ALIAS_SHARE_UNDER_GB").ok().as_deref(), LAUNCHED.load(Relaxed));
    let share = shares_under(f.unplanned, line, crate::poolheap::tiles_expected);
    if f.unplanned >= SHARE_UNDER {
        tracing::info!(
            share,
            under_gb = line >> 30,
            budget_mb = f.unplanned >> 20,
            "alias pool: the budget under which its host copies share memory (LEONIDA_ALIAS_SHARE_UNDER_GB; past 10 GB in \
             tiles alone)"
        );
    }
    share
}

/// The line `LEONIDA_ALIAS_SHARE_UNDER_GB` says, a whole number of GiB from 10 to
/// 24, else [`SHARE_TILED_UNDER`]; under a `limit` of the launch for the whole card (in
/// bytes, 0: none) of [`SHARE_LIMIT`] or less, over all that such a limit leaves the title.
fn share_line(value: Option<&str>, limit: u64) -> u64 {
    let Some(said) = value.map(str::trim).filter(|v| !v.is_empty()) else {
        return if (1..=SHARE_LIMIT).contains(&limit) { SHARE_LIMIT + 1 } else { SHARE_TILED_UNDER };
    };
    match said.parse::<u64>().ok().filter(|gb| (10..=24).contains(gb)) {
        Some(gb) => gb << 30,
        None => {
            tracing::warn!("LEONIDA_ALIAS_SHARE_UNDER_GB: {said:?} is no whole number from 10 to 24; ignored");
            SHARE_TILED_UNDER
        }
    }
}

/// Parses `LEONIDA_ALIAS_SHARE` using the shared switch words (case-insensitive,
/// surrounding whitespace ignored). Blank or unrecognised values return `None`
/// so the automatic rule by the budget applies.
fn parse_alias_share_override(value: Option<&std::ffi::OsStr>) -> Option<bool> {
    match leonida_core::switch::word_in("LEONIDA_ALIAS_SHARE", value, &["1", "true", "on", "yes", "0", "false", "off", "no"]) {
        Some("1" | "true" | "on" | "yes") => Some(true),
        Some("0" | "false" | "off" | "no") => Some(false),
        _ => None,
    }
}

/// Whether a card of `budget` bytes (the system's budget for the process)
/// shares the alias pool's host copies: under [`SHARE_UNDER`], and from there to
/// `line` where they are laid out `in_tiles`. A copy each came to 2,556 MB at
/// 1440p DLSS Quality and 3,886 at 4K where the shared heap takes 744 and 1,236:
/// a card of 12 GB (a budget of some 11) goes past the use from which its copies
/// of title memory stay in the PC's. The placed layout, which others than NVIDIA
/// have, lets two members overlap further than the title does and stays for the
/// cards that have no choice.
fn shares_under(budget: u64, line: u64, in_tiles: impl FnOnce() -> bool) -> bool {
    budget < SHARE_UNDER || budget < line && in_tiles()
}

/// The budget under which the alias pool's host copies share memory
/// ([`share_pool`]): as a Series S, with a host copy each, the layer held
/// 9.4 to 9.7 GB on the card. (The system's budget is under the card's
/// size: a card of 10 GB has about 9.)
const SHARE_UNDER: u64 = 10 << 30;
/// And in tiles under this, by itself: cards of 12 GB, whose budget is some 11. At native
/// 1440p or 4K they are full, and the tiles are those of every card of 8 GB. (One of 16 GB
/// has room for a copy each.)
const SHARE_TILED_UNDER: u64 = 13 << 30;
/// Up to a limit of this for the whole card the pool is shared in tiles though the
/// title's part of it is over [`SHARE_UNDER`]: a limit of 12 GB leaves some 10,750 MB
/// where other programs hold as much as comes off, and at 4K a copy each took 2,649 of them more.
const SHARE_LIMIT: u64 = 12 << 30;

/// The bytes [`may_place`] allowed since the last look at the system.
static PLACED_SINCE: AtomicU64 = AtomicU64::new(0);

// What was given up and what went past the target, since the last line.
const LOOKS: usize = 0;
const LOOKS_OVER: usize = 1;
/// Kept textures dropped for the target, and their bytes.
pub(crate) const KEPT_DROPPED: usize = 2;
pub(crate) const KEPT_DROPPED_BYTES: usize = 3;
/// Textures placed in a heap made past the target (no room in the heaps
/// there were), and textures larger than a heap, given one of their own.
pub(crate) const PAST_TARGET: usize = 4;
pub(crate) const OWN_HEAP: usize = 5;
/// Streamed textures placed; those of them placed on 4 KiB, and the bytes
/// that took less than the default alignment would have
/// (`crate::texheap`).
pub(crate) const PLACED: usize = 6;
pub(crate) const PLACED_SMALL: usize = 7;
pub(crate) const PLACED_SMALL_SAVED: usize = 8;
/// Heap growths refused only for the copies admitted since the look
/// (`LEONIDA_GROW_COUNTS_COPIES`, [`may_grow`]).
const GROW_REFUSED_FOR_COPIES: usize = 9;
const COUNTS: usize = 10;

static COUNT: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

/// Counts `n` of `what` (one of the constants above).
pub(crate) fn add(what: usize, n: u64) {
    COUNT[what].fetch_add(n, Relaxed);
}

/// The budget's part of the account's line (`crate::hostmem` `line`), with
/// `kept` bytes of kept textures and the account `a`; the counts are since
/// the last call.
pub(crate) fn line(a: &crate::hostmem::Account, kept: u64) -> String {
    let c: [u64; COUNTS] = std::array::from_fn(|i| COUNT[i].swap(0, Relaxed));
    let mb = |b: u64| b >> 20;
    let Some(f) = figures() else {
        return "; the card's budget: the system reports no figures, so nothing is bounded".to_owned();
    };
    let mut by = [0u64; CLASSES.len()];
    for (pool, bytes) in a.largest(crate::hostmem::Place::Card) {
        by[class(pool) as usize] += bytes;
    }
    // The kept textures are the streamed pool's cache; the heaps' free
    // space is nobody's.
    let kept = kept.min(by[Class::TitleDemand as usize]);
    by[Class::TitleDemand as usize] -= kept;
    by[Class::Cache as usize] += kept + a.free[crate::hostmem::Place::Card as usize];
    let named: u64 = by.iter().sum();
    by[Class::Required as usize] += f.used.saturating_sub(named);
    let classes = CLASSES.iter().map(|&(class, name)| format!("{name} {}", mb(by[class as usize]))).collect::<Vec<_>>().join(", ");
    let heaps = crate::texheap::blocks().map_or(String::new(), |[blocks, pooled, all]| {
        format!(
            "; the streamed textures' heaps: {blocks} of {} MB, {} MB in heaps of one texture{}{}",
            mb(crate::texheap::block()),
            mb(all.saturating_sub(pooled)),
            crate::texheap::pools_line(),
            crate::mips::compaction_line(),
        )
    });
    format!(
        "; the card's budget: target {} of a budget of {}{}, the use {} it by {}; by class: {classes} (what no pool names \
         is with the required){heaps}; since the last line: {} of {} looks over the target, {} kept textures dropped for \
         it ({} MB), {} textures placed in a heap made past it, {} given a heap of their own; of {} streamed textures \
         placed {} on 4 KiB, {} MB less than at 64 KiB{}{}",
        mb(f.target()),
        mb(f.budget),
        budget_why(&f),
        if f.used > f.target() { "over" } else { "under" },
        mb(f.used.abs_diff(f.target())),
        c[LOOKS_OVER],
        c[LOOKS],
        c[KEPT_DROPPED],
        mb(c[KEPT_DROPPED_BYTES]),
        c[PAST_TARGET],
        c[OWN_HEAP],
        c[PLACED],
        c[PLACED_SMALL],
        mb(c[PLACED_SMALL_SAVED]),
        if grow_counts_copies() {
            format!(
                ", {} heap growths refused for the copies let onto the card since the look (LEONIDA_GROW_COUNTS_COPIES)",
                c[GROW_REFUSED_FOR_COPIES]
            )
        } else {
            String::new()
        },
        placeline::said(),
    )
}

/// Why the line's budget is not the system's: the launch's, or a small
/// card's margin; nothing where it is the system's.
fn budget_why(f: &Figures) -> String {
    if aims_lower() {
        " (asked down for a larger render size)".to_owned()
    } else if f.budget < f.system.saturating_sub(f.margin) {
        " (--card-budget)".to_owned()
    } else if f.margin > 0 {
        format!(
            " (the system's {} MB less a small card's margin)",
            f.system >> 20
        )
    } else {
        String::new()
    }
}

// The heaps' defaults on a small card.
//
// Two settings of the placed resources' heaps only help a card that runs
// past its budget: textures cut from heaps of 32 MB (`LEONIDA_TEXHEAP_BLOCK_MB`,
// `crate::texheap::block`), and the card's empty spare heap given back under
// pressure (`LEONIDA_HEAP_SPARE_TRIM`, `crate::heaps`; the PC memory's spares
// only with the variable set to `1`). Unset, both are on
// for a discrete card of [`SMALL_DEFAULTS_MIN_MB`] to [`SMALL_DEFAULTS_MAX_MB`]
// of its own memory, the line `leonida-hle`'s decompression workers go by; a
// bigger card, an APU or integrated GPU (one that shares the PC's memory,
// `D3D12_FEATURE_ARCHITECTURE1.UMA`, whatever the BIOS reserves for it: ROG
// Ally, Legion Go, Ryzen 7840/8840; or under 2 GiB) or a card whose memory
// is not known keeps 64 MB and no trim, as before. A value set wins either
// way. Measured with both on; the gain comes from the 32 MB heaps, not from
// the spares: an RTX 4070 Laptop 8 GB in 4K held 150 to 190 MB less of the
// card from 60 to 95 s at equal fps; an RTX 4060 in 1440p, which did not go
// past its budget, 120 MB less, at 13.95 fps against 14.75 without (one run
// each: whether that is a loss is not settled).
// A heap is one piece of the card's memory to Windows: on a nearly full card one of
// 32 MB finds no hole and lies in the PC's memory with hundreds of MB free
// (`crate::demoted`), so 8 and 4 can be asked for as well, not measured in the game.

/// From this dedicated memory (2 GiB, in MiB) a card gets the small-card
/// defaults: most integrated GPUs report 128 to 512 MiB.
const SMALL_DEFAULTS_MIN_MB: u64 = 2048;
/// Up to this dedicated memory (8.5 GiB, in MiB) a card gets the small-card
/// defaults: 8 GB cards and smaller.
pub(crate) const SMALL_DEFAULTS_MAX_MB: u64 = 8704;
/// The textures' heap size on a small card, in MiB.
const SMALL_TEXHEAP_BLOCK_MB: u64 = 32;
/// The words `LEONIDA_TEXHEAP_BLOCK_MB` takes.
const TEXHEAP_BLOCK_WORDS: [&str; 6] = ["4", "8", "16", "32", "64", "128"];

/// Why a heap setting has its value (the start-up INFO line).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DefaultWhy {
    /// Its variable is set.
    Explicit,
    /// Unset, a discrete card of [`SMALL_DEFAULTS_MIN_MB`] to
    /// [`SMALL_DEFAULTS_MAX_MB`].
    SmallCard,
    /// Unset, a bigger card, an APU or integrated GPU, or its memory not known.
    Default,
}

impl DefaultWhy {
    const fn name(self) -> &'static str {
        match self {
            Self::Explicit => "explicit",
            Self::SmallCard => "small card",
            Self::Default => "default",
        }
    }
}

/// The card as the heaps' defaults go by it: its own memory in MiB, and
/// whether it shares the PC's memory (UMA).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CardMemory {
    pub(crate) mb: u64,
    pub(crate) uma: bool,
}

/// Whether the card is small for the heaps' defaults: a discrete card of
/// [`SMALL_DEFAULTS_MIN_MB`] to [`SMALL_DEFAULTS_MAX_MB`], or a larger one the
/// launch holds to no more than that; not known (`None`) or UMA, not.
pub(crate) fn small_for_heaps(card: Option<CardMemory>) -> bool {
    small_for_heaps_at(card, LAUNCHED.load(Relaxed))
}

/// [`small_for_heaps`] with `launched` bytes asked for by the launch (0: none).
fn small_for_heaps_at(card: Option<CardMemory>, launched: u64) -> bool {
    card.is_some_and(|c| !c.uma && c.mb >= SMALL_DEFAULTS_MIN_MB && held_to(c.mb << 20, launched) >> 20 <= SMALL_DEFAULTS_MAX_MB)
}

/// A setting's value: `explicit` wins; otherwise a small card
/// ([`small_for_heaps`]) gets `small`, any other `default`.
fn small_card_default<T>(explicit: Option<T>, card: Option<CardMemory>, small: T, default: T) -> (T, DefaultWhy) {
    match explicit {
        Some(v) => (v, DefaultWhy::Explicit),
        None if small_for_heaps(card) => (small, DefaultWhy::SmallCard),
        None => (default, DefaultWhy::Default),
    }
}

/// Which empty spare heaps go back under pressure (`crate::heaps`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SpareTrim {
    Off,
    /// The card's only: what a small card gets by itself.
    Card,
    /// The PC memory's too: only with the variable set to `1`.
    All,
}

impl SpareTrim {
    const fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Card => "the card's",
            Self::All => "the card's and the PC memory's",
        }
    }
}

/// What the start-up line says of the card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CardSaid {
    /// Both settings set: the card was not asked.
    NotRead,
    /// Asked, not known (no host yet, or its queries failed).
    NotKnown,
    Known(CardMemory),
}

/// The heaps' settings for the run ([`heap_defaults`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HeapDefaults {
    /// The textures' heap size in MiB (`LEONIDA_TEXHEAP_BLOCK_MB`).
    pub(crate) texheap_block_mb: u64,
    pub(crate) texheap_why: DefaultWhy,
    /// The spares given back under pressure (`LEONIDA_HEAP_SPARE_TRIM`).
    pub(crate) spare_trim: SpareTrim,
    pub(crate) spare_trim_why: DefaultWhy,
    pub(crate) card: CardSaid,
}

/// The heaps' settings from the variables' raw values (`None`: unset) and
/// the card, asked of `card` only where a variable leaves it to the card.
/// `LEONIDA_TEXHEAP_BLOCK_MB` set to none of its words is left to the card,
/// with a warning (`leonida_core::switch::word_in`);
/// `LEONIDA_HEAP_SPARE_TRIM` empty or blank is unset, any other value a
/// switch word (`leonida_core::switch::value_on`).
fn heap_defaults_from(
    texheap_raw: Option<&std::ffi::OsStr>,
    spare_trim_raw: Option<&std::ffi::OsStr>,
    card: impl FnOnce() -> Option<CardMemory>,
) -> HeapDefaults {
    let texheap_mb = leonida_core::switch::word_in("LEONIDA_TEXHEAP_BLOCK_MB", texheap_raw, &TEXHEAP_BLOCK_WORDS)
        .and_then(|w| w.parse::<u64>().ok());
    let spare_trim = spare_trim_raw
        .filter(|v| !v.to_string_lossy().trim().is_empty())
        .map(|v| if leonida_core::switch::value_on("LEONIDA_HEAP_SPARE_TRIM", Some(v)) { SpareTrim::All } else { SpareTrim::Off });
    let (known, said) = if texheap_mb.is_some() && spare_trim.is_some() {
        (None, CardSaid::NotRead)
    } else {
        let known = card();
        (known, known.map_or(CardSaid::NotKnown, CardSaid::Known))
    };
    let default_mb = crate::texheap::BLOCK >> 20;
    let (texheap_block_mb, texheap_why) = small_card_default(texheap_mb, known, SMALL_TEXHEAP_BLOCK_MB, default_mb);
    let (spare_trim, spare_trim_why) = small_card_default(spare_trim, known, SpareTrim::Card, SpareTrim::Off);
    HeapDefaults { texheap_block_mb, texheap_why, spare_trim, spare_trim_why, card: said }
}

/// A card from its own memory in bytes (`bytes`, 0 where it is not known)
/// and whether it shares the PC's memory (`uma`, `None` where the query
/// failed): `None` where either is not known (under 1 MiB counts as 0).
pub(crate) fn card_memory(bytes: u64, uma: Option<bool>) -> Option<CardMemory> {
    let mb = bytes >> 20;
    let uma = uma?;
    (mb != 0).then_some(CardMemory { mb, uma })
}

/// The host's card: its own memory as the device's adapter gives it
/// (`Host::adapter_memory`) and whether the device is UMA (`Host::is_uma`).
/// `None` before the host is made, or where either is not known. The host's
/// making builds its card the same way (`Host::create`, for the bus
/// writer's switch).
pub(crate) fn host_card() -> Option<CardMemory> {
    let host = crate::host::host_if_initialized()?;
    card_memory(host.adapter_memory(), host.is_uma())
}

/// The card's own memory in MiB, for a default that goes by the card; `None` before the host is made, or where it is
/// not known.
pub fn card_mb() -> Option<u64> {
    host_card().map(|c| c.mb)
}

/// The heaps' settings for the run, read once at their first use (the first
/// placed texture's allocator, the first second's spares, both after the
/// host is made) and said in one INFO line.
pub(crate) fn heap_defaults() -> HeapDefaults {
    static CHOSEN: std::sync::OnceLock<HeapDefaults> = std::sync::OnceLock::new();
    *CHOSEN.get_or_init(|| {
        let d = heap_defaults_from(
            std::env::var_os("LEONIDA_TEXHEAP_BLOCK_MB").as_deref(),
            std::env::var_os("LEONIDA_HEAP_SPARE_TRIM").as_deref(),
            host_card,
        );
        tracing::info!(
            texheap_block_mb = d.texheap_block_mb,
            texheap_reason = d.texheap_why.name(),
            spare_trim = d.spare_trim.name(),
            spare_trim_reason = d.spare_trim_why.name(),
            card_mb = %match d.card {
                CardSaid::NotRead => "not read".to_owned(),
                CardSaid::NotKnown => "not known".to_owned(),
                CardSaid::Known(c) => c.mb.to_string(),
            },
            uma = %match d.card {
                CardSaid::Known(c) => if c.uma { "yes" } else { "no" },
                CardSaid::NotRead => "not read",
                CardSaid::NotKnown => "not known",
            },
            "placed heaps: texture heap size and spare trim (LEONIDA_TEXHEAP_BLOCK_MB, LEONIDA_HEAP_SPARE_TRIM; \
             32 MB and the card's spare by default on discrete cards of 2 to 8.5 GiB, the PC memory's spares as \
             LEONIDA_RAM_RELIEF says)"
        );
        d
    })
}

#[cfg(test)]
mod heap_defaults_tests {
    use std::ffi::OsStr;

    use super::{CardMemory, CardSaid, DefaultWhy, HeapDefaults, SMALL_DEFAULTS_MAX_MB, SpareTrim, card_memory, heap_defaults_from};

    const GB: u64 = 1024;

    fn card(mb: u64) -> Option<CardMemory> {
        Some(CardMemory { mb, uma: false })
    }

    /// The settings from the raw values `texheap` and `trim` on `known`.
    fn from(texheap: Option<&str>, trim: Option<&str>, known: Option<CardMemory>) -> HeapDefaults {
        heap_defaults_from(texheap.map(OsStr::new), trim.map(OsStr::new), || known)
    }

    type Chosen = (u64, DefaultWhy, SpareTrim, DefaultWhy);

    fn chosen(texheap: Option<&str>, trim: Option<&str>, known: Option<CardMemory>) -> Chosen {
        let d = from(texheap, trim, known);
        (d.texheap_block_mb, d.texheap_why, d.spare_trim, d.spare_trim_why)
    }

    /// By itself a small card gives back its own spare only, never the PC memory's.
    const SMALL: Chosen = (32, DefaultWhy::SmallCard, SpareTrim::Card, DefaultWhy::SmallCard);
    const BEFORE: Chosen = (64, DefaultWhy::Default, SpareTrim::Off, DefaultWhy::Default);

    #[test]
    fn unset_on_discrete_cards_of_2_to_8_5_gib_both_are_on() {
        for mb in [2048, 6 * GB, 8 * GB, 8 * GB + 512] {
            assert_eq!(chosen(None, None, card(mb)), SMALL, "{mb} MiB");
        }
        // An 8 GB card as drivers report it, a little under.
        assert_eq!(chosen(None, None, card(8188)).0, 32);
        assert_eq!(from(None, None, card(8 * GB)).card, CardSaid::Known(CardMemory { mb: 8 * GB, uma: false }));
    }

    #[test]
    fn unset_on_bigger_cards_nothing_changes() {
        for mb in [8 * GB + 513, 10 * GB, 12 * GB, 24 * GB] {
            assert_eq!(chosen(None, None, card(mb)), BEFORE, "{mb} MiB");
        }
    }

    #[test]
    fn unset_on_an_integrated_gpu_or_an_unknown_card_nothing_changes() {
        for known in [None, card(512), card(2047)] {
            assert_eq!(chosen(None, None, known), BEFORE, "{known:?}");
        }
        assert_eq!(from(None, None, None).card, CardSaid::NotKnown);
    }

    /// An APU whose BIOS reserves 2 to 8 GiB reports that as its own memory:
    /// UMA, it keeps the defaults of before.
    #[test]
    fn unset_on_an_apu_nothing_changes() {
        for mb in [2 * GB, 4 * GB, 6 * GB, 8 * GB] {
            assert_eq!(chosen(None, None, Some(CardMemory { mb, uma: true })), BEFORE, "{mb} MiB UMA");
        }
    }

    #[test]
    fn a_value_set_wins_both_ways() {
        for known in [card(6 * GB), card(8 * GB), card(8 * GB + 512), card(10 * GB), card(12 * GB), card(24 * GB), None] {
            // 0: off, and the allocator's own 64 MB, on a small card too.
            assert_eq!(chosen(Some("64"), Some("0"), known), (64, DefaultWhy::Explicit, SpareTrim::Off, DefaultWhy::Explicit), "{known:?}");
            // 1: every spare, and 32 MB, on a big card too.
            assert_eq!(chosen(Some("32"), Some("1"), known), (32, DefaultWhy::Explicit, SpareTrim::All, DefaultWhy::Explicit), "{known:?}");
            assert_eq!(chosen(Some(" 128 "), Some(" off "), known).0, 128, "{known:?}");
        }
    }

    #[test]
    fn each_setting_is_decided_on_its_own() {
        // One set, the other left to the card.
        assert_eq!(chosen(Some("64"), None, card(8 * GB)), (64, DefaultWhy::Explicit, SpareTrim::Card, DefaultWhy::SmallCard));
        assert_eq!(chosen(None, Some("0"), card(8 * GB)), (32, DefaultWhy::SmallCard, SpareTrim::Off, DefaultWhy::Explicit));
        assert_eq!(chosen(None, Some("1"), card(12 * GB)), (64, DefaultWhy::Default, SpareTrim::All, DefaultWhy::Explicit));
        assert_eq!(chosen(None, Some("1"), card(8 * GB)), (32, DefaultWhy::SmallCard, SpareTrim::All, DefaultWhy::Explicit));
    }

    /// An empty or blank trim is unset: the card decides.
    #[test]
    fn an_empty_or_blank_trim_is_unset() {
        for blank in ["", " ", "  \t", "\r"] {
            assert_eq!(chosen(Some("64"), Some(blank), card(8 * GB)).2, SpareTrim::Card, "{blank:?} on 8 GB");
            assert_eq!(chosen(Some("64"), Some(blank), card(8 * GB)).3, DefaultWhy::SmallCard, "{blank:?}");
            assert_eq!(chosen(Some("64"), Some(blank), card(12 * GB)).2, SpareTrim::Off, "{blank:?} on 12 GB");
        }
    }

    /// The smaller heaps for a full card, where asked for: no card takes them by itself.
    #[test]
    fn small_blocks_only_where_asked_for() {
        assert_eq!(chosen(Some("8"), None, card(8 * GB)), (8, DefaultWhy::Explicit, SpareTrim::Card, DefaultWhy::SmallCard));
        assert_eq!(chosen(Some("4"), None, card(6 * GB)).0, 4);
        assert_eq!(chosen(None, None, card(6 * GB)).0, 32);
    }

    /// A heap size that is none of 4, 8, 16, 32, 64 or 128 is left to the card.
    #[test]
    fn a_block_word_not_known_is_left_to_the_card() {
        for wrong in ["0", "48", "big", ""] {
            assert_eq!(chosen(Some(wrong), Some("1"), card(8 * GB)).0, 32, "{wrong:?} on 8 GB");
            assert_eq!(chosen(Some(wrong), Some("1"), card(8 * GB)).1, DefaultWhy::SmallCard, "{wrong:?}");
            assert_eq!(chosen(Some(wrong), Some("1"), card(12 * GB)).0, 64, "{wrong:?} on 12 GB");
        }
    }

    /// Both set: the card is not asked, and the line says so.
    #[test]
    fn both_set_the_card_is_not_read() {
        let d = heap_defaults_from(Some(OsStr::new("16")), Some(OsStr::new("on")), || {
            panic!("the card was asked with both settings set")
        });
        assert_eq!((d.texheap_block_mb, d.spare_trim, d.card), (16, SpareTrim::All, CardSaid::NotRead));
        // One unset: it is asked.
        assert_eq!(from(Some("16"), None, None).card, CardSaid::NotKnown);
    }

    /// A card is known from its own memory in bytes, in whole MiB, and
    /// whether it is UMA; not where its memory is 0 (under 1 MiB: the
    /// adapter not asked, or its description failed) or the UMA query
    /// failed.
    #[test]
    fn a_card_is_known_with_its_memory_and_whether_it_is_uma() {
        assert_eq!(card_memory(24 << 30, Some(false)), card(24 * GB));
        assert_eq!(card_memory((8 << 30) + (512 << 20) + 4095, Some(false)), card(8 * GB + 512), "whole MiB");
        assert_eq!(card_memory(512 << 20, Some(true)), Some(CardMemory { mb: 512, uma: true }));
        assert_eq!(card_memory(0, Some(false)), None, "memory not known");
        assert_eq!(card_memory((1 << 20) - 1, Some(false)), None, "under 1 MiB");
        assert_eq!(card_memory(24 << 30, None), None, "UMA not known");
        assert_eq!(SMALL_DEFAULTS_MAX_MB, 8 * GB + 512, "the bus writer's line too (crate::perf_flags::writer_choice)");
    }
}

#[cfg(test)]
mod margin_tests {
    use super::{
        Figures, budget_why, figures_of, margin_bytes, margin_mb, margin_said, planned, small_at,
        small_card, taken,
    };

    #[test]
    fn what_a_making_took_is_said_with_the_budget() {
        let mb = |n: u64| n << 20;
        assert_eq!(
            taken("XeSS frame generation", [mb(11_000), mb(7_000), 1, 2], [mb(10_900), mb(7_480), 3, 4]),
            "XeSS frame generation: the card's own memory in use 7000 of 11000 MB before it was made, 7480 of 10900 MB after"
        );
    }
    use std::sync::OnceLock;
    const MB: u64 = 1 << 20;
    /// The dedicated memory of an 8 GB card, of a 10 GB one as drivers
    /// report it (a little under), and of a 16 GB card.
    const GB8: u64 = 8 << 30;
    const GB10: u64 = 10_040 * MB;
    const GB16: u64 = 16 << 30;

    #[test]
    fn a_large_card_held_to_eight_gigabytes_is_a_small_one_to_the_heaps() {
        use super::{CardMemory, held_to, small_for_heaps_at};
        let card = |mb, uma| Some(CardMemory { mb, uma });
        let small = |card, launched: u64| small_for_heaps_at(card, launched * MB);
        assert_eq!([0, 8192, 10_240].map(|b| small(card(12_282, false), b)), [false, true, false]);
        assert!(small(card(12_282, false), 1024), "the least is of the card's own memory");
        assert!(small(card(8188, false), 0) && small(card(8188, false), 12_288));
        assert!(!small(card(1024, false), 1024) && !small(card(12_282, true), 8192) && !small(None, 8192));
        assert_eq!([0, 8192 * MB, 16 << 30].map(|b| small_card(held_to(12_282 * MB, b))), [false, true, false]);
        assert!(!small_card(held_to(0, 0)), "not known");
    }

    #[test]
    fn the_planners_go_by_the_planned_budget_and_the_launchs_lower_one() {
        // An 8 GB card: the budget, and the target under it, 512 MB lower.
        let f = figures_of(7300 * MB, 5000 * MB, 0, true, 512 * MB);
        assert_eq!(
            (f.budget, f.unplanned, f.system, f.margin, f.used),
            (6788 * MB, 7300 * MB, 7300 * MB, 512 * MB, 5000 * MB)
        );
        assert_eq!(f.target(), figures_of(6788 * MB, 0, 0, false, 0).target());
        // --card-budget lower still wins; one higher does not undo the margin.
        let f = figures_of(7300 * MB, 0, 6000 * MB, true, 512 * MB);
        assert_eq!((f.budget, f.unplanned), (6000 * MB, 6000 * MB));
        let f = figures_of(7300 * MB, 0, 7200 * MB, true, 512 * MB);
        assert_eq!((f.budget, f.unplanned), (6788 * MB, 7200 * MB));
        let f = figures_of(7300 * MB, 0, 9000 * MB, true, 512 * MB);
        assert_eq!((f.budget, f.unplanned), (6788 * MB, 7300 * MB));
        // A large card: as the system says, or the launch's.
        let f = figures_of(15_000 * MB, 0, 0, false, 512 * MB);
        assert_eq!(
            (f.budget, f.unplanned, f.margin),
            (15_000 * MB, 15_000 * MB, 0)
        );
        let f = figures_of(15_000 * MB, 0, 8192 * MB, false, 512 * MB);
        assert_eq!((f.budget, f.unplanned), (8192 * MB, 8192 * MB));
    }

    #[test]
    fn the_use_is_over_the_budget_before_the_margin_not_the_planned_one() {
        // An 8 GB card at 6,900 MB of a 7,300 MB budget: over the planned
        // 6,788 MB, not over the budget the account's line shows.
        assert!(!figures_of(7300 * MB, 6900 * MB, 0, true, 512 * MB).over_budget());
        assert!(!figures_of(7300 * MB, 7300 * MB, 0, true, 512 * MB).over_budget());
        assert!(figures_of(7300 * MB, 7301 * MB, 0, true, 512 * MB).over_budget());
        // A lower --card-budget still makes a large card show it as a small
        // one would.
        assert!(figures_of(15_000 * MB, 6001 * MB, 6000 * MB, false, 512 * MB).over_budget());
        assert!(!figures_of(15_000 * MB, 6000 * MB, 6000 * MB, false, 512 * MB).over_budget());
    }

    #[test]
    fn before_the_margin_is_the_launchs_lower_budget_where_it_asked_for_one() {
        // --card-budget 6000 on a 15,000 MB card: the target of 6,000 MB.
        let f = figures_of(15_000 * MB, 0, 6000 * MB, false, 512 * MB);
        assert_eq!(
            f.before_margin().target(),
            figures_of(6000 * MB, 0, 0, false, 0).target()
        );
        // --card-budget 7000 on an 8 GB card's 7,300: 7,000, neither the
        // system's 7,300 nor the planned 6,788.
        let f = figures_of(7300 * MB, 0, 7000 * MB, true, 512 * MB);
        assert_eq!(
            (f.before_margin().budget, f.before_margin().margin),
            (7000 * MB, 0)
        );
    }

    #[test]
    fn a_margin_over_the_budget_leaves_it_or_takes_it_to_the_floor() {
        // LEONIDA_VRAM_MARGIN_MB=2048 on budgets at or under it: they stay.
        assert_eq!(planned(1500 * MB, true, 2048 * MB), 1500 * MB);
        assert_eq!(planned(2047 * MB, true, 2048 * MB), 2047 * MB);
        // On one over it but under the floor plus the margin: the floor.
        assert_eq!(planned(3000 * MB, true, 2048 * MB), 2048 * MB);
    }

    #[test]
    fn the_margin_is_in_mib() {
        assert_eq!(margin_bytes(None), 512 << 20);
        assert_eq!(margin_bytes(Some("1")), 1 << 20);
        assert_eq!(margin_bytes(Some("2048")), 2048 << 20);
        assert_eq!(margin_bytes(Some("off")), 0);
    }

    #[test]
    fn the_lines_reason_takes_figures_built_by_hand() {
        // More margin than budget, which `figures_of` never gives: no
        // overflow, and the reason is the margin.
        let f = Figures {
            budget: 0,
            unplanned: 100 * MB,
            system: 100 * MB,
            margin: 200 * MB,
            used: 0,
        };
        assert_eq!(
            budget_why(&f),
            " (the system's 100 MB less a small card's margin)"
        );
    }

    #[test]
    fn small_cards_are_planned_under_their_budget() {
        // RTX 4050 Laptop 6 GB (Darner's reading): 5,116 MB less 512.
        assert_eq!(planned(5116 * MB, true, 512 * MB), 4604 * MB);
        // An 8 GB card's budget of some 7.2 GB.
        assert_eq!(planned(7300 * MB, true, 512 * MB), 6788 * MB);
        // A small card whose budget rose to 7,800 MB keeps its margin.
        assert_eq!(planned(7800 * MB, true, 512 * MB), 7288 * MB);
        // Never under 2 GiB, nor over the system's.
        assert_eq!(planned(2200 * MB, true, 512 * MB), 2048 * MB);
        assert_eq!(planned(1500 * MB, true, 512 * MB), 1500 * MB);
    }

    #[test]
    fn large_cards_no_budget_and_no_margin_keep_the_systems() {
        assert_eq!(planned(15_000 * MB, false, 512 * MB), 15_000 * MB);
        // A large card whose budget fell to 7,000 MB keeps it whole.
        assert_eq!(planned(7000 * MB, false, 512 * MB), 7000 * MB);
        assert_eq!(planned(0, true, 512 * MB), 0);
        assert_eq!(planned(7300 * MB, true, 0), 7300 * MB);
    }

    #[test]
    fn a_card_is_small_with_under_9000_mib_of_its_own() {
        assert!(small_card(6 << 30));
        assert!(small_card(GB8));
        assert!(small_card(8999 * MB));
        assert!(!small_card(9000 * MB));
        // A 10 GB card as drivers report it, and a 16 GB card.
        assert!(!small_card(GB10));
        assert!(!small_card(GB16));
        // Its memory not known: no margin.
        assert!(!small_card(0));
    }

    #[test]
    fn whether_a_card_is_small_is_decided_once_at_its_first_budget() {
        let decided = OnceLock::new();
        // No budget yet decides nothing, and does not ask the card's memory.
        assert!(!small_at(&decided, 0, || unreachable!(), 512 * MB));
        assert!(small_at(&decided, 7300 * MB, || GB8, 512 * MB));
        // Later budgets, or a larger card's figure, change nothing.
        assert!(small_at(&decided, 7800 * MB, || GB16, 512 * MB));
        let decided = OnceLock::new();
        assert!(!small_at(&decided, 9400 * MB, || GB10, 512 * MB));
        assert!(!small_at(&decided, 7000 * MB, || GB8, 512 * MB));
    }

    #[test]
    fn a_card_is_small_by_its_own_memory_whatever_budget_the_system_gives() {
        // An 8 GB card whose first budget is at or over 7,680 MiB is small.
        assert!(small_at(&OnceLock::new(), 7680 * MB, || GB8, 512 * MB));
        assert!(small_at(&OnceLock::new(), 7900 * MB, || GB8, 512 * MB));
        // A card whose own memory is not known is not.
        assert!(!small_at(&OnceLock::new(), 7300 * MB, || 0, 512 * MB));
        // The margin then comes off each budget the system gives, up or
        // down: the planned budget follows it by the same steps.
        for system in [7900, 7680, 7300, 6100] {
            let f = figures_of(system * MB, 0, 0, true, 512 * MB);
            assert_eq!((f.budget, f.margin), ((system - 512) * MB, 512 * MB));
        }
    }

    #[test]
    fn the_log_says_a_card_is_not_small_by_its_own_memory() {
        assert_eq!(
            margin_said(9400 * MB, GB10, false, 512 * MB),
            "card memory margin: none, not a small card (the system's budget is 9400 MB, the card's own memory \
             10040 MB; LEONIDA_VRAM_MARGIN_MB is for cards with under 9000 MB of their own)"
        );
        assert_eq!(
            margin_said(7300 * MB, 0, false, 512 * MB),
            "card memory margin: none, the card's own memory is not known (the system's budget is 7300 MB)"
        );
    }

    #[test]
    fn the_margin_is_512_mb_unless_set_and_at_most_2048() {
        assert_eq!(margin_mb(None), 512);
        assert_eq!(margin_mb(Some("x")), 512);
        assert_eq!(margin_mb(Some("-1")), 512);
        assert_eq!(margin_mb(Some(" 256 ")), 256);
        assert_eq!(margin_mb(Some("0")), 0);
        assert_eq!(margin_mb(Some(" Off ")), 0);
        assert_eq!(margin_mb(Some("9000")), 2048);
    }

    #[test]
    fn every_off_word_turns_the_margin_off() {
        // The off words other switches take, in any case.
        for off in ["0", "off", "false", "no", " OFF ", "False", " no "] {
            assert_eq!(margin_mb(Some(off)), 0, "{off:?}");
        }
        // An on word is not a number, and empty is as unset: the default.
        assert_eq!(margin_mb(Some("on")), 512);
        assert_eq!(margin_mb(Some("")), 512);
        assert_eq!(margin_mb(Some("  ")), 512);
        // `1` is a number: a 1 MiB margin, not "on".
        assert_eq!(margin_mb(Some("1")), 1);
    }

    #[test]
    fn the_log_says_the_margin_or_why_there_is_none() {
        assert_eq!(
            margin_said(7300 * MB, GB8, true, 512 * MB),
            "card memory margin: 512 MB taken from the system's budget of 7300 MB, the layer plans with 6788 MB \
             unless --card-budget is lower (LEONIDA_VRAM_MARGIN_MB, 512 by default on a small card, 0 turns it \
             off)"
        );
        assert!(
            margin_said(15_000 * MB, GB16, false, 512 * MB).starts_with(
                "card memory margin: none, not a small card (the system's budget is 15000 MB, the card's own \
                 memory 16384 MB;"
            )
        );
        assert!(
            margin_said(7300 * MB, GB8, true, 0)
                .starts_with("card memory margin: none, turned off")
        );
        assert!(
            margin_said(2000 * MB, 3 << 30, true, 512 * MB)
                .starts_with("card memory margin: none, the system's budget of 2000 MB is at")
        );
    }

    /// Asked down for something larger, the layer aims for that and no less, and for no
    /// more than it did.
    #[test]
    fn an_aim_brings_the_target_down_to_it_and_never_up() {
        let own = figures_of(7_189 * MB, 6_602 * MB, 0, true, 512 * MB);
        assert_eq!(own.target() / MB, 6_259);
        for most in [6_200, 5_556, 3_000, 1_000] {
            let f = own.aimed(most * MB);
            assert!(f.target().abs_diff(most * MB) <= MB, "{most}: {}", f.target() / MB);
            assert_eq!((f.unplanned, f.system, f.margin, f.used), (own.unplanned, own.system, own.margin, own.used));
        }
        assert_eq!([6_300 * MB, u64::MAX].map(|most| own.aimed(most).target()), [own.target(); 2]);
    }

    #[test]
    fn the_line_says_why_the_budget_is_not_the_systems() {
        let f = |budget: u64, system: u64, margin: u64| Figures {
            budget,
            unplanned: system,
            system,
            margin,
            used: 0,
        };
        assert_eq!(budget_why(&f(7300 * MB, 7300 * MB, 0)), "");
        assert_eq!(
            budget_why(&f(6788 * MB, 7300 * MB, 512 * MB)),
            " (the system's 7300 MB less a small card's margin)"
        );
        assert_eq!(
            budget_why(&f(6000 * MB, 7300 * MB, 512 * MB)),
            " (--card-budget)"
        );
        assert_eq!(
            budget_why(&f(8192 * MB, 15_000 * MB, 0)),
            " (--card-budget)"
        );
        // From the figures themselves: the launch's lower budget, or the margin.
        assert_eq!(
            budget_why(&figures_of(7300 * MB, 0, 6000 * MB, true, 512 * MB)),
            " (--card-budget)"
        );
        assert_eq!(
            budget_why(&figures_of(7300 * MB, 0, 7200 * MB, true, 512 * MB)),
            " (the system's 7300 MB less a small card's margin)"
        );
    }
}

#[cfg(test)]
mod share_tests {
    use super::{SHARE_UNDER, figures_of, share_line, shares, shares_under};

    #[test]
    fn the_alias_pool_shares_by_the_budget_before_a_small_cards_margin() {
        const MB: u64 = 1 << 20;
        // A card small by its own memory with a budget of 10,400 MB (an
        // integrated one can have it): planned 9,888 MB, under the line,
        // but 10,400 before the margin, as before it, is not.
        assert!(!shares(&figures_of(10_400 * MB, 0, 0, true, 512 * MB)));
        assert!(shares(&figures_of(10_200 * MB, 0, 0, true, 512 * MB)));
        // A lower --card-budget still decides where it is under the line.
        let launch = figures_of(15_000 * MB, 0, 8192 * MB, false, 512 * MB);
        assert!(shares(&launch));
    }

    #[test]
    fn the_alias_pool_is_shared_under_a_budget_of_10_gib() {
        assert_eq!(SHARE_UNDER, 10 << 30);
        // Under 10 GiB, by a byte too; a budget of 10 GiB or more keeps a
        // host copy each, as a card of 12 or 16 GB does.
        let shares_under = |budget| shares_under(budget, SHARE_UNDER, || unreachable!("not asked"));
        assert!(shares_under(6 << 30));
        assert!(shares_under(8 << 30));
        assert!(shares_under((10 << 30) - 1));
        assert!(!shares_under(10 << 30));
        assert!(!shares_under(12 << 30));
        assert!(!shares_under(16 << 30));
    }

    #[test]
    fn a_line_said_further_up_is_for_the_hosts_that_lay_the_pool_out_in_tiles() {
        const GB: u64 = 1 << 30;
        // A card of 12 GB: Windows gives it some 11,226 MB.
        let budget = 11_226 << 20;
        assert!(shares_under(budget, 12 * GB, || true));
        assert!(!shares_under(budget, 12 * GB, || false));
        assert!(shares_under(7 * GB, 12 * GB, || unreachable!("shared whichever the layout")));
        assert!(!shares_under(12 * GB, 12 * GB, || true));
        for (said, gb) in [(None, 13), (Some(""), 13), (Some(" 12 "), 12), (Some("10"), 10), (Some("24"), 24), (Some("9"), 13), (Some("25"), 13), (Some("on"), 13)] {
            assert_eq!(share_line(said, 0), gb * GB, "{said:?}");
        }
    }

    /// A limit of 12 GB leaves the title 10,752 MB with other programs beside it, over the line: with a copy each its
    /// pool of targets takes 2,649 MB more at 4K. Under such a limit it is shared where it is laid out in tiles, and so it
    /// is on a card of 12 GB without one; a larger card has what it had.
    #[test]
    fn under_a_limit_of_12_gb_the_alias_pool_is_shared_in_tiles() {
        const MB: u64 = 1 << 20;
        let shared = |title: u64, limit: u64, tiles: bool| shares_under(title * MB, share_line(None, limit * MB), || tiles);
        for (limit, title) in [(12_288, 10_752), (12_288, 11_264), (12_288, 12_288), (11_776, 10_304)] {
            assert!(shared(title, limit, true), "{title} of {limit}");
            assert!(!shared(title, limit, false), "{title} of {limit}: laid out in another way, as it was");
        }
        assert!(shared(8_960, 10_240, false) && shared(7_168, 8_192, false), "under 10 GB in any layout");
        for title in [10_240, 10_752, 11_226] {
            assert!(shared(title, 0, true) && !shared(title, 0, false), "{title}, a card of 12 GB without a limit");
        }
        for title in [13_312, 14_336, 23_554] {
            assert!(!shared(title, 0, true), "{title} without a limit");
        }
        assert!(!shared(14_336, 16_384, true) && !shared(13_312, 13_313, true), "a larger limit is as none");
        assert_eq!([Some("10"), Some("24")].map(|said| share_line(said, 12_288 * MB)), [10 << 30, 24 << 30]);
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use super::*;

    #[test]
    fn alias_share_override_accepts_switch_words_and_whitespace() {
        for on in ["1", "true", "TRUE", "on", " yes ", " 1 "] {
            assert_eq!(parse_alias_share_override(Some(OsStr::new(on))), Some(true), "{on:?}");
        }
        for off in ["0", "false", "FALSE", "off", " no ", " 0 "] {
            assert_eq!(parse_alias_share_override(Some(OsStr::new(off))), Some(false), "{off:?}");
        }
        for auto in [None, Some(""), Some("   "), Some("auto"), Some("maybe")] {
            assert_eq!(parse_alias_share_override(auto.map(OsStr::new)), None, "{auto:?}");
        }
    }
}

#[cfg(test)]
mod per_thread_tests {
    use super::{HELD, still_held};
    use std::time::Instant;

    #[test]
    fn a_kept_look_holds_for_its_frame_and_under_held_only() {
        let at = Instant::now();
        assert!(!still_held(7, None, 7, at));
        assert!(still_held(7, Some(at), 7, at));
        assert!(still_held(7, Some(at), 7, at + HELD / 2));
        assert!(!still_held(7, Some(at), 7, at + HELD));
        assert!(!still_held(7, Some(at), 8, at));
        // A clock read before the look (another thread's) still holds.
        assert!(still_held(7, Some(at + HELD), 7, at));
    }
}
