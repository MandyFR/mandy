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
//! goes by the system's, and the title's automatic stream budget goes by
//! the card's own memory, so a large card gets none.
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
//!   ([`may_place`], asked when a copy is made; on a card under a 10 GiB
//!   budget, sooner while frame generation or DLSS NR runs, [`fg_room`]);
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

/// The budget the launch asked for, in bytes; 0: the system's.
static ASKED: AtomicU64 = AtomicU64::new(0);

/// The launch names a budget of the card's memory (`leonida run
/// --card-budget`), in bytes: it takes the place of the system's (less a
/// small card's margin, [`planned`]) where it is lower. Call before the
/// title runs.
pub fn ask(budget: Option<u64>) {
    ASKED.store(budget.unwrap_or(0), Relaxed);
    if let Some(b) = budget {
        tracing::info!(
            "card memory: budget {} MB (--card-budget); the lower of it and the system's (less a small card's margin) \
             holds",
            b >> 20
        );
    }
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
    mb_or_default(given, 512)
}

/// A number of MiB in a variable's text `given`, trimmed: 0 for `0`, `off`,
/// `false` or `no` (any case); a number, at most 2048; `default` when unset,
/// empty or not a number.
fn mb_or_default(given: Option<&str>, default: u64) -> u64 {
    let Some(v) = given.map(str::trim) else {
        return default;
    };
    let off = ["off", "false", "no"];
    if off.iter().any(|w| v.eq_ignore_ascii_case(w)) {
        return 0;
    }
    v.parse::<u64>().unwrap_or(default).min(2048)
}

/// Whether a card with `physical` bytes of dedicated memory is small: under
/// [`LARGE_CARD_MEMORY`]. Not known (0): not small, no margin.
fn small_card(physical: u64) -> bool {
    physical != 0 && physical < LARGE_CARD_MEMORY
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
    // Before the look is kept: a later caller with a host gets its own.
    let Some(host) = crate::host::host_if_initialized() else {
        return (None, 0);
    };
    let frame = crate::frame::current();
    let mut l = LOOK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if l.at.is_some_and(|at| l.frame == frame && at.elapsed() < HELD) {
        return (l.figures, l.heaps);
    }
    let asked = ASKED.load(Relaxed);
    l.figures = host.video_memory().map(|[system, used, ..]| {
        figures_of(
            system,
            used,
            asked,
            small(system, || host.adapter_memory()),
            margin(),
        )
    });
    l.heaps = crate::texheap::bytes().map_or(0, |[heaps, _]| heaps);
    if let Some(f) = &l.figures {
        fg_room_now(f);
    }
    PLACED_SINCE.store(0, Relaxed);
    (l.frame, l.at) = (frame, Some(Instant::now()));
    add(LOOKS, 1);
    if l.figures.is_some_and(|f| f.used > f.target()) {
        add(LOOKS_OVER, 1);
    }
    (l.figures, l.heaps)
}

/// The card's memory as the layer goes by it this frame; `None`: the
/// system reports no figures.
pub(crate) fn figures() -> Option<Figures> {
    look().0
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
pub(crate) fn may_grow(bytes: u64) -> bool {
    let (Some(f), at_look) = look() else { return true };
    let grown = crate::texheap::bytes().map_or(0, |[heaps, _]| heaps.saturating_sub(at_look));
    f.used + grown + bytes <= f.target()
}

/// Whether a copy of title memory of `bytes` may be made in the card's
/// memory instead of the PC's (`crate::shadow`): with it the use stays
/// under [`placement_cap`], four fifths of the budget less the room kept
/// for frame generation ([`fg_room_now`]). Copies are made as the world
/// loads, before its textures and targets are on the card: the fifth is
/// theirs. With no figures, it may. What was allowed since the frame's look
/// is counted with the use: a load makes many copies between two looks.
pub(crate) fn may_place(bytes: u64) -> bool {
    may_place_by(figures(), &PLACED_SINCE, &FG_ROOM_NOW, bytes)
}

/// [`may_place`] by the figures `f` (none: it may), with what was allowed
/// since the look in `placed`, which a copy allowed adds to, and the room
/// the look left in `room`.
fn may_place_by(f: Option<Figures>, placed: &AtomicU64, room: &AtomicU64, bytes: u64) -> bool {
    let Some(f) = f else { return true };
    let may = fits_placed(&f, placed.load(Relaxed), bytes, room.load(Relaxed));
    if may {
        placed.fetch_add(bytes, Relaxed);
    }
    may
}

/// Whether `bytes` more of copies fit in the card's memory by `f`, with
/// `placed` allowed since the look and `room` kept ([`placement_cap`]).
fn fits_placed(f: &Figures, placed: u64, bytes: u64, room: u64) -> bool {
    f.used.saturating_add(placed).saturating_add(bytes) <= placement_cap(f.budget, room)
}

/// The use the copies placed in the card's memory may bring the card's to:
/// four fifths of `budget`, less `room` ([`fg_room_now`]). Past it a copy is
/// placed in the PC's memory, which costs reads over the bus.
fn placement_cap(budget: u64, room: u64) -> u64 {
    (budget / 10 * 8).saturating_sub(room)
}

/// The room in bytes kept out of [`placement_cap`] while frame generation or
/// DLSS NR runs ([`fg_running`]), on a card whose budget before a small
/// card's margin ([`Figures::unplanned`]: the system's, or `--card-budget`
/// where lower) was under [`SHARE_UNDER`] at the run's first figures
/// ([`under_line_at`]): `LEONIDA_FG_CARD_ROOM_MB` in MiB ([`fg_room_mb`]),
/// 512 when unset. Other cards keep the cap as it was, whatever the variable
/// says. On by default; kept or taken back by what a run on an 8 GB card
/// with frame generation measures (none yet).
///
/// What frame generation takes on the card is in the system's count of the
/// use: what NGX, Streamline, AMD's or Intel's runtime make for themselves
/// in no pool of ours, the layer's own generator (MVFG) and our input copies
/// in the frame generation pool. The copies' cap weighs neither apart, and
/// copies made while it runs would leave it no room under the budget. They
/// then go to the PC's memory sooner, and the card keeps that room for it.
/// An estimate, not a measurement: the 2.0.3 log of an RTX 3070 8 GB at
/// 1440p with DLSS-G (Streamline) held the card some 650 MB over its target.
///
/// The cap's room for the upscaler and frame generation is adapted from
/// skuza-oss/vodka 0585b40 (GPL-3.0-or-later), `UPSCALER_ROOM` and
/// `placement_cap` in `crates/larp-gpu/src/cardmem.rs`: the 512 MB and the
/// line at the alias pool's 10 GiB are theirs. Written here: the generators
/// asked (DLSS, FSR, MVFG, DittoSR, Streamline's DLSS-G, XeFG) and DLSS NR in
/// place of their Ray Reconstruction, which this layer has not, the switch,
/// the line decided once a run, the room taken once a look and the log lines.
fn fg_room() -> u64 {
    static BYTES: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *BYTES.get_or_init(|| fg_room_mb(std::env::var("LEONIDA_FG_CARD_ROOM_MB").ok().as_deref()) << 20)
}

/// [`fg_room`]'s value in MiB for the variable's text `given`, read as
/// [`margin_mb`] reads its own: 0 for `0`, `off`, `false` or `no`; a number
/// of MiB, at most 2048; 512 when unset, empty or not a number.
fn fg_room_mb(given: Option<&str>) -> u64 {
    mb_or_default(given, 512)
}

/// Whether frame generation (any generator) or DLSS NR has its memory on
/// the card now: one of ours generates, Streamline's DLSS-G or XeFG is in
/// with the menu's frame generation on (DLSS-G is off on loading screens
/// and keeps its memory), or DLSS NR evaluates.
fn fg_running() -> bool {
    crate::dlssfg::generated_each() > 0
        || crate::slfg::generating()
        || crate::xefg::generating()
        || crate::dlssnr::running()
}

/// Whether the room is for this card ([`fg_room`]), kept in `decided`:
/// decided once, at the run's first figures `f`, by its budget before a
/// small card's margin. The budget moves while the title runs (a large
/// card's fell by some 900 MB with the first world frame,
/// `Host::video_memory`): a 12 GB card is not taken for one under the line
/// when it does, nor the room given and taken back with it.
fn under_line_at(decided: &std::sync::OnceLock<bool>, f: &Figures) -> bool {
    *decided.get_or_init(|| f.unplanned < SHARE_UNDER)
}

/// The room [`placement_cap`] keeps on a card `under_line`
/// ([`under_line_at`]), with frame generation or DLSS NR `running` and a
/// room of `room` bytes asked: `room`, or none.
fn fg_room_for(under_line: bool, running: bool, room: u64) -> u64 {
    if running && under_line { room } else { 0 }
}

/// The room [`may_place`] keeps out of the cap until the next look, in bytes
/// ([`fg_room_now`]).
static FG_ROOM_NOW: AtomicU64 = AtomicU64::new(0);

/// Whether the room is for this card ([`under_line_at`]).
static FG_ROOM_LINE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

/// At each look with figures `f`: the room the copies' cap keeps for frame
/// generation now, held for [`may_place`] until the next look, and an INFO
/// line when it comes or goes.
fn fg_room_now(f: &Figures) {
    if let Some(said) = fg_room_step(&FG_ROOM_NOW, &FG_ROOM_LINE, f, fg_running(), fg_room()) {
        tracing::info!("{said}");
    }
}

/// [`fg_room_now`] with its room kept in `now` and its line in `line`, for
/// frame generation `running` and `room` bytes asked: the log's line where
/// the room changed.
fn fg_room_step(
    now: &AtomicU64,
    line: &std::sync::OnceLock<bool>,
    f: &Figures,
    running: bool,
    room: u64,
) -> Option<String> {
    let room = fg_room_for(under_line_at(line, f), running, room);
    let before = now.swap(room, Relaxed);
    (before != room).then(|| fg_room_said(f.budget, before, room))
}

/// The log's line when the room kept out of the copies' cap on a budget of
/// `budget` bytes goes from `before` to `after` bytes.
fn fg_room_said(budget: u64, before: u64, after: u64) -> String {
    let mb = |b: u64| b >> 20;
    let (from, to) = (mb(placement_cap(budget, before)), mb(placement_cap(budget, after)));
    if after > 0 {
        format!(
            "card memory: frame generation or DLSS NR runs, {} MB kept for it: copies placed in the card's memory up \
             to {to} MB of use instead of {from} MB (LEONIDA_FG_CARD_ROOM_MB, 512 by default under a 10 GiB budget, 0 \
             turns it off)",
            mb(after)
        )
    } else {
        format!(
            "card memory: frame generation and DLSS NR stopped, no room kept for them: copies placed in the card's \
             memory up to {to} MB of use instead of {from} MB"
        )
    }
}

/// Whether the host copies of the title's alias pool share memory as the
/// title's resources share pages (`crate::poolheap`): on a card whose
/// budget before a small card's margin is under [`SHARE_UNDER`]
/// ([`shares`]). Sharing saves memory and nothing else, so a card with room
/// keeps a host copy of its own for each resource.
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
    shares_under(f.unplanned)
}

/// Parses `LEONIDA_ALIAS_SHARE` using the shared switch words (case-insensitive,
/// surrounding whitespace ignored). Blank or unrecognised values return `None`
/// so the automatic `< 10 GiB` budget rule applies.
fn parse_alias_share_override(value: Option<&std::ffi::OsStr>) -> Option<bool> {
    match leonida_core::switch::word_in("LEONIDA_ALIAS_SHARE", value, &["1", "true", "on", "yes", "0", "false", "off", "no"]) {
        Some("1" | "true" | "on" | "yes") => Some(true),
        Some("0" | "false" | "off" | "no") => Some(false),
        _ => None,
    }
}

/// Whether a card of `budget` bytes (the system's budget for the process)
/// shares the alias pool's host copies: under [`SHARE_UNDER`].
fn shares_under(budget: u64) -> bool {
    budget < SHARE_UNDER
}

/// The budget under which the alias pool's host copies share memory
/// ([`share_pool`]): as a Series S, with a host copy each, the layer held
/// 9.4 to 9.7 GB on the card. (The system's budget is under the card's
/// size: a card of 10 GB has about 9.)
const SHARE_UNDER: u64 = 10 << 30;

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
const COUNTS: usize = 9;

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
         placed {} on 4 KiB, {} MB less than at 64 KiB",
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
    )
}

/// Why the line's budget is not the system's: the launch's, or a small
/// card's margin; nothing where it is the system's.
fn budget_why(f: &Figures) -> String {
    if f.budget < f.system.saturating_sub(f.margin) {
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

#[cfg(test)]
mod margin_tests {
    use super::{
        Figures, budget_why, figures_of, margin_bytes, margin_mb, margin_said, planned, small_at,
        small_card,
    };
    use std::sync::OnceLock;
    const MB: u64 = 1 << 20;
    /// The dedicated memory of an 8 GB card, of a 10 GB one as drivers
    /// report it (a little under), and of a 16 GB card.
    const GB8: u64 = 8 << 30;
    const GB10: u64 = 10_040 * MB;
    const GB16: u64 = 16 << 30;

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
    use super::{SHARE_UNDER, figures_of, shares, shares_under};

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
        assert!(shares_under(6 << 30));
        assert!(shares_under(8 << 30));
        assert!(shares_under((10 << 30) - 1));
        assert!(!shares_under(10 << 30));
        assert!(!shares_under(12 << 30));
        assert!(!shares_under(16 << 30));
    }
}

#[cfg(test)]
mod fg_room_tests {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    use super::{
        SHARE_UNDER, fg_room_for, fg_room_mb, fg_room_said, fg_room_step, figures_of, fits_placed, may_place_by,
        placement_cap, under_line_at,
    };
    const MB: u64 = 1 << 20;
    const ROOM: u64 = 512 * MB;

    #[test]
    fn a_card_under_10_gib_with_frame_generation_places_512_mb_less() {
        // An 8 GB card's budget of 6,800 MB, planned at 6,288 (the margin).
        let f = figures_of(6800 * MB, 0, 0, true, 512 * MB);
        let room = fg_room_for(under_line_at(&OnceLock::new(), &f), true, ROOM);
        assert_eq!(room, ROOM);
        assert_eq!(placement_cap(f.budget, 0) - placement_cap(f.budget, room), ROOM);
        // A copy that fits under four fifths but eats the room is refused.
        let cap = placement_cap(f.budget, 0);
        let f = figures_of(6800 * MB, cap - ROOM, 0, true, 512 * MB);
        assert!(fits_placed(&f, 0, 1, 0));
        assert!(!fits_placed(&f, 0, 1, room));
        // What was placed since the look counts too.
        let f = figures_of(6800 * MB, cap - ROOM - 64 * MB, 0, true, 512 * MB);
        assert!(fits_placed(&f, 0, 64 * MB, room));
        assert!(!fits_placed(&f, 32 * MB, 64 * MB, room));
    }

    #[test]
    fn without_frame_generation_the_cap_is_as_before() {
        let f = figures_of(6800 * MB, 0, 0, true, 512 * MB);
        assert_eq!(fg_room_for(true, false, ROOM), 0);
        assert_eq!(placement_cap(f.budget, 0), f.budget / 10 * 8);
        let f = figures_of(6800 * MB, f.budget / 10 * 8 - MB, 0, true, 512 * MB);
        assert!(fits_placed(&f, 0, MB, fg_room_for(true, false, ROOM)));
        assert!(!fits_placed(&f, 0, MB + 1, fg_room_for(true, false, ROOM)));
    }

    #[test]
    fn a_card_at_10_gib_or_more_keeps_its_cap_with_frame_generation() {
        // By the budget before a small card's margin: 10 GiB and over, none.
        for system in [SHARE_UNDER, 11_242 * MB, 15_000 * MB, 23_000 * MB] {
            let f = figures_of(system, 0, 0, false, 512 * MB);
            assert!(!under_line_at(&OnceLock::new(), &f), "budget {} MB", system >> 20);
            assert_eq!(fg_room_for(false, true, ROOM), 0);
        }
        // A 10 GB card's budget, some 9.4 GB, is under the line: room kept.
        assert!(under_line_at(&OnceLock::new(), &figures_of(9400 * MB, 0, 0, false, 512 * MB)));
        // A large card run with a lower --card-budget behaves as a small one.
        assert!(under_line_at(&OnceLock::new(), &figures_of(15_000 * MB, 0, 8192 * MB, false, 512 * MB)));
    }

    #[test]
    fn the_line_is_decided_once_at_the_first_figures() {
        // A 12 GB card whose budget falls under 10 GiB as the world loads
        // stays over the line; an 8 GB card whose budget rises stays under.
        let line = OnceLock::new();
        assert!(!under_line_at(&line, &figures_of(11_242 * MB, 0, 0, false, 512 * MB)));
        assert!(!under_line_at(&line, &figures_of(9_800 * MB, 0, 0, false, 512 * MB)));
        let line = OnceLock::new();
        assert!(under_line_at(&line, &figures_of(6800 * MB, 0, 0, true, 512 * MB)));
        assert!(under_line_at(&line, &figures_of(10_400 * MB, 0, 0, true, 512 * MB)));
    }

    #[test]
    fn the_switch_at_zero_keeps_no_room() {
        assert_eq!(fg_room_mb(Some("0")), 0);
        assert_eq!(fg_room_mb(Some(" off ")), 0);
        let f = figures_of(6800 * MB, 0, 0, true, 512 * MB);
        let room = fg_room_for(true, true, fg_room_mb(Some("0")) << 20);
        assert_eq!(room, 0);
        assert_eq!(placement_cap(f.budget, room), f.budget / 10 * 8);
    }

    #[test]
    fn the_switch_is_512_mib_unless_set_and_at_most_2048() {
        assert_eq!(fg_room_mb(None), 512);
        assert_eq!(fg_room_mb(Some("")), 512);
        assert_eq!(fg_room_mb(Some("x")), 512);
        assert_eq!(fg_room_mb(Some(" 256 ")), 256);
        assert_eq!(fg_room_mb(Some("9000")), 2048);
    }

    #[test]
    fn a_look_sets_the_room_may_place_goes_by() {
        // The look's step and the placement's check, with their own state.
        let (now, line, placed) = (AtomicU64::new(0), OnceLock::new(), AtomicU64::new(0));
        let f = figures_of(6800 * MB, 0, 0, true, 512 * MB);
        let cap = placement_cap(f.budget, 0);
        let f = figures_of(6800 * MB, cap - ROOM, 0, true, 512 * MB);
        // Before frame generation: the whole four fifths.
        assert_eq!(fg_room_step(&now, &line, &f, false, ROOM), None);
        assert!(may_place_by(Some(f), &placed, &now, MB));
        assert_eq!(placed.load(Relaxed), MB);
        placed.store(0, Relaxed);
        // It starts: one line, and the room is kept until it stops.
        assert!(fg_room_step(&now, &line, &f, true, ROOM).is_some_and(|s| s.contains("512 MB kept")));
        assert_eq!(now.load(Relaxed), ROOM);
        assert!(!may_place_by(Some(f), &placed, &now, MB));
        assert_eq!(placed.load(Relaxed), 0, "a refused copy is not counted");
        assert_eq!(fg_room_step(&now, &line, &f, true, ROOM), None, "said once");
        // It stops: one line, the cap as before.
        assert!(fg_room_step(&now, &line, &f, false, ROOM).is_some_and(|s| s.contains("stopped")));
        assert!(may_place_by(Some(f), &placed, &now, MB));
        // No figures: a copy may be placed, as before.
        assert!(may_place_by(None, &placed, &now, u64::MAX));
    }

    #[test]
    fn the_log_says_the_cap_before_and_after() {
        // A budget of 6,288 MB: four fifths are 5,030 MB.
        let budget = 6288 * MB;
        assert_eq!(
            fg_room_said(budget, 0, ROOM),
            "card memory: frame generation or DLSS NR runs, 512 MB kept for it: copies placed in the card's memory \
             up to 4518 MB of use instead of 5030 MB (LEONIDA_FG_CARD_ROOM_MB, 512 by default under a 10 GiB \
             budget, 0 turns it off)"
        );
        assert_eq!(
            fg_room_said(budget, ROOM, 0),
            "card memory: frame generation and DLSS NR stopped, no room kept for them: copies placed in the card's \
             memory up to 5030 MB of use instead of 4518 MB"
        );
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
