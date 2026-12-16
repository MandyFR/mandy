//! Title memory in card memory the CPU maps (`LEONIDA_TITLE_REBAR`): the
//! address side only. Nothing of the title's memory moves here, and with
//! the switch unset nothing here runs but [`classes`].
//!
//! The title's GPU addresses are CPU addresses. For a range of title
//! memory to *be* a card resource (a `D3D12_HEAP_TYPE_GPU_UPLOAD` heap the
//! CPU maps over the bus), the mapping must lie where the title's memory
//! may lie: at or above 4 GiB, ending at or under 2^40, on a 2 MiB line.
//! D3D12 has no way to ask for an address: `Map` returns one. So the
//! address is steered from outside. The free stretches of the process's
//! address space the mapping must not take are reserved (held) for the
//! length of the call that assigns the address, then released:
//!
//! - [`Mode::Loose`] first: only what lies outside the window is held, and
//!   every free stretch inside it stays whole. Other threads' allocations
//!   then still succeed (they land in the window).
//! - [`Mode::Tight`] if the loose landing is off the 2 MiB line: the
//!   target is the highest fit in the window (a landing leaves the
//!   process's searches starting there, and the highest leaves the least
//!   of the window above it); what lies under it in its stretch is held so
//!   that what is left starts on the line, and every other stretch that
//!   could take the size is held. [`Want::slack`] free
//!   addresses are always left after the target: a mapping may take more
//!   address space than its size. **While tight holds stand, an allocation
//!   of about the size or more by any other thread fails (it does not
//!   wait), and a failed allocation ends a Rust thread's process.**
//!
//! A landing is judged by where it is ([`landing`]), not by whether it is
//! the planned address.
//!
//! `LEONIDA_TITLE_REBAR=probe` makes one such mapping at the start, of the
//! size the title's write-combined heap has, says where it landed, and
//! releases it ([`probe_at_start`]). That is the moment a later stage
//! would make the real mapping: before the title starts, to be handed out
//! when the title reserves its heap (the size is ours, not the title's).
//! The probe creates the host device earlier than a start without it
//! does, so a run with the probe is never a measured run.
//!
//! Where the system's base-less searches start decides what a steering
//! costs ([`search_start`]). In a fresh process they start hundreds of GiB
//! above the window (119 to 2,015 GiB above 2^40 in 200 test processes on
//! one PC), and the first steering makes the system search downward from
//! there: seconds, with every other thread's base-less reservation
//! waiting. Before steering, the probe tries to move that start down
//! cheaply ([`walk_down`]). On the one PC measured this has never moved it,
//! and the steering is then made anyway, the slow way, once
//! ([`limit_after`], [`DOWN_COLD_MOST`]). A steered landing leaves the
//! searches starting in the window, so what is free from the lowest
//! landing to the window's end stays reserved for the run ([`plug_after`],
//! [`Plug`]): later reservations of the process then land at or above the
//! window's end (not where they landed before the steering).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows_sys::Win32::System::Memory::{
    MEM_FREE, MEM_RELEASE, MEM_RESERVE, MEMORY_BASIC_INFORMATION, PAGE_NOACCESS, VirtualAlloc, VirtualFree,
    VirtualQuery,
};

/// Address space is given out on 64 KiB lines.
pub const GRAIN: usize = 64 << 10;
/// The smallest mapping worth steering.
pub const LEAST: usize = 64 << 20;
/// More holds than this: the address space is too cut up, no plan.
pub const HOLDS_MOST: usize = 4096;
/// Free addresses left after a tight target unless the caller says
/// otherwise, for a mapping that takes more address space than its size.
pub const SLACK: usize = 64 << 20;
/// How long the probe's holds may stand. Past it they are released while
/// the call under them still runs ([`attempt`]); the mapping then lands
/// where it may, and the probe line says so. A design figure, not a
/// measured one. It cannot shorten the system's own search for addresses:
/// a release waits for that search to end (measured); [`Want::down_most`]
/// keeps the holds out of a long one.
pub const HOLD_MOST: Duration = Duration::from_secs(1);
/// How long holds may stand before the probe line flags them: the target for
/// a steering made in the game process.
pub const HOLD_TARGET: Duration = Duration::from_secs(1);
/// How far down from where searches start ([`search_start`]) the probe may
/// steer by default: 64 GiB, under a second by the rates measured on one PC
/// (a design figure). `LEONIDA_TITLE_REBAR=probe,slow` lifts it.
pub const DOWN_MOST: usize = 64 << 30;
/// How far down the first steering of a process may make the system search
/// when the start could not be walked down first: 2 TiB. The starts seen:
/// 119 to 2,015 GiB above the window in 200 test processes on one PC (none
/// over 2 TiB, two within 7 % of it), and 577 GiB above it in one game
/// process on a second card. No game process on the first PC has been
/// measured. A start farther above the landing than this is not steered
/// (the line says `NOT STEERED`; `slow` lifts the limit).
///
/// The cost, measured on that first PC only: 12.4 s under the holds with
/// the start 1.39 TiB above the window (a 64 MiB heap on the 3090), 2.6 to
/// 10 s in the other runs kept; by that rate about 18 s at the limit.
/// Once, before the title runs, with every other thread's base-less
/// reservation waiting; the line flags it.
pub const DOWN_COLD_MOST: usize = 2 << 40;

/// The limit on the downward search for a steering after `walk` (`None`: no
/// walk was asked), with `asked` the caller's: raised to [`DOWN_COLD_MOST`]
/// when the walk failed, so that the mapping still lands.
pub(crate) fn limit_after(walk: Option<Walk>, asked: usize) -> usize {
    match walk {
        Some(Walk::Not { .. }) => asked.max(DOWN_COLD_MOST),
        _ => asked,
    }
}

/// Which of the three calls that make the mapping the holds stand around.
/// The 3090's driver takes the address space at the heap's creation (the
/// device probe test's trace, one run): for heaps of 1 GiB to 3,840 MiB,
/// holds around that call alone landed at the planned address as holds
/// around all three did, and stood about half as long (60 against 112 ms
/// at 1 GiB, 162 against 334 ms at 3,840 MiB). The 64 MiB rows of that run
/// show nothing either way: the driver gave those heaps the addresses of
/// one it had just released. No other card or driver has been traced; on
/// one that takes the addresses at another call the mapping lands outside
/// the window, the line says so and nothing is used. `hold-all` keeps the
/// holds around all three.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Around {
    All,
    #[default]
    Heap,
    Buffer,
    Map,
}

impl Around {
    fn starts(self, call: Call) -> bool {
        matches!(
            (self, call),
            (Around::All | Around::Heap, Call::Heap) | (Around::Buffer, Call::Buffer) | (Around::Map, Call::Map)
        )
    }

    fn ends(self, call: Call) -> bool {
        matches!(
            (self, call),
            (Around::All | Around::Map, Call::Map) | (Around::Heap, Call::Heap) | (Around::Buffer, Call::Buffer)
        )
    }
}

/// Which taken buffers go to the card region (`crate::titleregion`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// Taken ring members: the buffers the CPU rewrites under the ring lock.
    Rings,
    /// Every taken buffer.
    All,
}

impl Route {
    /// The region's size: a design figure from one census run (some 14 MB of
    /// taken ring members alive; some 300 MB of taken buffers, 512 MB on
    /// 64 KiB blocks).
    pub fn region_bytes(self) -> usize {
        match self {
            Route::Rings => 64 << 20,
            Route::All => 1 << 30,
        }
    }

    /// Whether a creation predicted `kind` goes to the region.
    pub fn routes(self, kind: crate::wcheap::Kind) -> bool {
        use crate::wcheap::Kind;
        matches!((self, kind), (_, Kind::TakenRing) | (Route::All, Kind::Taken))
    }
}

/// What `LEONIDA_TITLE_REBAR` asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Classes {
    /// `probe`: one steered mapping at the start, reported and released;
    /// the plug its steering needs stays ([`plug_after`]).
    pub probe: bool,
    /// `wc`: the write-combined heap. Read, not built: nothing follows it.
    pub wc: bool,
    /// `windows`: loose windows as views. Read, not built.
    pub windows: bool,
    /// The calls the probe's holds stand around: the heap's creation unless
    /// `hold-all` (all three), `hold-buffer` or `hold-map` (that call only)
    /// says otherwise; `hold-heap` names the default.
    pub around: Around,
    /// `slow`: the probe steers however far down from where searches start
    /// its landing lies ([`DOWN_MOST`] otherwise).
    pub slow: bool,
    /// `no-walk`: no try at moving the start down before steering
    /// ([`walk_down`]), and no raised limit after it ([`limit_after`]): the
    /// first steering of a process as it was.
    pub no_walk: bool,
    /// `taken`, `taken-all`: taken buffers are made in a card region.
    pub taken: Option<Route>,
}

/// The classes `value` names: words between commas, spaces and case
/// ignored. Unset, empty, `0` and `off` name none. `Err`: the first word
/// that is not known.
pub fn parse_words(value: Option<&str>) -> Result<Classes, String> {
    let mut classes = Classes::default();
    let value = value.unwrap_or("").trim().to_ascii_lowercase();
    if matches!(value.as_str(), "" | "0" | "off") {
        return Ok(classes);
    }
    for word in value.split(',').map(str::trim).filter(|w| !w.is_empty()) {
        match word {
            "probe" => classes.probe = true,
            "wc" => classes.wc = true,
            "windows" => classes.windows = true,
            "hold-all" => classes.around = Around::All,
            "hold-heap" => classes.around = Around::Heap,
            "hold-buffer" => classes.around = Around::Buffer,
            "hold-map" => classes.around = Around::Map,
            "slow" => classes.slow = true,
            "no-walk" => classes.no_walk = true,
            "taken" => classes.taken = Some(Route::Rings),
            "taken-all" => classes.taken = Some(Route::All),
            unknown => return Err(unknown.to_owned()),
        }
    }
    Ok(classes)
}

/// [`parse_words`], with a value that holds an unknown word naming no
/// class at all: a misspelt switch must not half-apply.
pub fn parse(value: Option<&str>) -> Classes {
    parse_words(value).unwrap_or_default()
}

/// `LEONIDA_TITLE_REBAR`, read once.
pub fn classes() -> Classes {
    static CLASSES: OnceLock<Classes> = OnceLock::new();
    *CLASSES.get_or_init(|| {
        let value = std::env::var("LEONIDA_TITLE_REBAR").ok();
        let classes = match parse_words(value.as_deref()) {
            Ok(classes) => classes,
            Err(word) => {
                tracing::warn!(word, "LEONIDA_TITLE_REBAR: unknown word; the switch is off");
                Classes::default()
            }
        };
        if classes.wc || classes.windows {
            tracing::warn!("LEONIDA_TITLE_REBAR: `wc` and `windows` are not built");
        }
        classes
    })
}

/// A run of addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stretch {
    pub base: usize,
    pub len: usize,
}

impl Stretch {
    pub fn end(&self) -> usize {
        self.base + self.len
    }
}

fn span(from: usize, to: usize) -> Option<Stretch> {
    (to > from).then(|| Stretch { base: from, len: to - from })
}

/// The mapping wanted and where it may lie.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Want {
    /// Its size in bytes.
    pub size: usize,
    /// The line its first address must be on (a power of two, 64 KiB or more).
    pub align: usize,
    /// The window: no address of it under `lowest`, none at or over `end`.
    pub lowest: usize,
    pub end: usize,
    /// The largest size planned for. The caller's: how large one mapping
    /// may be is a figure per card, and the probe is what measures it.
    pub most: usize,
    /// Tight only: free addresses left after the target.
    pub slack: usize,
    /// Whether free stretches under `lowest` are held too. Off once the
    /// title runs: its 32-bit requests are served from there.
    pub hold_low: bool,
    /// The most the system's search may have to cross downward to reach the
    /// target ([`crossing`]); past it no hold is taken and nothing is made.
    /// `usize::MAX`: no limit.
    pub down_most: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Loose,
    Tight,
}

/// What to hold so that a mapping lands in the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Steer {
    pub mode: Mode,
    /// Loose: the lowest address the mapping can take that is usable.
    /// Tight: the highest.
    pub at: usize,
    /// The free stretches left unheld that can take a usable mapping.
    /// Tight: one, from `at`.
    pub open: Vec<Stretch>,
    /// What to reserve while the address is assigned.
    pub holds: Vec<Stretch>,
}

/// The plan for `want` over the free stretches `free` (ascending, apart,
/// on 64 KiB lines: [`free_stretches`]). `None`: the size is under
/// [`LEAST`] or over `want.most`, nothing in the window can take it, or
/// the holds would pass [`HOLDS_MOST`].
pub fn plan(free: &[Stretch], want: Want, mode: Mode) -> Option<Steer> {
    if want.size < LEAST
        || want.size > want.most
        || !want.align.is_power_of_two()
        || want.align < GRAIN
        || want.lowest >= want.end
    {
        return None;
    }
    // A free stretch in three parts: under the window, in it, over it.
    let parts = |f: &Stretch| {
        [
            span(f.base, f.end().min(want.lowest)),
            span(f.base.max(want.lowest), f.end().min(want.end)),
            span(f.base.max(want.end), f.end()),
        ]
    };
    // The lowest usable address in a part that lies in the window.
    let fit = |mid: Stretch| {
        let at = mid.base.checked_next_multiple_of(want.align)?;
        (at.checked_add(want.size)? <= mid.end()).then_some(at)
    };
    // The highest usable address in a part that lies in the window, the slack
    // left after it; where the slack does not fit, the lowest.
    let fit_high = |mid: Stretch| {
        let lowest = fit(mid)?;
        let high = mid.end().checked_sub(want.size)?.saturating_sub(want.slack) / want.align * want.align;
        Some(high.max(lowest))
    };
    let mut holds = Vec::new();
    let mut open = Vec::new();
    let at;
    match mode {
        Mode::Loose => {
            let mut lowest_fit = None;
            for f in free {
                let [low, mid, high] = parts(f);
                if let Some(mid) = mid
                    && let Some(at) = fit(mid)
                {
                    open.push(mid);
                    lowest_fit.get_or_insert(at);
                }
                // A part outside is held if it could take the mapping, or
                // if it touches free space inside: a mapping could start
                // or end in it.
                let outside = |part: &Stretch| mid.is_some() || part.len >= want.size;
                holds.extend(low.filter(|low| want.hold_low && outside(low)));
                holds.extend(high.filter(outside));
            }
            at = lowest_fit?;
        }
        Mode::Tight => {
            let (target, target_at) =
                free.iter().enumerate().rev().find_map(|(i, f)| Some((i, fit_high(parts(f)[1]?)?)))?;
            at = target_at;
            for (i, f) in free.iter().enumerate() {
                if i != target {
                    // Any other stretch that could take the size, whole.
                    let from = if want.hold_low { f.base } else { f.base.max(want.lowest) };
                    holds.extend(span(from, f.end()).filter(|_| f.len >= want.size));
                    continue;
                }
                let [low, mid, high] = parts(f);
                let mid = mid?;
                holds.extend(low.filter(|_| want.hold_low));
                holds.extend(span(mid.base, at));
                // Never closer to the target than the slack.
                let kept = at
                    .saturating_add(want.size)
                    .saturating_add(want.slack)
                    .checked_next_multiple_of(GRAIN)
                    .map_or(mid.end(), |kept| kept.min(mid.end()));
                holds.extend(span(kept, mid.end()));
                holds.extend(high);
                open.push(Stretch { base: at, len: kept - at });
            }
        }
    }
    (holds.len() <= HOLDS_MOST).then_some(Steer { mode, at, open, holds })
}

/// Where the system's search for a reservation with no base starts now in
/// this process: the address one of 64 KiB is given (released at once); 0
/// if it is refused.
///
/// Measured on one PC (Windows 11, `tests/titlebar_hold_cost.rs`): the
/// search goes up from a start of the process's own, chosen at random above
/// 2^40 at first, and is quick past held stretches (under a millisecond a
/// TiB). Only when nothing above the start fits does it go down from the
/// start, slowly (some 4 to 13 s of the system's time a TiB of taken
/// addresses crossed), and only that moves the start: down, to where it
/// landed. While it goes down, every other thread's reservation with no
/// base waits for it, and releasing the holds waits for it too. A driver
/// that reserves a mapping's addresses the same way (the 3090's does, at
/// `CreateHeap`) goes through the same search.
pub fn search_start() -> usize {
    // SAFETY: reserves 64 KiB anywhere, released at once.
    let at = unsafe { VirtualAlloc(std::ptr::null(), GRAIN, MEM_RESERVE, PAGE_NOACCESS) } as usize;
    if at != 0 {
        // SAFETY: releases the reservation made above.
        unsafe { VirtualFree(at as *mut _, 0, MEM_RELEASE) };
    }
    at
}

/// The taken addresses a search from `start` ([`search_start`]) crosses
/// downward to land in one of the plan's open stretches: nothing if one
/// holds the size at or above the start (the search goes up to it);
/// otherwise from the start down to the top of the nearest fit under it.
/// `usize::MAX` with no start known or nothing open that fits.
pub fn crossing(start: usize, steer: &Steer, want: &Want) -> usize {
    if start == 0 {
        return usize::MAX;
    }
    let above = steer.open.iter().any(|o| o.base.max(start).checked_add(want.size).is_some_and(|end| end <= o.end()));
    if above {
        return 0;
    }
    steer
        .open
        .iter()
        .map(|o| o.end().min(start))
        .zip(&steer.open)
        .filter(|&(top, o)| top >= o.base && top - o.base >= want.size)
        .map(|(top, _)| start - top)
        .min()
        .unwrap_or(usize::MAX)
}

/// The smallest step of a walk: 4 GiB. Measured on one PC (Windows 11, a
/// test process): a reservation with no base of 4 GiB or more is placed at
/// the lowest fit of the address space at once, and one that finds no fit
/// is refused at once. A smaller one that finds no fit above the start is
/// searched for downward, slowly, and one that finds no fit at all leaves
/// the process's searches starting at the bottom of the address space
/// (seen once: 15.6 s, then a start at 64 KiB). With every other fit held
/// ([`walk_plan`]) a step must therefore never be a small one.
pub const WALK_STEP_LEAST: usize = 4 << 30;
/// The most reservations one walk makes.
pub const WALK_STEPS: usize = 64;
/// The most taken addresses a whole walk may cross downward: 64 GiB, under a
/// second by the rates measured on one PC.
pub const WALK_CROSS_MOST: usize = 64 << 30;

/// The plan to move where base-less searches start from `start` down to
/// `floor` without the slow search: the free stretches under the start, from
/// the top down, each to be reserved whole with no base, and what to hold
/// meanwhile so that each step's stretch is the only place its reservation
/// fits: everything free at or above the start, what is free under the floor
/// in a step's own stretch, and every other free stretch part under the
/// start that could take the smallest step. (A later step that could take
/// an earlier one's reservation is held for that step: [`walk_also`].)
/// Stretches under [`WALK_STEP_LEAST`] are passed over. `None`: nothing
/// free under the start to step on, the walk would cross more than
/// `cross_most` taken addresses in all, or more than [`WALK_STEPS`] steps or
/// [`HOLDS_MOST`] holds.
///
/// **While these holds stand, an allocation of the smallest step's size or
/// more by any other thread fails (it does not wait), as under tight
/// holds.** They stand for well under a millisecond.
pub fn walk_plan(
    free: &[Stretch],
    start: usize,
    floor: usize,
    cross_most: usize,
) -> Option<(Vec<Stretch>, Vec<Stretch>)> {
    if start <= floor {
        return Some((Vec::new(), Vec::new()));
    }
    let mut targets = Vec::new();
    let mut at = start;
    let mut crossed = 0usize;
    for f in free.iter().rev() {
        if at <= floor {
            break;
        }
        let Some(part) = span(f.base.max(floor), f.end().min(at)) else { continue };
        if part.len < WALK_STEP_LEAST {
            continue;
        }
        crossed += at - part.end();
        if crossed > cross_most {
            return None;
        }
        at = part.base;
        targets.push(part);
    }
    let least = targets.iter().map(|t| t.len).min()?;
    let mut holds = Vec::new();
    for f in free {
        // What is free under the start: a step's stretch is held under the
        // floor (the reservation could start there); a stretch with no step
        // is held whole if it could take one.
        if let Some(under) = span(f.base, f.end().min(start)) {
            if targets.iter().any(|t| f.base <= t.base && t.end() <= f.end()) {
                holds.extend(span(f.base, f.end().min(floor)));
            } else if under.len >= least {
                holds.push(under);
            }
        }
        holds.extend(span(f.base.max(start), f.end()));
    }
    (targets.len() <= WALK_STEPS && holds.len() <= HOLDS_MOST).then_some((targets, holds))
}

/// The steps of a walk after step `i` whose stretches could take its
/// reservation: held while that one is made, so that it has one fit.
pub fn walk_also(targets: &[Stretch], i: usize) -> Vec<Stretch> {
    let len = targets[i].len;
    targets[i + 1..].iter().copied().filter(|t| t.len >= len).collect()
}

/// Why a walk was not made, or was given up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoWalk {
    /// No reservation with no base was given to find the start.
    NoStart,
    /// No plan ([`walk_plan`]).
    NoPlan,
    /// The holds could not be taken.
    Holds,
    /// A step's reservation was refused: its stretch was not whole any more
    /// (another thread reserved in it).
    Refused,
    /// A step's reservation landed here, not in its stretch.
    Elsewhere(usize),
    /// Every step landed in its stretch, and searches still start here
    /// (0: unknown): the system placed the reservations without moving its
    /// start.
    Stayed(usize),
    /// The holds had stood their longest before the last step was made.
    Slow,
}

/// What [`walk_down`] did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Walk {
    /// Searches start at or under the floor already (where).
    NotNeeded(usize),
    /// The start was moved down from `from` to `to`, in `steps`
    /// reservations and `ms` milliseconds, the holds' time counted in.
    Moved { from: usize, to: usize, steps: usize, ms: f64 },
    /// The start was not moved to the floor (`from`: where it was).
    Not { from: usize, why: NoWalk },
}

/// Tries to move where base-less searches of this process start down to
/// `floor` ([`walk_plan`], over the free stretches under `top`), and
/// releases everything it reserved.
///
/// The placement this rests on was inferred, and the one PC it was tried on
/// (Windows 11, test processes, `tests/titlebar_steer.rs`) does not follow
/// it. With only what is free above the start held, the step's reservation
/// landed elsewhere, at a low fit (7 runs of 7). With its stretch the only
/// fit, it lands there at once, and the start stays where it was (3 runs of
/// 3 in a trial, and the kernel step since): a reservation this large is
/// placed without the search that moves the start ([`WALK_STEP_LEAST`]).
/// Small reservations kept one under the other do move it, at the slow
/// search's own rate (200 GiB in 1.5 s in a trial), which gains nothing. So
/// on that PC every walk ends in [`Walk::Not`], and callers must go on
/// without it ([`limit_after`]).
pub fn walk_down(floor: usize, top: usize, cross_most: usize) -> Walk {
    let from = search_start();
    if from == 0 {
        return Walk::Not { from, why: NoWalk::NoStart };
    }
    if from <= floor {
        return Walk::NotNeeded(from);
    }
    let Some((targets, holds)) = walk_plan(&free_stretches(top), from, floor, cross_most) else {
        return Walk::Not { from, why: NoWalk::NoPlan };
    };
    walk_steps(from, &targets, &holds, HOLD_MOST, &search_start, &|t| {
        // SAFETY: reserves addresses only; the base is the system's choice.
        unsafe { VirtualAlloc(std::ptr::null(), t.len, MEM_RESERVE, PAGE_NOACCESS) as usize }
    })
}

/// The steps of a walk from `from`: under `holds`, each of `targets` is
/// reserved with `reserve` (where it landed; 0: refused) while the later
/// ones that could take it are held too ([`walk_also`]); then everything is
/// released, and `start` says where searches start now. Given up at the
/// first step that does not land on its stretch's base, or when the holds
/// have stood `most` before a step (a release waits for the system's search
/// to end, so no other thread could cut a step short as [`attempt`]'s watch
/// does: the limit is looked at between steps).
fn walk_steps(
    from: usize,
    targets: &[Stretch],
    holds: &[Stretch],
    most: Duration,
    start: &dyn Fn() -> usize,
    reserve: &dyn Fn(Stretch) -> usize,
) -> Walk {
    let Some(last) = targets.last() else { return Walk::NotNeeded(from) };
    let began = Instant::now();
    let Some(held) = Held::take(holds) else {
        return Walk::Not { from, why: NoWalk::Holds };
    };
    let mut kept = Vec::new();
    let mut why = None;
    for (i, t) in targets.iter().enumerate() {
        if began.elapsed() > most {
            why = Some(NoWalk::Slow);
            break;
        }
        let Some(also) = Held::take(&walk_also(targets, i)) else {
            why = Some(NoWalk::Holds);
            break;
        };
        let at = reserve(*t);
        drop(also);
        if at != 0 {
            kept.push(at);
        }
        if at != t.base {
            why = Some(if at == 0 { NoWalk::Refused } else { NoWalk::Elsewhere(at) });
            break;
        }
    }
    for at in kept {
        // SAFETY: releases a reservation made above.
        unsafe { VirtualFree(at as *mut _, 0, MEM_RELEASE) };
    }
    drop(held);
    let ms = ms(began.elapsed());
    if let Some(why) = why {
        return Walk::Not { from, why };
    }
    // Landing in the stretch is not the start moving there: only where the
    // next search starts says so.
    let now = start();
    if now == 0 || now > last.base {
        return Walk::Not { from, why: NoWalk::Stayed(now) };
    }
    Walk::Moved { from, to: last.base, steps: targets.len(), ms }
}

/// Where a mapping landed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Landing {
    /// In the window and on the line: title memory could be there.
    Usable(usize),
    /// In the window, off the line.
    Misaligned(usize),
    /// Some of it outside the window.
    OutOfWindow(usize),
    /// No mapping.
    Refused,
}

/// The verdict on a mapping at `addr` that takes `len` bytes of address
/// space (what it really takes, when that is more than its size).
pub fn landing(addr: usize, len: usize, want: &Want) -> Landing {
    if addr == 0 {
        return Landing::Refused;
    }
    match addr.checked_add(len) {
        Some(end) if addr >= want.lowest && end <= want.end => {
            if addr.is_multiple_of(want.align) {
                Landing::Usable(addr)
            } else {
                Landing::Misaligned(addr)
            }
        }
        _ => Landing::OutOfWindow(addr),
    }
}

/// Whether a heap of `size` leaves `floor` bytes of the card's budget
/// unused, with `used` of `budget` in use now.
pub fn room(budget: u64, used: u64, size: u64, floor: u64) -> bool {
    budget.checked_sub(used).and_then(|left| left.checked_sub(size)).is_some_and(|left| left >= floor)
}

/// What was free in `before` and is not in `after` (both ascending): the
/// address space taken between two walks.
pub fn consumed(before: &[Stretch], after: &[Stretch]) -> Vec<Stretch> {
    let mut taken = Vec::new();
    for b in before {
        let mut at = b.base;
        for a in after.iter().filter(|a| a.base < b.end() && a.end() > b.base) {
            taken.extend(span(at, a.base));
            at = at.max(a.end());
        }
        taken.extend(span(at, b.end()));
    }
    taken
}

/// Whether a heap of `size` made between two readings of the card's own
/// memory in use fails to show in them: it grew by less than nine tenths
/// of the heap, so the system has likely put the heap in the PC's memory
/// instead (no return code says so).
pub fn off_card(before: u64, after: u64, size: u64) -> bool {
    after.saturating_sub(before) < size / 10 * 9
}

fn query(at: usize) -> Option<MEMORY_BASIC_INFORMATION> {
    // SAFETY: a plain query that fills our structure.
    unsafe {
        let mut info: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
        (VirtualQuery(at as *const _, &mut info, size_of_val(&info)) != 0).then_some(info)
    }
}

/// The end of the addresses a program may use.
pub fn user_top() -> usize {
    use windows_sys::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};
    // SAFETY: a plain query that fills our structure.
    let info = unsafe {
        let mut info: SYSTEM_INFO = std::mem::zeroed();
        GetSystemInfo(&mut info);
        info
    };
    (info.lpMaximumApplicationAddress as usize + 1).next_multiple_of(GRAIN)
}

/// The free stretches of this process's address space under `top`,
/// ascending, cut to the 64 KiB lines a reservation can start and end on.
/// A walk, true when taken: other threads allocate.
pub fn free_stretches(top: usize) -> Vec<Stretch> {
    let mut free = Vec::new();
    let mut at = GRAIN;
    while at < top {
        let Some(info) = query(at) else { break };
        let end = (info.BaseAddress as usize).saturating_add(info.RegionSize).min(top);
        if end <= at {
            break;
        }
        if info.State == MEM_FREE {
            free.extend(span(at.next_multiple_of(GRAIN), end / GRAIN * GRAIN));
        }
        at = end;
    }
    free
}

static LIVE: AtomicUsize = AtomicUsize::new(0);

/// Reservations that stand now, over every [`Held`].
pub fn live_holds() -> usize {
    LIVE.load(Relaxed)
}

/// Reserved stretches of address space (the base and length of each
/// reservation); released when dropped.
pub struct Held(Vec<(usize, usize)>);

impl Held {
    /// Reserves every stretch of `holds`. `None`, with what it took
    /// released: one of them is off the 64 KiB lines, or is free and still
    /// refused. A part another thread took meanwhile is passed over (it
    /// is not free any more, which is all a hold is for).
    pub fn take(holds: &[Stretch]) -> Option<Held> {
        let mut held = Held(Vec::new());
        holds.iter().all(|h| held.reserve(*h)).then_some(held)
    }

    /// How many reservations it stands on (more than the stretches when
    /// one was too long for a single reservation).
    pub fn pieces(&self) -> usize {
        self.0.len()
    }

    fn reserve(&mut self, hold: Stretch) -> bool {
        if hold.len == 0 || !hold.base.is_multiple_of(GRAIN) || !hold.len.is_multiple_of(GRAIN) {
            return false;
        }
        let end = hold.end();
        let (mut at, mut piece) = (hold.base, hold.len);
        // A stretch refused whole is held in pieces: up to what is taken, or
        // halved until one is taken. The tries are bounded: a hold is not
        // worth a stall.
        for _ in 0..256 {
            if at >= end {
                return true;
            }
            let len = piece.min(end - at);
            // SAFETY: reserves addresses only, at a base no one holds.
            if !unsafe { VirtualAlloc(at as *const _, len, MEM_RESERVE, PAGE_NOACCESS) }.is_null() {
                self.0.push((at, len));
                LIVE.fetch_add(1, Relaxed);
                at += len;
                // What is left is asked whole again: a short free region
                // behind does not make the pieces after it short.
                piece = end - at;
                continue;
            }
            let Some(info) = query(at) else { return false };
            let region_end = (info.BaseAddress as usize).saturating_add(info.RegionSize);
            if info.State != MEM_FREE {
                // Taken by another thread since the walk.
                at = region_end.next_multiple_of(GRAIN).max(at + GRAIN);
            } else if region_end < at + len {
                // Free, but for less than asked: up to what is taken.
                piece = (region_end - at) / GRAIN * GRAIN;
                if piece == 0 {
                    at += GRAIN;
                    piece = hold.len;
                }
            } else if len > GRAIN {
                piece = (len / 2).next_multiple_of(GRAIN);
            } else {
                return false;
            }
        }
        at >= end
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        for &(at, _) in &self.0 {
            // SAFETY: releases a reservation this value made.
            unsafe { VirtualFree(at as *mut _, 0, MEM_RELEASE) };
            LIVE.fetch_sub(1, Relaxed);
        }
    }
}

/// The most free addresses a plug reserves: 8 GiB. More means the landing
/// was low in the window, and a plug would take the title's own room.
pub const PLUG_MOST: usize = 8 << 30;

/// What to reserve for good after a landing at `from`: every free stretch
/// part in `[from, to)` (`to`: the window's end). A steered landing leaves
/// the process's base-less searches starting at the landing; with these
/// reserved they go up past taken addresses only and land at or above `to`.
/// `None`: more than `most` bytes or [`HOLDS_MOST`] parts.
pub fn plug_plan(free: &[Stretch], from: usize, to: usize, most: usize) -> Option<Vec<Stretch>> {
    let parts: Vec<Stretch> = free.iter().filter_map(|f| span(f.base.max(from), f.end().min(to))).collect();
    (parts.len() <= HOLDS_MOST && parts.iter().map(|p| p.len).sum::<usize>() <= most).then_some(parts)
}

/// Reservations kept after a landing ([`plug_plan`]); released when dropped.
/// Not counted with the holds ([`live_holds`]).
pub struct Plug {
    /// The base and length of each reservation.
    pieces: Vec<(usize, usize)>,
}

static KEPT: std::sync::Mutex<Vec<Plug>> = std::sync::Mutex::new(Vec::new());

impl Plug {
    /// Reserves every part; `None`, with nothing left reserved, as
    /// [`Held::take`].
    pub fn take(parts: &[Stretch]) -> Option<Plug> {
        let mut held = Held::take(parts)?;
        let pieces = std::mem::take(&mut held.0);
        LIVE.fetch_sub(pieces.len(), Relaxed);
        Some(Plug { pieces })
    }

    /// The bytes it reserved: less than the parts asked for where another
    /// owner took some of them first.
    pub fn bytes(&self) -> usize {
        self.pieces.iter().map(|&(_, len)| len).sum()
    }

    /// How many reservations it stands on.
    pub fn pieces(&self) -> usize {
        self.pieces.len()
    }

    /// Kept for the rest of the run.
    pub fn keep(self) {
        KEPT.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(self);
    }
}

impl Drop for Plug {
    fn drop(&mut self) {
        for &(at, _) in &self.pieces {
            // SAFETY: releases a reservation this value holds.
            unsafe { VirtualFree(at as *mut _, 0, MEM_RELEASE) };
        }
    }
}

/// Where base-less searches start now (`start`; 0: unknown, nothing said)
/// against the window `[lowest, end)`, as the tail of a plug's line.
fn start_words(start: usize, lowest: usize, end: usize) -> String {
    if start == 0 {
        return String::new();
    }
    let verdict = if start >= end {
        "outside the window"
    } else if start >= lowest {
        "INSIDE THE WINDOW: later reservations of the process land there"
    } else {
        "UNDER THE WINDOW: later reservations of the process land under it, then in it"
    };
    format!("; base-less searches start at {start:#x} now, {verdict}")
}

/// The plug's line: what was reserved (bytes, reservations; `None`: not
/// plugged) and where base-less searches start now (`start`; 0: unknown),
/// against the window `[lowest, end)`.
pub(crate) fn plug_line(plugged: Option<(usize, usize)>, start: usize, lowest: usize, end: usize) -> String {
    let head = match plugged {
        Some((bytes, pieces)) => format!(
            "plugged {} MiB of free addresses up to the window's end in {pieces} reservations, kept for the run",
            bytes >> 20
        ),
        None => "NOT PLUGGED (more free addresses up to the window's end than a plug takes, or they could not be \
                 reserved)"
            .to_owned(),
    };
    head + &start_words(start, lowest, end)
}

/// Plugs what is free from `from` to the window's end; the plug, and its line.
pub(crate) fn plug_from(from: usize, want: &Want) -> (Option<Plug>, String) {
    let from = from / GRAIN * GRAIN;
    let plug = plug_plan(&free_stretches(user_top()), from, want.end, PLUG_MOST).and_then(|parts| Plug::take(&parts));
    let said = plug_line(plug.as_ref().map(|p| (p.bytes(), p.pieces())), search_start(), want.lowest, want.end);
    (plug, said)
}

/// Where the plug after a steering must start: the lowest address in the
/// window that the process's search start can have reached. That is the
/// lowest of the places its mappings landed (`landed`, whatever their
/// verdicts: a landing that came by the downward search moved the start
/// there, and a tight landing above an earlier loose one did not move it
/// back up) and of where searches start now (`start`). 0 is no address:
/// unknown, or no mapping. `None`:
/// none of them is in the window, and there is nothing to plug.
pub(crate) fn plug_start(landed: &[usize], start: usize, want: &Want) -> Option<usize> {
    landed.iter().copied().chain([start]).filter(|&at| at != 0 && at >= want.lowest && at < want.end).min()
}

/// How long a plug waits for the addresses of a released mapping to read
/// free before it goes on without them. Measured on one card (the 3090's
/// driver, test processes): heaps of 1 GiB and of 3,840 MiB read free when
/// the release returns (3 tries of 3 each); a heap of 64 MiB read free about
/// 3 s after it in two tries of three, and not within 6 s in the third.
pub const FREE_WAIT: Duration = Duration::from_millis(250);
/// How long a thread of its own goes on looking at addresses that were not
/// free by then ([`plug_after`]).
pub const FREE_LATE: Duration = Duration::from_secs(30);
/// How often it looks.
const FREE_EVERY: Duration = Duration::from_millis(20);

/// Whether every address of `range` is free now.
fn free_now(range: Stretch) -> bool {
    let mut at = range.base;
    while at < range.end() {
        match query(at) {
            Some(info) if info.State == MEM_FREE => {
                at = (info.BaseAddress as usize).saturating_add(info.RegionSize).max(at + 1);
            }
            _ => return false,
        }
    }
    true
}

/// Waits until `range` reads free, `most` at the longest, looking every
/// `every`: how long it took; `None` if it did not in time.
fn wait_free(range: Stretch, most: Duration, every: Duration) -> Option<Duration> {
    let began = Instant::now();
    loop {
        if free_now(range) {
            return Some(began.elapsed());
        }
        let left = most.saturating_sub(began.elapsed());
        if left.is_zero() {
            return None;
        }
        std::thread::sleep(every.min(left));
    }
}

/// Waits for the addresses `range` of a released mapping to read free
/// (`most` at the longest, looking every `every`) and reserves them: the
/// plug, and what to say of it.
fn late_plug(range: Stretch, most: Duration, every: Duration) -> (Option<Plug>, String) {
    let Some(after) = wait_free(range, most, every) else {
        let said = format!(
            "the released mapping's addresses {:#x}+{:#x} were NOT FREE {:.0} ms after they were first looked at: not \
             plugged; a reservation with no base may land there once they are",
            range.base,
            range.len,
            ms(most)
        );
        return (None, said);
    };
    let plug = Plug::take(&[range]);
    let said = format!(
        "the released mapping's addresses {:#x}+{:#x} read free {:.0} ms after they were first looked at: {}",
        range.base,
        range.len,
        ms(after),
        match &plug {
            Some(plug) => format!("plugged {} MiB, kept for the run", plug.bytes() >> 20),
            None => "they COULD NOT BE RESERVED: not plugged".to_owned(),
        }
    );
    (plug, said)
}

/// The plug after a steering, kept for the run: what is free from the lowest
/// place the search start can have reached ([`plug_start`], of `landed`: the
/// landings of every mapping made) to the window's end. Without it every
/// later reservation with no base of the process lands in the window.
///
/// `released` is the address space of mappings made and released since: a
/// driver may free it later than the release returns ([`FREE_WAIT`]), and a
/// hole that opens in the window after the plug draws the searches back. So
/// each is waited for, [`FREE_WAIT`] at the longest, before the plug is
/// taken; one that is not free by then is said, and a thread of its own
/// plugs it when it reads free, for [`FREE_LATE`] at the longest, and says
/// what it did. Each line goes to `say`.
pub(crate) fn plug_after(landed: &[usize], released: &[Stretch], want: &Want, say: &mut dyn FnMut(String)) {
    plug_after_within(landed, released, want, FREE_WAIT, FREE_LATE, say);
}

/// [`plug_after`], waiting `wait` for released addresses and looking at
/// them for `later` after that.
fn plug_after_within(
    landed: &[usize],
    released: &[Stretch],
    want: &Want,
    wait: Duration,
    later: Duration,
    say: &mut dyn FnMut(String),
) {
    let mut late = Vec::new();
    for range in released {
        // What of it lies in the window, on the lines a reservation takes.
        let (from, to) = (range.base.max(want.lowest) / GRAIN * GRAIN, range.end().min(want.end));
        let Some(range) = span(from, to.checked_next_multiple_of(GRAIN).map_or(to, |to| to.min(want.end))) else {
            continue;
        };
        if wait_free(range, wait, Duration::from_millis(1)).is_none() {
            say(format!(
                "the released mapping's addresses {:#x}+{:#x} are not free {} ms after its release: plugged without \
                 them; looked at again for {} s",
                range.base,
                range.len,
                wait.as_millis(),
                later.as_secs()
            ));
            late.push(range);
        }
    }
    let start = search_start();
    match plug_start(landed, start, want) {
        Some(from) => {
            let (plug, said) = plug_from(from, want);
            say(said);
            if let Some(plug) = plug {
                plug.keep();
            }
        }
        None => say(format!(
            "nothing to plug: no mapping landed in the window{}",
            start_words(start, want.lowest, want.end)
        )),
    }
    if late.is_empty() {
        return;
    }
    let watch = std::thread::Builder::new().name("title rebar late plug".to_owned()).stack_size(256 << 10);
    let spawned = watch.spawn(move || {
        let began = Instant::now();
        for range in late {
            let (plug, said) = late_plug(range, later.saturating_sub(began.elapsed()), FREE_EVERY);
            println!("title rebar    {said}");
            tracing::info!("title rebar: {said}");
            if let Some(plug) = plug {
                plug.keep();
            }
        }
    });
    if let Err(e) = spawned {
        tracing::warn!(%e, "title rebar: no thread to plug the released mapping's addresses later");
    }
}

/// The calls that make the mapping, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    Heap,
    Buffer,
    Map,
}

/// A heap in the card's memory, one buffer over all of it, mapped.
/// Unmapped and released when dropped.
pub(crate) struct Mapped {
    pub(crate) data: *mut u8,
    // In this order: the buffer goes before the heap it is placed in.
    buffer: ID3D12Resource,
    heap: ID3D12Heap,
}

impl Mapped {
    /// The heap the mapping is of.
    pub(crate) fn heap(&self) -> &ID3D12Heap {
        &self.heap
    }
}

impl Drop for Mapped {
    fn drop(&mut self) {
        // SAFETY: the buffer was mapped once, by `mapped_heap`.
        unsafe { self.buffer.Unmap(0, None) };
    }
}

/// What [`attempt`] asks of a mapping: where it is. ([`Mapped`], or a plain
/// reservation in the tests that run without a device.)
pub(crate) trait Lands {
    /// Its first address.
    fn at(&self) -> usize;
}

impl Lands for Mapped {
    fn at(&self) -> usize {
        self.data as usize
    }
}

/// Why there is no mapping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NoMap {
    /// The call that refused; `None`: the host has no such heaps.
    pub(crate) call: Option<Call>,
    pub(crate) hresult: i32,
    /// The device's removal reason, if the refusal removed it.
    pub(crate) removed: Option<i32>,
}

/// Whether the host has heaps in the card's memory that the CPU maps
/// (`GPUUploadHeapSupported`: a large BAR, a recent system and driver).
pub(crate) fn gpu_upload_supported(device: &ID3D12Device) -> bool {
    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS16::default();
    // SAFETY: a plain query into a struct of its size.
    let asked = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS16,
            (&raw mut options).cast(),
            size_of_val(&options) as u32,
        )
    };
    asked.is_ok() && options.GPUUploadHeapSupported.as_bool()
}

/// A `D3D12_HEAP_TYPE_GPU_UPLOAD` heap of `size` bytes for buffers, one
/// placed buffer over all of it, mapped. Not through the allocator
/// library: the mapping is one heap's. `each` is told before (`false`)
/// and after (`true`) each of the three calls, a failed one included.
pub(crate) fn mapped_heap(
    device: &ID3D12Device,
    size: u64,
    each: &mut dyn FnMut(Call, bool),
) -> Result<Mapped, NoMap> {
    let refused = |call, e: windows::core::Error| NoMap {
        call: Some(call),
        hresult: e.code().0,
        // SAFETY: a plain query of a live device.
        removed: unsafe { device.GetDeviceRemovedReason() }.err().map(|e| e.code().0),
    };
    let heap_desc = D3D12_HEAP_DESC {
        SizeInBytes: size,
        Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_GPU_UPLOAD, ..Default::default() },
        Alignment: 0,
        Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: size,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    let mut heap: Option<ID3D12Heap> = None;
    each(Call::Heap, false);
    // SAFETY: plain creation.
    let made = unsafe { device.CreateHeap(&heap_desc, &mut heap) };
    each(Call::Heap, true);
    let heap = match (made, heap) {
        (Ok(()), Some(heap)) => heap,
        (made, _) => return Err(refused(Call::Heap, made.err().unwrap_or_else(windows::core::Error::empty))),
    };
    let mut buffer: Option<ID3D12Resource> = None;
    each(Call::Buffer, false);
    // SAFETY: plain creation, in a heap that outlives the buffer (`Mapped`).
    let made =
        unsafe { device.CreatePlacedResource(&heap, 0, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut buffer) };
    each(Call::Buffer, true);
    let buffer = match (made, buffer) {
        (Ok(()), Some(buffer)) => buffer,
        (made, _) => return Err(refused(Call::Buffer, made.err().unwrap_or_else(windows::core::Error::empty))),
    };
    let mut data = std::ptr::null_mut();
    each(Call::Map, false);
    // SAFETY: plain mapping of a CPU-visible buffer.
    let made = unsafe { buffer.Map(0, None, Some(&mut data)) };
    each(Call::Map, true);
    match made {
        Ok(()) if !data.is_null() => Ok(Mapped { data: data.cast(), buffer, heap }),
        made => Err(refused(Call::Map, made.err().unwrap_or_else(windows::core::Error::empty))),
    }
}

/// The address space the allocation `at` lies in takes, from its first
/// address: what the mapping really holds, which may be more than its size.
fn extent(at: usize) -> Option<Stretch> {
    let base = query(at)?.AllocationBase as usize;
    let mut end = base;
    for _ in 0..4096 {
        match query(end) {
            Some(info) if info.State != MEM_FREE && info.AllocationBase as usize == base => {
                end = (info.BaseAddress as usize).saturating_add(info.RegionSize);
            }
            _ => break,
        }
    }
    (base != 0).then_some(Stretch { base, len: end.saturating_sub(base) })
}

/// The threads of this process now.
fn thread_count() -> Option<usize> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    // SAFETY: a snapshot we own, walked into our structure and closed.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut entry: THREADENTRY32 = std::mem::zeroed();
        entry.dwSize = size_of::<THREADENTRY32>() as u32;
        let (me, mut count) = (GetCurrentProcessId(), 0);
        let mut more = Thread32First(snapshot, &mut entry);
        while more != 0 {
            count += usize::from(entry.th32OwnerProcessID == me);
            more = Thread32Next(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
        Some(count)
    }
}

/// One mapping made under a plan, and what was seen of it.
pub(crate) struct Try<M = Mapped> {
    /// `None`: no steering.
    pub(crate) mode: Option<Mode>,
    /// The plan's address and holds; `None` under a mode: no plan, and
    /// then no mapping was made.
    pub(crate) planned: Option<(usize, usize)>,
    /// The reservations the holds took; `None`: they could not be taken,
    /// and the mapping was made without them.
    pub(crate) pieces: Option<usize>,
    /// Not steered: where searches start, how far down from there it
    /// would have to land, and the limit ([`Want::down_most`]).
    pub(crate) slow: Option<(usize, usize, usize)>,
    /// How long taking the holds took.
    pub(crate) take_ms: f64,
    /// How long the holds stood, from the first reservation taken to the
    /// last released.
    pub(crate) held_ms: f64,
    /// The holds were released at the limit, before the calls they were to
    /// stand around were done.
    pub(crate) cut: bool,
    /// How long each of the three calls took, in call order; `None`: not
    /// made. The walks `trace` asks for are not counted in.
    pub(crate) calls_ms: [Option<f64>; 3],
    pub(crate) landed: usize,
    /// The address space the mapping takes (`VirtualQuery`).
    pub(crate) extent: Option<Stretch>,
    pub(crate) verdict: Landing,
    /// The card's own memory in use before the heap and with it.
    pub(crate) local: [Option<u64>; 2],
    pub(crate) refusal: Option<NoMap>,
    /// With `trace`: the address space each call took, in call order.
    /// Read by the device probe test only.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) took: [Vec<Stretch>; 3],
    /// The mapping, alive until this is dropped.
    pub(crate) mapped: Option<M>,
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

/// The holds of one [`attempt`], shared with the thread that releases them
/// at the limit.
struct Stand {
    state: std::sync::Mutex<Standing>,
    wake: std::sync::Condvar,
}

struct Standing {
    held: Option<Held>,
    since: Option<Instant>,
    pieces: Option<usize>,
    take_ms: f64,
    held_ms: f64,
    cut: bool,
    over: bool,
}

impl Stand {
    fn new() -> Self {
        let state = Standing {
            held: None,
            since: None,
            pieces: Some(0),
            take_ms: 0.0,
            held_ms: 0.0,
            cut: false,
            over: false,
        };
        Self { state: std::sync::Mutex::new(state), wake: std::sync::Condvar::new() }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Standing> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn take(&self, holds: &[Stretch]) {
        let mut s = self.lock();
        let since = Instant::now();
        let held = Held::take(holds);
        s.take_ms = ms(since.elapsed());
        s.pieces = held.as_ref().map(Held::pieces);
        s.since = held.is_some().then_some(since);
        s.held = held;
        self.wake.notify_all();
    }

    fn release(&self) {
        let mut s = self.lock();
        if let (Some(held), Some(since)) = (s.held.take(), s.since) {
            drop(held);
            s.held_ms = ms(since.elapsed());
        }
    }

    /// The calls are done: what still stands is released, and the watch ends.
    fn finish(&self) {
        self.release();
        self.lock().over = true;
        self.wake.notify_all();
    }

    /// Releases the holds once they have stood `most`, unless they are
    /// released first.
    fn watch(&self, most: Duration) {
        let mut s = self.lock();
        while !s.over {
            let since = match s.since {
                Some(since) if s.held.is_some() => since,
                _ => {
                    s = self.wake.wait(s).unwrap_or_else(std::sync::PoisonError::into_inner);
                    continue;
                }
            };
            let left = most.saturating_sub(since.elapsed());
            if left.is_zero() {
                drop(s.held.take());
                s.held_ms = ms(since.elapsed());
                s.cut = true;
                continue;
            }
            s = self.wake.wait_timeout(s, left).unwrap_or_else(std::sync::PoisonError::into_inner).0;
        }
    }
}

/// Makes the mapping with `map` under the plan for `want` in `mode`,
/// holding around the calls `around` names, for `most` at the longest: past
/// it a thread of its own releases the holds while the call under them
/// still runs. `trace` walks the free stretches before and after each call
/// (slower: the holds stand longer).
pub(crate) fn attempt<M: Lands>(
    want: &Want,
    mode: Option<Mode>,
    around: Around,
    most: Duration,
    trace: bool,
    local: &dyn Fn() -> Option<u64>,
    map: &dyn Fn(&mut dyn FnMut(Call, bool)) -> Result<M, NoMap>,
) -> Try<M> {
    let top = user_top();
    let steer = mode.and_then(|mode| plan(&free_stretches(top), *want, mode));
    let mut t = Try {
        mode,
        planned: steer.as_ref().map(|s| (s.at, s.holds.len())),
        pieces: Some(0),
        slow: None,
        take_ms: 0.0,
        held_ms: 0.0,
        cut: false,
        calls_ms: [None; 3],
        landed: 0,
        extent: None,
        verdict: Landing::Refused,
        local: [local(), None],
        refusal: None,
        took: Default::default(),
        mapped: None,
    };
    if mode.is_some() && steer.is_none() {
        return t;
    }
    // Before any hold: a search that would have to go far down from where
    // searches start would stand for seconds under the holds, with every
    // other thread's reservations waiting ([`search_start`]).
    if let Some(steer) = &steer {
        let start = search_start();
        let down = crossing(start, steer, want);
        if down > want.down_most {
            t.slow = Some((start, down, want.down_most));
            return t;
        }
    }
    let stand = Stand::new();
    let mut before = Vec::new();
    let mut started: [Option<Instant>; 3] = [None; 3];
    let (mut calls_ms, mut took) = ([None; 3], <[Vec<Stretch>; 3]>::default());
    let made = std::thread::scope(|scope| {
        // However this closure ends, a call's panic included: what still
        // stands is released and the watch ends, or the scope would wait
        // for the watch for ever.
        struct Finish<'a>(&'a Stand);
        impl Drop for Finish<'_> {
            fn drop(&mut self) {
                self.0.finish();
            }
        }
        let finish = Finish(&stand);
        // Started before any hold is taken: its own stack is not asked for
        // under them.
        if steer.is_some() {
            let watch = std::thread::Builder::new().name("title rebar holds".to_owned()).stack_size(64 << 10);
            if let Err(e) = watch.spawn_scoped(scope, || stand.watch(most)) {
                tracing::warn!(%e, "title rebar: no thread to release the holds at the limit");
            }
        }
        let made = map(&mut |call, done| {
            let i = call as usize;
            if !done {
                if let Some(steer) = &steer
                    && around.starts(call)
                {
                    stand.take(&steer.holds);
                }
                if trace {
                    before = free_stretches(top);
                }
                started[i] = Some(Instant::now());
                return;
            }
            calls_ms[i] = started[i].map(|s| ms(s.elapsed()));
            if trace {
                took[i] = consumed(&before, &free_stretches(top));
            }
            if around.ends(call) {
                stand.release();
            }
        });
        // A call that failed before the one the holds end at.
        drop(finish);
        made
    });
    let s = stand.lock();
    (t.pieces, t.take_ms, t.held_ms, t.cut) = (s.pieces, s.take_ms, s.held_ms, s.cut);
    drop(s);
    (t.calls_ms, t.took) = (calls_ms, took);
    match made {
        Ok(mapped) => {
            t.landed = mapped.at();
            t.extent = extent(t.landed);
            let len = t.extent.map_or(want.size, |e| e.end().saturating_sub(t.landed).max(want.size));
            t.verdict = landing(t.landed, len, want);
            t.local[1] = local();
            t.mapped = Some(mapped);
        }
        Err(refusal) => t.refusal = Some(refusal),
    }
    t
}

/// A [`Try`] in one line.
pub(crate) fn line<M>(t: &Try<M>, size: usize, threads: Option<usize>) -> String {
    use std::fmt::Write;
    let mut s = match t.mode {
        None => "not steered".to_owned(),
        Some(mode) => format!("{mode:?}").to_lowercase(),
    };
    let _ = write!(s, ", {} MiB", size >> 20);
    match (t.mode, t.planned) {
        (Some(_), None) => {
            s.push_str(": no plan (nothing free in the window takes it, or too many holds); nothing mapped");
            return s;
        }
        (Some(_), Some((at, holds))) => {
            let _ = write!(s, ": planned {at:#x} under {holds} holds");
            if let Some((start, down, most)) = t.slow {
                if start == 0 {
                    s.push_str("; NOT STEERED: no reservation with no base was given to find where searches start");
                } else {
                    let _ = write!(
                        s,
                        "; NOT STEERED: base-less searches start at {start:#x}, {} GiB above where this one must \
                         land, past the limit of {} GiB (the system crosses that downward under the holds, some \
                         seconds a TiB, every other thread's reservations waiting)",
                        down >> 30,
                        most >> 30
                    );
                }
                s.push_str("; nothing held, nothing mapped");
                return s;
            }
            match t.pieces {
                Some(pieces) => {
                    let _ = write!(s, " ({pieces} reservations taken in {:.2} ms, stood {:.2} ms", t.take_ms, t.held_ms);
                    if t.held_ms > ms(HOLD_TARGET) {
                        let _ = write!(s, ", OVER THE {} s TARGET", HOLD_TARGET.as_secs());
                    }
                    if t.cut {
                        s.push_str(", RELEASED AT THE LIMIT before the calls were done");
                    }
                    s.push_str(");");
                }
                None => s.push_str(" (NOT TAKEN: mapped without them);"),
            }
        }
        (None, _) => s.push(':'),
    }
    let calls: Vec<String> = [Call::Heap, Call::Buffer, Call::Map]
        .into_iter()
        .zip(t.calls_ms)
        .filter_map(|(call, ms)| ms.map(|ms| format!("{call:?} {ms:.2} ms")))
        .collect();
    if !calls.is_empty() {
        let _ = write!(s, " calls {};", calls.join(", "));
    }
    if let Some(no) = t.refusal {
        let call = no.call.map_or("the host has no GPU_UPLOAD heaps".to_owned(), |c| format!("{c:?}"));
        let _ = write!(s, " refused at {call} ({:#010x})", no.hresult as u32);
        if let Some(removed) = no.removed {
            let _ = write!(s, ", DEVICE REMOVED ({:#010x})", removed as u32);
        }
        return s;
    }
    let verdict = match t.verdict {
        Landing::Usable(_) => "usable",
        Landing::Misaligned(_) => "OFF THE LINE",
        Landing::OutOfWindow(_) => "OUT OF THE WINDOW",
        Landing::Refused => "refused",
    };
    let _ = write!(s, " landed {:#x}: {verdict}", t.landed);
    match t.extent {
        Some(e) => {
            let over = e.len.saturating_sub(size) >> 10;
            let _ = write!(s, "; takes {:#x}+{:#x} ({over} KiB over its size)", e.base, e.len);
        }
        None => s.push_str("; extent unknown"),
    }
    match t.local {
        [Some(before), Some(after)] => {
            let _ = write!(s, "; card memory in use {} -> {} MiB", before >> 20, after >> 20);
            if off_card(before, after, size as u64) {
                s.push_str(" (GREW BY LESS THAN THE HEAP: likely in the PC's memory)");
            }
        }
        _ => s.push_str("; card memory in use unknown"),
    }
    if let Some(threads) = threads {
        let _ = write!(s, "; {threads} threads");
    }
    s
}

/// A [`Walk`] in one line.
pub(crate) fn walk_line(walk: Walk) -> String {
    match walk {
        Walk::NotNeeded(at) => format!("base-less searches start at {at:#x}: at or under the window's end already"),
        Walk::Moved { from, to, steps, ms } => {
            format!("base-less searches started at {from:#x}: moved to {to:#x} in {steps} reservations, {ms:.2} ms")
        }
        Walk::Not { from, why } => format!(
            "base-less searches start at {from:#x}: NOT MOVED ({why:x?}); the steering makes the system search \
             downward from there, seconds a TiB, once, every other thread's reservations waiting"
        ),
    }
}

/// What [`steer`] made.
pub(crate) struct Steered<M = Mapped> {
    /// The try whose mapping landed usable, alive in it; `None` with nothing
    /// left mapped.
    pub(crate) usable: Option<Try<M>>,
    /// Where every mapping made landed, in the order made, whatever its
    /// verdict: each can have moved the process's search start there
    /// ([`plug_start`]).
    pub(crate) landed: Vec<usize>,
    /// The address space of the mappings made and released since (a loose
    /// one off the line, a last one that is not usable): a driver may free
    /// it later than the release ([`plug_after`]).
    pub(crate) released: Vec<Stretch>,
}

/// The address space the mapping of `t` takes: what the system says of it,
/// or its size from where it landed. `None`: no mapping.
pub(crate) fn taken<M>(t: &Try<M>, want: &Want) -> Option<Stretch> {
    (t.landed != 0).then(|| t.extent.unwrap_or(Stretch { base: t.landed, len: want.size }))
}

/// One steered mapping for `want`: the start walked down first (`walk`),
/// loose, then tight if the loose landing is off the line. When the walk
/// fails the downward search is allowed up to [`DOWN_COLD_MOST`]
/// ([`limit_after`]). Each step's line goes to `say`.
///
/// A steering leaves the process's searches starting in the window: the
/// caller plugs it with what this returns ([`plug_after`], while the usable
/// mapping lives, and again over a usable mapping it releases).
pub(crate) fn steer<M: Lands>(
    want: &Want,
    around: Around,
    walk: bool,
    say: &mut dyn FnMut(String),
    local: &dyn Fn() -> Option<u64>,
    map: &dyn Fn(&mut dyn FnMut(Call, bool)) -> Result<M, NoMap>,
) -> Steered<M> {
    let down = || walk_down(want.end, user_top(), WALK_CROSS_MOST);
    steer_with(want, around, if walk { Some(&down) } else { None }, say, local, map)
}

/// [`steer`], with the walk the caller's (`None`: none asked).
fn steer_with<M: Lands>(
    want: &Want,
    around: Around,
    walk: Option<&dyn Fn() -> Walk>,
    say: &mut dyn FnMut(String),
    local: &dyn Fn() -> Option<u64>,
    map: &dyn Fn(&mut dyn FnMut(Call, bool)) -> Result<M, NoMap>,
) -> Steered<M> {
    let threads = thread_count();
    let walked = walk.map(|walk| walk());
    if let Some(walked) = walked {
        say(walk_line(walked));
    }
    let want = &Want { down_most: limit_after(walked, want.down_most), ..*want };
    let (mut landed, mut released) = (Vec::new(), Vec::new());
    let mut t = attempt(want, Some(Mode::Loose), around, HOLD_MOST, false, local, map);
    say(line(&t, want.size, threads));
    landed.extend((t.landed != 0).then_some(t.landed));
    if matches!(t.verdict, Landing::Misaligned(_)) {
        // Released first: the card holds one such heap at a time.
        released.extend(taken(&t, want));
        drop(t);
        t = attempt(want, Some(Mode::Tight), around, HOLD_MOST, false, local, map);
        say(line(&t, want.size, threads));
        landed.extend((t.landed != 0).then_some(t.landed));
    }
    if matches!(t.verdict, Landing::Usable(_)) {
        return Steered { usable: Some(t), landed, released };
    }
    released.extend(taken(&t, want));
    drop(t);
    Steered { usable: None, landed, released }
}

/// Why no steered mapping of `size` bytes is made on this host, the reasons
/// in the order they are looked at: under Wine, a card with no memory of its
/// own (`card_memory`), no `GPU_UPLOAD` heaps, no figures for the card's
/// memory (`figures`: its budget and what is in use), or no room under the
/// layer's four-fifths line (`may_place`: the layer's own count agrees).
/// Nothing is asked of the host after the first reason found.
pub(crate) fn gate(
    wine: bool,
    card_memory: u64,
    gpu_upload: bool,
    figures: &dyn Fn() -> Option<[u64; 2]>,
    size: u64,
    may_place: &dyn Fn() -> bool,
) -> Result<(), String> {
    if wine {
        return Err("not made under Wine".to_owned());
    }
    if card_memory == 0 {
        return Err("the card has no memory of its own".to_owned());
    }
    if !gpu_upload {
        return Err("the host has no GPU_UPLOAD heaps".to_owned());
    }
    let Some([budget, used]) = figures() else {
        return Err("the system gives no figures for the card's memory".to_owned());
    };
    // The line the layer holds its own card copies to (`cardmem::may_place`),
    // which also counts the heap with what the layer has placed.
    if !room(budget, used, size, budget - budget / 10 * 8) || !may_place() {
        return Err(format!("no room: {} MiB wanted with {} of {} MiB in use", size >> 20, used >> 20, budget >> 20));
    }
    Ok(())
}

/// The host, past [`gate`] for a steered mapping of `size` bytes, or why none
/// is made (no host device first). It creates the host device.
pub(crate) fn gates(size: u64) -> Result<&'static crate::host::Host, String> {
    let Some(host) = crate::host::host() else { return Err("no host device".to_owned()) };
    let figures = || host.video_memory().map(|[budget, used, ..]| [budget, used]);
    gate(crate::host::on_wine(), host.adapter_memory(), host.gpu_upload(), &figures, size, &|| {
        crate::cardmem::may_place(size)
    })?;
    Ok(host)
}

/// The probe's mapping: `size` bytes in the title's window, on a 2 MiB line.
pub(crate) fn probe_want(classes: Classes, size: usize) -> Want {
    Want {
        size,
        align: 2 << 20,
        lowest: 1 << 32,
        end: 1 << 40,
        most: size,
        slack: SLACK,
        hold_low: true,
        // `slow`: the first steering of the process measured, whatever it costs.
        down_most: if classes.slow { usize::MAX } else { DOWN_MOST },
    }
}

/// The probe, past the host's gates: one steered mapping for `want` made
/// with `map`, the walk first unless `no-walk`; the window plugged while the
/// mapping lives; the mapping released; its own addresses plugged too.
pub(crate) fn probe_with<M: Lands>(
    classes: Classes,
    want: &Want,
    say: &mut dyn FnMut(String),
    local: &dyn Fn() -> Option<u64>,
    map: &dyn Fn(&mut dyn FnMut(Call, bool)) -> Result<M, NoMap>,
) {
    let before = search_start();
    let mut steered = steer(want, classes.around, !classes.no_walk, say, local, map);
    // The landings left the process's searches starting in the window: what
    // is free from there to the window's end is reserved for the rest of
    // the run.
    plug_after(&steered.landed, &steered.released, want, say);
    let made = steered.usable.take().and_then(|t| taken(&t, want));
    say(released_line(live_holds(), [before, search_start()]));
    // The probe's own mapping is released now, and the start is at or under
    // it: its addresses are plugged as well.
    if let Some(made) = made {
        plug_after(&steered.landed, &[made], want, say);
    }
}

/// `LEONIDA_TITLE_REBAR=probe`: one steered mapping of `size` bytes (the
/// write-combined heap's, the only size a later stage would map) made
/// now, reported and released; the free addresses its steering left the
/// process's searches under stay reserved ([`plug_after`]). Nothing unless
/// the switch says `probe`.
///
/// Call it where the real mapping would be made: at the start, before the
/// title runs and before the upscaler's libraries load. It creates the
/// host device. Refused before anything else is made, with one line,
/// unless the host has `GPU_UPLOAD` heaps on a card with memory of its own
/// and the heap leaves the layer's fifth of the budget free ([`gate`]).
///
/// If a thread of the process fails an allocation while tight holds
/// stand, the process ends there and the last line is never written:
/// that outcome ends the steering route, it is not to be retried.
pub fn probe_at_start(size: u64) {
    let classes = classes();
    if !classes.probe {
        return;
    }
    let mut say = |text: String| {
        println!("title rebar    {text}");
        tracing::info!("title rebar probe: {text}");
    };
    let host = match gates(size) {
        Ok(host) => host,
        Err(why) => return say(format!("{why}: nothing mapped")),
    };
    let want = probe_want(classes, size as usize);
    let local = || host.video_memory().map(|[_, used, ..]| used);
    let map = |each: &mut dyn FnMut(Call, bool)| host.title_mapped_heap(size, each);
    probe_with(classes, &want, &mut say, &local, &map);
}

/// The probe's last line, once everything it made is released, with where
/// the system's searches started before the probe and start now (0:
/// unknown).
pub(crate) fn released_line(live: usize, [before, after]: [usize; 2]) -> String {
    let mut s = format!("released; {live} holds left standing");
    if before != 0 && after != 0 {
        use std::fmt::Write;
        let _ = write!(s, "; base-less searches started at {before:#x} before the probe, at {after:#x} now");
        if after < before {
            s.push_str(" (MOVED DOWN: later reservations of the process land from there)");
        }
    }
    s
}

// (`pub(crate)`: `crate::titleregion`'s tests steer with the stand-ins below.)
#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const MIB: usize = 1 << 20;
    pub(crate) const GIB: usize = 1 << 30;
    const TOP: usize = 1 << 40;

    fn want(size: usize) -> Want {
        Want { size, align: 2 * MIB, lowest: 4 * GIB, end: TOP, most: 4 * GIB, slack: 64 * MIB, hold_low: true, down_most: usize::MAX }
    }

    fn s(base: usize, len: usize) -> Stretch {
        Stretch { base, len }
    }

    /// `free` less `holds`, written apart from the code under test.
    fn minus(free: &[Stretch], holds: &[Stretch]) -> Vec<Stretch> {
        let mut left = Vec::new();
        for f in free {
            let mut at = f.base;
            let mut cuts: Vec<Stretch> =
                holds.iter().copied().filter(|h| h.base < f.end() && h.end() > f.base).collect();
            cuts.sort_by_key(|h| h.base);
            for h in cuts {
                if h.base > at {
                    left.push(s(at, h.base - at));
                }
                at = at.max(h.end());
            }
            if at < f.end() {
                left.push(s(at, f.end() - at));
            }
        }
        left
    }

    #[test]
    fn parse_off_by_default() {
        for value in [None, Some(""), Some("0"), Some("off"), Some("  "), Some("OFF")] {
            assert_eq!(parse(value), Classes::default(), "{value:?}");
            assert_eq!(parse_words(value), Ok(Classes::default()), "{value:?}");
        }
    }

    #[test]
    fn parse_words_and_ignores_spaces_and_case() {
        assert_eq!(parse(Some("probe")), Classes { probe: true, ..Classes::default() });
        assert_eq!(parse(Some("wc")), Classes { wc: true, ..Classes::default() });
        assert_eq!(parse(Some("wc,windows")), Classes { wc: true, windows: true, ..Classes::default() });
        assert_eq!(parse(Some(" Probe , WC ,")), Classes { probe: true, wc: true, ..Classes::default() });
        assert_eq!(
            parse(Some("probe,hold-map")),
            Classes { probe: true, around: Around::Map, ..Classes::default() }
        );
        assert_eq!(parse(Some("probe,hold-heap")).around, Around::Heap);
        assert_eq!(parse(Some("probe,hold-buffer")).around, Around::Buffer);
        assert_eq!(parse(Some("probe")).around, Around::Heap);
    }

    #[test]
    fn the_holds_stand_around_the_heap_call_unless_asked_otherwise() {
        assert_eq!(Around::default(), Around::Heap);
        assert_eq!(parse(Some("probe")).around, Around::Heap);
        assert_eq!(parse(Some("probe,hold-all")).around, Around::All);
    }

    #[test]
    fn parse_unknown_word_stays_off() {
        assert_eq!(parse(Some("wc,all")), Classes::default());
        assert_eq!(parse_words(Some("wc,all")), Err("all".to_owned()));
        assert_eq!(parse(Some("1")), Classes::default());
    }

    #[test]
    fn plan_loose_holds_only_outside_the_window() {
        let free = [s(GIB, GIB), s(8 * GIB, 10 * GIB), s(TOP + GIB, 100 * GIB)];
        let steer = plan(&free, want(64 * MIB), Mode::Loose).expect("a plan");
        assert_eq!(steer.mode, Mode::Loose);
        assert_eq!(steer.holds, vec![s(GIB, GIB), s(TOP + GIB, 100 * GIB)]);
        assert_eq!(steer.open, vec![s(8 * GIB, 10 * GIB)]);
        assert_eq!(steer.at, 8 * GIB);
    }

    #[test]
    fn plan_loose_cuts_a_stretch_that_crosses_the_window_edges() {
        // Even a short piece outside is held when it touches free space
        // inside: a mapping could start in it.
        let free = [s(4 * GIB - 16 * MIB, TOP - 4 * GIB + 32 * MIB)];
        let steer = plan(&free, want(64 * MIB), Mode::Loose).expect("a plan");
        assert_eq!(steer.holds, vec![s(4 * GIB - 16 * MIB, 16 * MIB), s(TOP, 16 * MIB)]);
        assert_eq!(steer.open, vec![s(4 * GIB, TOP - 4 * GIB)]);
    }

    #[test]
    fn plan_loose_leaves_outside_stretches_smaller_than_the_size() {
        let free = [s(GIB, 32 * MIB), s(8 * GIB, GIB), s(TOP + GIB, 63 * MIB)];
        let steer = plan(&free, want(64 * MIB), Mode::Loose).expect("a plan");
        assert_eq!(steer.holds, vec![]);
    }

    #[test]
    fn plan_leaves_the_low_4gib_when_asked() {
        let free = [s(GIB, GIB), s(4 * GIB - 16 * MIB, GIB), s(TOP + GIB, GIB)];
        for mode in [Mode::Loose, Mode::Tight] {
            let steer = plan(&free, Want { hold_low: false, ..want(64 * MIB) }, mode).expect("a plan");
            assert!(steer.holds.iter().all(|h| h.base >= 4 * GIB), "{mode:?} {:?}", steer.holds);
        }
    }

    #[test]
    fn plan_tight_aligns_to_2mib_and_holds_the_head() {
        let free = [s(8 * GIB + GRAIN, GIB)];
        let steer = plan(&free, want(64 * MIB), Mode::Tight).expect("a plan");
        assert_eq!(steer.at, 9 * GIB - 128 * MIB);
        assert_eq!(steer.at % (2 * MIB), 0);
        assert!(steer.holds.contains(&s(8 * GIB + GRAIN, GIB - 128 * MIB - GRAIN)), "{:?}", steer.holds);
        assert!(steer.holds.contains(&s(9 * GIB, GRAIN)), "{:?}", steer.holds);
    }

    #[test]
    fn plan_tight_picks_the_highest_fit_in_the_window() {
        let free = [s(GIB, GIB), s(5 * GIB, 32 * MIB), s(6 * GIB, GIB), s(9 * GIB, GIB), s(TOP + GIB, GIB)];
        let steer = plan(&free, want(64 * MIB), Mode::Tight).expect("a plan");
        // The highest stretch in the window that fits, with the slack left after the target.
        assert_eq!(steer.at, 10 * GIB - 128 * MIB);
        assert_eq!(steer.open, vec![s(10 * GIB - 128 * MIB, 128 * MIB)]);
    }

    #[test]
    fn plan_tight_leaves_one_candidate() {
        let free = [
            s(GIB, GIB),
            s(5 * GIB, 32 * MIB),
            s(6 * GIB + GRAIN, GIB),
            s(9 * GIB, GIB),
            s(TOP - GIB, 3 * GIB),
            s(TOP + 8 * GIB, 100 * GIB),
        ];
        let w = want(64 * MIB);
        let steer = plan(&free, w, Mode::Tight).expect("a plan");
        let fits: Vec<Stretch> =
            minus(&free, &steer.holds).into_iter().filter(|f| f.len >= w.size).collect();
        assert_eq!(fits, vec![s(steer.at, w.size + w.slack)]);
        assert_eq!(steer.open, fits);
        assert_eq!(steer.at % w.align, 0);
        for h in &steer.holds {
            assert_eq!((h.base % GRAIN, h.len % GRAIN), (0, 0), "{h:?}");
            assert!(free.iter().any(|f| f.base <= h.base && h.end() <= f.end()), "{h:?} is not free");
        }
    }

    #[test]
    fn plan_tight_never_holds_the_tail_closer_than_the_slack() {
        let free = [s(8 * GIB, GIB)];
        for slack in [0, 2 * MIB, 64 * MIB] {
            let w = Want { slack, ..want(64 * MIB) };
            let steer = plan(&free, w, Mode::Tight).expect("a plan");
            assert_eq!(steer.at, 9 * GIB - w.size - slack, "slack {slack}");
            assert_eq!(steer.holds, vec![s(8 * GIB, GIB - w.size - slack)], "slack {slack}");
        }
        // Less room after the target than the slack: nothing of the tail is held.
        let short = [s(8 * GIB, 100 * MIB)];
        let steer = plan(&short, want(64 * MIB), Mode::Tight).expect("a plan");
        assert_eq!(steer.holds, vec![]);
        assert_eq!(steer.open, vec![s(8 * GIB, 100 * MIB)]);
    }

    #[test]
    fn plan_tight_holds_what_touches_the_target_past_the_window() {
        // The target's stretch runs past the window's end: the part past
        // it is held whatever its size, or a mapping could end above it.
        let free = [s(TOP - 80 * MIB, 96 * MIB)];
        let steer = plan(&free, want(64 * MIB), Mode::Tight).expect("a plan");
        assert_eq!(steer.at, TOP - 80 * MIB);
        assert_eq!(steer.holds, vec![s(TOP, 16 * MIB)]);
    }

    #[test]
    fn plan_refuses_a_fit_that_ends_past_the_window() {
        let free = [s(TOP - 32 * MIB, GIB)];
        for mode in [Mode::Loose, Mode::Tight] {
            assert_eq!(plan(&free, want(64 * MIB), mode), None, "{mode:?}");
        }
    }

    #[test]
    fn plan_refuses_sizes_out_of_range_and_takes_its_upper_bound_from_the_want() {
        let free = [s(8 * GIB, 16 * GIB)];
        for mode in [Mode::Loose, Mode::Tight] {
            assert_eq!(plan(&free, want(LEAST - GRAIN), mode), None);
            assert_eq!(plan(&free, Want { most: 3 * GIB, ..want(0xF000_0000) }, mode), None);
            assert!(plan(&free, Want { most: 0xF000_0000, ..want(0xF000_0000) }, mode).is_some());
            assert_eq!(plan(&free, Want { align: 3 * MIB, ..want(64 * MIB) }, mode), None);
        }
    }

    #[test]
    fn plan_refuses_no_fit() {
        let free = [s(GIB, GIB), s(8 * GIB, 32 * MIB), s(TOP + GIB, GIB)];
        for mode in [Mode::Loose, Mode::Tight] {
            assert_eq!(plan(&free, want(64 * MIB), mode), None, "{mode:?}");
        }
    }

    #[test]
    fn plan_refuses_too_many_holds() {
        let mut free = vec![s(8 * GIB, GIB)];
        free.extend((0..=HOLDS_MOST).map(|i| s(TOP + GIB + i * 2 * GIB, GIB)));
        for mode in [Mode::Loose, Mode::Tight] {
            assert_eq!(plan(&free, want(64 * MIB), mode), None, "{mode:?}");
        }
        free.truncate(HOLDS_MOST + 1);
        assert!(plan(&free, want(64 * MIB), Mode::Loose).is_some());
    }

    #[test]
    fn landing_verdicts() {
        let w = want(64 * MIB);
        assert_eq!(landing(0, w.size, &w), Landing::Refused);
        assert_eq!(landing(8 * GIB, w.size, &w), Landing::Usable(8 * GIB));
        assert_eq!(landing(4 * GIB, w.size, &w), Landing::Usable(4 * GIB));
        assert_eq!(landing(TOP - w.size, w.size, &w), Landing::Usable(TOP - w.size));
        assert_eq!(landing(8 * GIB + GRAIN, w.size, &w), Landing::Misaligned(8 * GIB + GRAIN));
        assert_eq!(landing(2 * GIB, w.size, &w), Landing::OutOfWindow(2 * GIB));
        assert_eq!(landing(4 * GIB - 2 * MIB, w.size, &w), Landing::OutOfWindow(4 * GIB - 2 * MIB));
        // Its end past the window, by the length the mapping really takes.
        assert_eq!(landing(TOP - w.size, w.size + GRAIN, &w), Landing::OutOfWindow(TOP - w.size));
        assert_eq!(landing(TOP + GIB, w.size, &w), Landing::OutOfWindow(TOP + GIB));
        assert_eq!(landing(usize::MAX - GRAIN, w.size, &w), Landing::OutOfWindow(usize::MAX - GRAIN));
    }

    #[test]
    fn room_needs_the_floor_left_after_the_heap() {
        assert!(room(24_000, 4_000, 4_000, 16_000));
        assert!(!room(24_000, 4_001, 4_000, 16_000));
        assert!(!room(24_000, 4_000, 4_001, 16_000));
        assert!(room(24_000, 0, 24_000, 0));
        assert!(!room(24_000, 25_000, 0, 1), "use over the budget");
        assert!(!room(0, 0, 1, 0));
        assert!(!room(u64::MAX, u64::MAX - 1, u64::MAX, u64::MAX), "no overflow");
    }

    #[test]
    fn consumed_names_what_left_the_free_list() {
        let before = [s(GIB, GIB), s(8 * GIB, GIB), s(16 * GIB, GIB)];
        assert_eq!(consumed(&before, &before), vec![]);
        let after = [s(GIB, GIB), s(8 * GIB, 16 * MIB), s(8 * GIB + 80 * MIB, GIB - 80 * MIB)];
        assert_eq!(consumed(&before, &after), vec![s(8 * GIB + 16 * MIB, 64 * MIB), s(16 * GIB, GIB)]);
        // What became free in between is not counted.
        assert_eq!(consumed(&after, &before), vec![]);
    }

    #[test]
    fn off_card_is_a_use_that_grew_by_less_than_nine_tenths_of_the_heap() {
        assert!(!off_card(1000, 1064, 64));
        assert!(!off_card(1000, 1054, 64));
        assert!(off_card(1000, 1053, 64));
        assert!(off_card(1000, 1000, 64));
        assert!(off_card(1000, 900, 64), "the use fell");
        assert!(!off_card(1000, 1000, 0));
    }

    #[test]
    fn the_holds_start_and_end_at_the_calls_asked() {
        let calls = [Call::Heap, Call::Buffer, Call::Map];
        let at = |around: Around| {
            (
                calls.iter().copied().filter(|&c| around.starts(c)).collect::<Vec<_>>(),
                calls.iter().copied().filter(|&c| around.ends(c)).collect::<Vec<_>>(),
            )
        };
        assert_eq!(at(Around::All), (vec![Call::Heap], vec![Call::Map]));
        assert_eq!(at(Around::Heap), (vec![Call::Heap], vec![Call::Heap]));
        assert_eq!(at(Around::Buffer), (vec![Call::Buffer], vec![Call::Buffer]));
        assert_eq!(at(Around::Map), (vec![Call::Map], vec![Call::Map]));
    }

    fn tried() -> Try {
        Try {
            mode: Some(Mode::Tight),
            planned: Some((8 * GIB, 7)),
            pieces: Some(9),
            slow: None,
            take_ms: 0.25,
            held_ms: 1.5,
            cut: false,
            calls_ms: [Some(0.4), Some(0.1), Some(0.9)],
            landed: 8 * GIB,
            extent: Some(s(8 * GIB, 64 * MIB + GRAIN)),
            verdict: Landing::Usable(8 * GIB),
            local: [Some(1000 << 20), Some(1064 << 20)],
            refusal: None,
            took: Default::default(),
            mapped: None,
        }
    }

    #[test]
    fn line_says_the_plan_the_landing_what_it_takes_and_the_cards_use() {
        assert_eq!(
            line(&tried(), 64 * MIB, Some(12)),
            "tight, 64 MiB: planned 0x200000000 under 7 holds (9 reservations taken in 0.25 ms, stood 1.50 ms); \
             calls Heap 0.40 ms, Buffer 0.10 ms, Map 0.90 ms; \
             landed 0x200000000: usable; takes 0x200000000+0x4010000 (64 KiB over its size); \
             card memory in use 1000 -> 1064 MiB; 12 threads"
        );
        let plain = Try {
            mode: None,
            planned: None,
            extent: None,
            local: [None, None],
            verdict: Landing::OutOfWindow(TOP + GIB),
            landed: TOP + GIB,
            ..tried()
        };
        assert_eq!(
            line(&plain, 64 * MIB, None),
            "not steered, 64 MiB: calls Heap 0.40 ms, Buffer 0.10 ms, Map 0.90 ms; \
             landed 0x10040000000: OUT OF THE WINDOW; extent unknown; card memory in use unknown"
        );
        let off = Try { verdict: Landing::Misaligned(8 * GIB + GRAIN), mode: Some(Mode::Loose), ..tried() };
        assert!(line(&off, 64 * MIB, None).contains(": OFF THE LINE;"), "{}", line(&off, 64 * MIB, None));
    }

    #[test]
    fn line_says_holds_released_at_the_limit_and_only_the_calls_made() {
        let t = Try { cut: true, held_ms: 1000.0, ..tried() };
        let said = line(&t, 64 * MIB, None);
        assert!(
            said.contains("(9 reservations taken in 0.25 ms, stood 1000.00 ms, RELEASED AT THE LIMIT before the calls were done);"),
            "{said}"
        );
        let no = NoMap { call: Some(Call::Heap), hresult: 0x8007_000E_u32 as i32, removed: None };
        let t = Try { calls_ms: [Some(2.0), None, None], refusal: Some(no), landed: 0, ..tried() };
        let said = line(&t, 64 * MIB, None);
        assert!(said.ends_with("; calls Heap 2.00 ms; refused at Heap (0x8007000e)"), "{said}");
    }

    #[test]
    fn line_flags_holds_that_stood_over_the_target() {
        let over = line(&Try { held_ms: 1200.0, ..tried() }, 64 * MIB, None);
        assert!(over.contains("stood 1200.00 ms, OVER THE 1 s TARGET"), "{over}");
        let under = line(&Try { held_ms: 300.0, ..tried() }, 64 * MIB, None);
        assert!(!under.contains("OVER THE"), "{under}");
        // The target itself is not over it.
        let at = line(&Try { held_ms: ms(HOLD_TARGET), ..tried() }, 64 * MIB, None);
        assert!(!at.contains("OVER THE"), "{at}");
    }

    #[test]
    fn line_flags_a_heap_the_cards_use_does_not_show() {
        let t = Try { local: [Some(1000 << 20), Some(1010 << 20)], ..tried() };
        let said = line(&t, 64 * MIB, None);
        assert!(said.contains("1000 -> 1010 MiB (GREW BY LESS THAN THE HEAP: likely in the PC's memory)"), "{said}");
        assert!(!line(&tried(), 64 * MIB, None).contains("GREW BY LESS"));
    }

    #[test]
    fn line_says_a_refusal_its_code_and_a_removed_device() {
        let no = NoMap { call: Some(Call::Heap), hresult: 0x8007_000E_u32 as i32, removed: None };
        let t = Try { refusal: Some(no), verdict: Landing::Refused, landed: 0, ..tried() };
        let said = line(&t, 64 * MIB, None);
        assert!(said.ends_with("; refused at Heap (0x8007000e)"), "{said}");
        let gone = NoMap { removed: Some(0x887A_0005_u32 as i32), call: Some(Call::Map), ..no };
        let said = line(&Try { refusal: Some(gone), ..t }, 64 * MIB, None);
        assert!(said.ends_with("; refused at Map (0x8007000e), DEVICE REMOVED (0x887a0005)"), "{said}");
    }

    #[test]
    fn parse_slow_lifts_the_limit_on_the_downward_search() {
        let c = parse(Some("probe,slow"));
        assert!(c.probe && c.slow, "{c:?}");
        assert!(!parse(Some("probe")).slow);
    }

    #[test]
    fn crossing_is_down_to_the_nearest_open_fit_when_none_is_above() {
        let w = want(64 * MIB);
        let loose = Steer { mode: Mode::Loose, at: 8 * GIB, open: vec![s(8 * GIB, GIB), s(32 * GIB, GIB)], holds: vec![] };
        // A fit at or above the start: the search goes up to it, crossing nothing.
        assert_eq!(crossing(8 * GIB, &loose, &w), 0);
        assert_eq!(crossing(16 * GIB, &loose, &w), 0);
        assert_eq!(crossing(32 * GIB + GIB / 2, &loose, &w), 0);
        // None above: down past what is taken to the top of the nearest fit.
        assert_eq!(crossing(40 * GIB, &loose, &w), 7 * GIB);
        assert_eq!(crossing(TOP + GIB, &loose, &w), TOP + GIB - 33 * GIB);
        // The start inside a stretch, too near its end for the size: the fit
        // just under the start crosses nothing taken.
        assert_eq!(crossing(33 * GIB - 32 * MIB, &loose, &w), 0);
    }

    #[test]
    fn crossing_for_a_tight_plan_is_down_to_its_one_open_stretch() {
        let w = want(64 * MIB);
        let tight = Steer { mode: Mode::Tight, at: 8 * GIB, open: vec![s(8 * GIB, 128 * MIB)], holds: vec![] };
        assert_eq!(crossing(TOP + GIB, &tight, &w), TOP + GIB - 8 * GIB - 128 * MIB);
        assert_eq!(crossing(16 * GIB, &tight, &w), 16 * GIB - 8 * GIB - 128 * MIB);
        assert_eq!(crossing(8 * GIB, &tight, &w), 0);
        assert_eq!(crossing(4 * GIB, &tight, &w), 0);
        // No start known (the reservation was refused), or nothing open: no estimate holds.
        assert_eq!(crossing(0, &tight, &w), usize::MAX);
        assert_eq!(crossing(TOP, &Steer { open: vec![], ..tight }, &w), usize::MAX);
    }

    #[test]
    fn walk_plan_steps_down_the_free_stretches_under_the_start_to_the_floor() {
        let free = [
            s(8 * GIB, GIB),
            s(TOP - GIB, 9 * GIB),
            s(TOP + 10 * GIB, 4 * GIB),
            s(TOP + 16 * GIB, 14 * GIB),
            s(TOP + 40 * GIB, 100 * GIB),
        ];
        let (targets, holds) = walk_plan(&free, TOP + 24 * GIB, TOP, 8 * GIB).expect("a plan");
        assert_eq!(targets, vec![s(TOP + 16 * GIB, 8 * GIB), s(TOP + 10 * GIB, 4 * GIB), s(TOP, 8 * GIB)]);
        // Held: everything free at or above the start, and what touches a
        // step under the floor. The short stretch far under it takes no step.
        assert_eq!(holds, vec![s(TOP - GIB, GIB), s(TOP + 24 * GIB, 6 * GIB), s(TOP + 40 * GIB, 100 * GIB)]);
    }

    /// The later steps of a walk that could take step `i`'s reservation,
    /// written apart from the code under test.
    fn later_fits(targets: &[Stretch], i: usize) -> Vec<Stretch> {
        targets[i + 1..].iter().copied().filter(|t| t.len >= targets[i].len).collect()
    }

    #[test]
    fn walk_plan_leaves_each_step_its_stretch_as_the_only_fit() {
        let free = [
            s(GIB, GIB),
            s(8 * GIB, 40 * GIB),
            s(100 * GIB, 2 * GIB),
            s(TOP - 16 * GIB, 24 * GIB),
            s(TOP + 9 * GIB, GIB),
            s(TOP + 12 * GIB, 6 * GIB),
            s(TOP + 20 * GIB, 105 * GIB),
        ];
        let (targets, holds) = walk_plan(&free, TOP + 25 * GIB, TOP, 8 * GIB).expect("a plan");
        assert_eq!(targets, vec![s(TOP + 20 * GIB, 5 * GIB), s(TOP + 12 * GIB, 6 * GIB), s(TOP, 8 * GIB)]);
        for (i, t) in targets.iter().enumerate() {
            // Taken at step `i`: the holds, the steps before it (kept), and
            // the later steps that could take it (held for this step).
            let mut taken = holds.clone();
            taken.extend(&targets[..i]);
            taken.extend(later_fits(&targets, i));
            let fits: Vec<Stretch> = minus(&free, &taken).into_iter().filter(|f| f.len >= t.len).collect();
            assert_eq!(fits, vec![*t], "step {i}");
        }
        for h in &holds {
            assert_eq!((h.base % GRAIN, h.len % GRAIN), (0, 0), "{h:?}");
            assert!(free.iter().any(|f| f.base <= h.base && h.end() <= f.end()), "{h:?} is not free");
        }
        // What cannot take any step stays free for the other threads.
        assert!(holds.iter().all(|h| h.base != GIB && h.base != 100 * GIB && h.base != TOP + 9 * GIB), "{holds:?}");
    }

    #[test]
    fn walk_plan_refusals_and_edges() {
        let free = [s(TOP + GIB, 4 * GIB), s(TOP + 20 * GIB, 4 * GIB)];
        // A start at or under the floor: nothing to do.
        assert_eq!(walk_plan(&free, TOP, TOP, 8 * GIB), Some((vec![], vec![])));
        // A walk that would cross more taken addresses than allowed.
        assert_eq!(walk_plan(&free, TOP + 20 * GIB, TOP, 8 * GIB), None);
        // Nothing free under the start.
        assert_eq!(walk_plan(&[s(TOP + 20 * GIB, GIB)], TOP + 20 * GIB, TOP, 64 * GIB), None);
        // A stretch under the smallest step is passed over, not a step.
        let slivers = [s(TOP + GIB, 4 * GIB), s(TOP + 6 * GIB, 4 * GIB - GRAIN), s(TOP + 11 * GIB, 4 * GIB)];
        let (targets, holds) = walk_plan(&slivers, TOP + 15 * GIB, TOP, 8 * GIB).expect("a plan");
        assert_eq!(targets, vec![s(TOP + 11 * GIB, 4 * GIB), s(TOP + GIB, 4 * GIB)]);
        assert_eq!(holds, vec![]);
        assert_eq!(WALK_STEP_LEAST, 4 * GIB);
    }

    #[test]
    fn walk_plan_covers_a_start_hundreds_of_gib_above_the_window() {
        // One free stretch from under the window's end to far above the start.
        let free = [s(TOP - GIB, 2000 * GIB)];
        let start = TOP + 577 * GIB;
        let (targets, holds) = walk_plan(&free, start, TOP, WALK_CROSS_MOST).expect("a plan");
        assert_eq!(targets, vec![s(TOP, 577 * GIB)]);
        assert_eq!(holds, vec![s(TOP - GIB, GIB), s(start, 2000 * GIB - GIB - 577 * GIB)]);
        // The same distance with 100 GiB of it taken, in the way: past the budget.
        let cut = [s(TOP - GIB, 201 * GIB), s(TOP + 300 * GIB, 1000 * GIB)];
        assert_eq!(walk_plan(&cut, start, TOP, WALK_CROSS_MOST), None);
    }

    #[test]
    fn walk_plan_counts_the_taken_addresses_crossed_over_the_whole_walk() {
        // Two gaps of 5 GiB under the start, each under the 8 GiB allowed, 10 GiB in all.
        let free = [s(TOP, 4 * GIB), s(TOP + 9 * GIB, 4 * GIB), s(TOP + 18 * GIB, 100 * GIB)];
        assert_eq!(walk_plan(&free, TOP + 18 * GIB, TOP, 8 * GIB), None);
        // Exactly what is allowed is allowed; a grain less is not.
        assert!(walk_plan(&free, TOP + 18 * GIB, TOP, 10 * GIB).is_some());
        assert_eq!(walk_plan(&free, TOP + 18 * GIB, TOP, 10 * GIB - GRAIN), None);
    }

    #[test]
    fn walk_plan_keeps_to_its_most_steps_and_holds() {
        // Stretches of 4 GiB a grain apart under the start: one step each.
        let steps = |n: usize| (0..n).map(|i| s(TOP + i * (4 * GIB + GRAIN), 4 * GIB)).collect::<Vec<_>>();
        let start = |n: usize| TOP + n * (4 * GIB + GRAIN);
        assert_eq!(walk_plan(&steps(WALK_STEPS), start(WALK_STEPS), TOP, GIB).map(|p| p.0.len()), Some(WALK_STEPS));
        assert_eq!(walk_plan(&steps(WALK_STEPS + 1), start(WALK_STEPS + 1), TOP, GIB), None);
        // One step under the start, and grains two grains apart at and above it: one hold each.
        let above = |n: usize| {
            let mut free = vec![s(TOP, 4 * GIB)];
            free.extend((0..n).map(|i| s(TOP + 4 * GIB + i * 2 * GRAIN, GRAIN)));
            free
        };
        assert_eq!(walk_plan(&above(HOLDS_MOST), TOP + 4 * GIB, TOP, GIB).map(|p| p.1.len()), Some(HOLDS_MOST));
        assert_eq!(walk_plan(&above(HOLDS_MOST + 1), TOP + 4 * GIB, TOP, GIB), None);
    }

    #[test]
    fn walk_also_names_the_later_steps_that_could_take_a_step() {
        let targets = [s(TOP + 20 * GIB, 5 * GIB), s(TOP + 12 * GIB, 6 * GIB), s(TOP + 6 * GIB, 4 * GIB), s(TOP, 5 * GIB)];
        for i in 0..targets.len() {
            assert_eq!(walk_also(&targets, i), later_fits(&targets, i), "step {i}");
        }
        assert_eq!(walk_also(&targets, 0), vec![targets[1], targets[3]]);
        assert_eq!(walk_also(&targets, 1), vec![]);
    }

    /// A free stretch of 1 GiB far from where the process's searches start
    /// (the middle of the largest free stretch), for reservations at
    /// addresses of a test's own choosing: nothing else lands there.
    fn far() -> Stretch {
        let largest = free_stretches(user_top()).into_iter().max_by_key(|f| f.len).expect("a free stretch");
        s((largest.base + largest.len / 2) / GIB * GIB, GIB)
    }

    pub(crate) fn reserve_at(at: usize, len: usize) -> usize {
        // SAFETY: reserves addresses only.
        unsafe { VirtualAlloc(at as *const _, len, MEM_RESERVE, PAGE_NOACCESS) as usize }
    }

    pub(crate) fn state(at: usize) -> u32 {
        query(at).expect("a query").State
    }

    #[test]
    fn walk_steps_moved_when_every_step_lands_and_the_start_follows() {
        let _one = one();
        let f = far();
        let targets = [s(f.base + 512 * MIB, 64 * MIB), s(f.base, 64 * MIB)];
        let seen = std::cell::RefCell::new(Vec::new());
        let walk = walk_steps(f.end(), &targets, &[], HOLD_MOST, &|| f.base, &|t| {
            seen.borrow_mut().push(t);
            reserve_at(t.base, t.len)
        });
        assert!(matches!(walk, Walk::Moved { from, to, steps: 2, .. } if from == f.end() && to == f.base), "{walk:x?}");
        assert_eq!(*seen.borrow(), targets);
        assert!(targets.iter().all(|t| state(t.base) == MEM_FREE), "a step's reservation was left");
        assert_eq!(live_holds(), 0);
    }

    #[test]
    fn walk_steps_not_moved_when_the_start_stays_above_the_last_step() {
        let _one = one();
        let f = far();
        let targets = [s(f.base, 64 * MIB)];
        // Every step lands, and searches start where they did, or anywhere above the last step's base.
        for now in [f.end(), f.base + GRAIN, 0] {
            let walk = walk_steps(f.end(), &targets, &[], HOLD_MOST, &|| now, &|t| reserve_at(t.base, t.len));
            assert_eq!(walk, Walk::Not { from: f.end(), why: NoWalk::Stayed(now) }, "{now:#x}");
            assert_eq!(state(f.base), MEM_FREE);
        }
    }

    #[test]
    fn walk_steps_gives_up_and_releases_at_a_step_that_lands_elsewhere_or_is_refused() {
        let _one = one();
        let f = far();
        let targets = [s(f.base + 512 * MIB, 64 * MIB), s(f.base + 128 * MIB, 64 * MIB), s(f.base, 64 * MIB)];
        let other = f.base + 256 * MIB;
        let seen = std::cell::Cell::new(0);
        let walk = walk_steps(f.end(), &targets, &[], HOLD_MOST, &|| panic!("the start is not asked"), &|t| {
            seen.set(seen.get() + 1);
            if t == targets[0] { reserve_at(t.base, t.len) } else { reserve_at(other, t.len) }
        });
        assert_eq!(walk, Walk::Not { from: f.end(), why: NoWalk::Elsewhere(other) });
        assert_eq!(seen.get(), 2, "no step after the one that landed elsewhere");
        for at in [targets[0].base, other, targets[2].base] {
            assert_eq!(state(at), MEM_FREE, "{at:#x} was left reserved");
        }
        let walk = walk_steps(f.end(), &targets, &[], HOLD_MOST, &|| panic!("the start is not asked"), &|_| 0);
        assert_eq!(walk, Walk::Not { from: f.end(), why: NoWalk::Refused });
    }

    #[test]
    fn walk_steps_holds_the_later_steps_that_could_take_a_step_while_it_is_made() {
        let _one = one();
        let f = far();
        let targets = [s(f.base + 512 * MIB, 64 * MIB), s(f.base + 256 * MIB, 128 * MIB), s(f.base, 64 * MIB)];
        let holds = [s(f.base + 768 * MIB, 64 * MIB)];
        let seen = std::cell::RefCell::new(Vec::new());
        let walk = walk_steps(f.end(), &targets, &holds, HOLD_MOST, &|| f.base, &|t| {
            seen.borrow_mut().push([holds[0].base, targets[1].base, targets[2].base].map(state));
            reserve_at(t.base, t.len)
        });
        assert!(matches!(walk, Walk::Moved { .. }), "{walk:x?}");
        // The walk's holds stand at every step; a later step is held while
        // one it could take is made, and free when its own turn comes.
        assert_eq!(
            *seen.borrow(),
            vec![
                [MEM_RESERVE, MEM_RESERVE, MEM_RESERVE],
                [MEM_RESERVE, MEM_FREE, MEM_FREE],
                [MEM_RESERVE, MEM_RESERVE, MEM_FREE]
            ]
        );
        assert_eq!(live_holds(), 0);
        assert_eq!([holds[0].base, targets[1].base, targets[2].base].map(state), [MEM_FREE; 3]);
    }

    #[test]
    fn walk_steps_makes_no_step_once_the_holds_stood_their_longest_or_could_not_be_taken() {
        let _one = one();
        let f = far();
        let targets = [s(f.base + 512 * MIB, 64 * MIB), s(f.base, 64 * MIB)];
        let seen = std::cell::Cell::new(0);
        let walk = walk_steps(f.end(), &targets, &[], Duration::from_millis(10), &|| f.base, &|t| {
            seen.set(seen.get() + 1);
            std::thread::sleep(Duration::from_millis(40));
            reserve_at(t.base, t.len)
        });
        assert_eq!(walk, Walk::Not { from: f.end(), why: NoWalk::Slow });
        assert_eq!(seen.get(), 1);
        assert_eq!(state(targets[0].base), MEM_FREE);
        // A hold off the 64 KiB lines cannot be taken: no step is made.
        let off = [s(f.base + 768 * MIB + 4096, GRAIN)];
        let walk = walk_steps(f.end(), &targets, &off, HOLD_MOST, &|| f.base, &|_| panic!("a step without the holds"));
        assert_eq!(walk, Walk::Not { from: f.end(), why: NoWalk::Holds });
        assert_eq!(live_holds(), 0);
    }

    #[test]
    fn plug_plan_is_what_is_free_from_the_landing_to_the_windows_end() {
        let free = [s(8 * GIB, GIB), s(TOP - 3 * GIB, GIB), s(TOP - GIB, 3 * GIB)];
        assert_eq!(plug_plan(&free, TOP - 4 * GIB, TOP, 8 * GIB), Some(vec![s(TOP - 3 * GIB, GIB), s(TOP - GIB, GIB)]));
        assert_eq!(
            plug_plan(&free, TOP - 2 * GIB - 512 * MIB, TOP, 8 * GIB),
            Some(vec![s(TOP - 2 * GIB - 512 * MIB, 512 * MIB), s(TOP - GIB, GIB)])
        );
        assert_eq!(plug_plan(&[], TOP - GIB, TOP, 8 * GIB), Some(vec![]));
        // More than the most: no plug (the landing was low in the window).
        assert_eq!(plug_plan(&free, 4 * GIB, TOP, GIB), None);
        // Exactly the most is plugged; a grain over is not.
        assert_eq!(plug_plan(&free, TOP - GIB, TOP, GIB), Some(vec![s(TOP - GIB, GIB)]));
        assert_eq!(plug_plan(&free, TOP - GIB, TOP, GIB - GRAIN), None);
    }

    #[test]
    fn plug_line_says_where_searches_start_after_it() {
        assert_eq!(
            plug_line(Some((4096 * MIB, 1)), TOP, 4 * GIB, TOP),
            "plugged 4096 MiB of free addresses up to the window's end in 1 reservations, kept for the run; base-less \
             searches start at 0x10000000000 now, outside the window"
        );
        let inside = plug_line(None, TOP - GIB, 4 * GIB, TOP);
        assert!(
            inside.starts_with("NOT PLUGGED")
                && inside.ends_with("INSIDE THE WINDOW: later reservations of the process land there"),
            "{inside}"
        );
        // The window's own edges, and a start under the window: reservations
        // go up from there, through what the title takes its low memory from.
        assert!(plug_line(None, 4 * GIB, 4 * GIB, TOP).ends_with("land there"));
        assert!(plug_line(None, TOP - GRAIN, 4 * GIB, TOP).ends_with("land there"));
        assert!(plug_line(None, TOP + GRAIN, 4 * GIB, TOP).ends_with("outside the window"));
        let under = plug_line(Some((0, 0)), 4 * GIB - GRAIN, 4 * GIB, TOP);
        assert!(under.ends_with("UNDER THE WINDOW: later reservations of the process land under it, then in it"), "{under}");
        // No start known: nothing is said of it.
        assert_eq!(plug_line(Some((MIB, 1)), 0, 4 * GIB, TOP), "plugged 1 MiB of free addresses up to the window's end in 1 reservations, kept for the run");
    }

    #[test]
    fn plug_start_is_the_lowest_place_in_the_window_the_start_can_have_reached() {
        let w = want(64 * MIB);
        let (l, t) = (TOP - 4 * GIB + GRAIN, TOP - 2 * GIB);
        // Tight landed above loose: the loose landing is where searches start.
        assert_eq!(plug_start(&[l, t], TOP + 300 * GIB, &w), Some(l));
        assert_eq!(plug_start(&[t, l], 0, &w), Some(l));
        // Where searches start now, when that is in the window and lower, or no landing is known.
        assert_eq!(plug_start(&[t], l, &w), Some(l));
        assert_eq!(plug_start(&[], l, &w), Some(l));
        // What lies outside the window is not a place to plug from.
        assert_eq!(plug_start(&[GIB, TOP + GIB, t], 2 * GIB, &w), Some(t));
        assert_eq!(plug_start(&[TOP, 4 * GIB - GRAIN], TOP, &w), None);
        assert_eq!(plug_start(&[4 * GIB], TOP - GRAIN, &w), Some(4 * GIB));
        assert_eq!(plug_start(&[], 0, &w), None);
        // No address is known as 0, also where the window starts at 0.
        assert_eq!(plug_start(&[0, t], 0, &Want { lowest: 0, ..w }), Some(t));
    }

    #[test]
    fn gate_refuses_in_order_before_anything_is_made() {
        let figures = || Some([24_000 << 20, 4_000 << 20]);
        let ok = || gate(false, 24 << 30, true, &figures, 64 << 20, &|| true);
        assert_eq!(ok(), Ok(()));
        let asked = || -> Option<[u64; 2]> { panic!("figures asked of a host already refused") };
        assert_eq!(gate(true, 24 << 30, true, &asked, 64 << 20, &|| true), Err("not made under Wine".to_owned()));
        assert_eq!(gate(false, 0, true, &asked, 64 << 20, &|| true), Err("the card has no memory of its own".to_owned()));
        // No GPU_UPLOAD heaps: said here, not after a walk and a try.
        assert_eq!(gate(false, 24 << 30, false, &asked, 64 << 20, &|| true), Err("the host has no GPU_UPLOAD heaps".to_owned()));
        assert_eq!(
            gate(false, 24 << 30, true, &|| None, 64 << 20, &|| true),
            Err("the system gives no figures for the card's memory".to_owned())
        );
        let no_room = Err("no room: 3840 MiB wanted with 4000 of 24000 MiB in use".to_owned());
        assert_eq!(gate(false, 24 << 30, true, &figures, 3840 << 20, &|| false), no_room);
        assert_eq!(gate(false, 24 << 30, true, &|| Some([24_000 << 20, 4_000 << 20]), 3840 << 20, &|| true), Ok(()));
        assert_eq!(
            gate(false, 24 << 30, true, &|| Some([24_000 << 20, 20_000 << 20]), 3840 << 20, &|| true),
            Err("no room: 3840 MiB wanted with 20000 of 24000 MiB in use".to_owned())
        );
    }

    #[test]
    fn probe_want_is_the_titles_window_and_slow_lifts_the_limit() {
        let w = probe_want(parse(Some("probe")), 0xF000_0000);
        let window = Want { size: 0xF000_0000, align: 2 * MIB, lowest: 4 * GIB, end: TOP, most: 0xF000_0000, slack: SLACK, hold_low: true, down_most: DOWN_MOST };
        assert_eq!(w, window);
        assert_eq!(probe_want(parse(Some("probe,slow")), 0xF000_0000), Want { down_most: usize::MAX, ..window });
    }

    /// A stand-in for a mapping: a plain reservation at an address of the
    /// test's choosing, released when dropped.
    #[derive(Debug)]
    pub(crate) struct Res(pub(crate) usize);

    impl Lands for Res {
        fn at(&self) -> usize {
            self.0
        }
    }

    impl Drop for Res {
        fn drop(&mut self) {
            // SAFETY: releases the reservation `res` made.
            unsafe { VirtualFree(self.0 as *mut _, 0, MEM_RELEASE) };
        }
    }

    /// The three calls told in order, the reservation of `len` at `at` made as the heap's.
    pub(crate) fn res(each: &mut dyn FnMut(Call, bool), at: usize, len: usize) -> Result<Res, NoMap> {
        each(Call::Heap, false);
        let got = reserve_at(at, len);
        each(Call::Heap, true);
        for call in [Call::Buffer, Call::Map] {
            each(call, false);
            each(call, true);
        }
        if got == at { Ok(Res(at)) } else { Err(NoMap { call: Some(Call::Heap), hresult: -1, removed: None }) }
    }

    /// A window that ends 64 GiB under where searches start, with its last
    /// GiB free, and no downward search allowed: a steering there is made
    /// only if the limit is raised. `None` (said) where the process has no
    /// such place.
    pub(crate) fn under_the_start() -> Option<Want> {
        let start = search_start();
        let end = start.saturating_sub(64 * GIB) / (2 * MIB) * (2 * MIB);
        if start < 128 * GIB || !free_now(s(end - GIB, GIB)) {
            println!("searches start at {start:#x}: no free window 64 GiB under it to test with");
            return None;
        }
        Some(Want { lowest: 0, end, down_most: 0, ..want(64 * MIB) })
    }

    #[test]
    fn steer_still_steers_when_the_walk_failed_and_only_then_past_the_callers_limit() {
        let _one = one();
        let Some(w) = under_the_start() else { return };
        let at = w.end - 256 * MIB;
        let failed = || Walk::Not { from: search_start(), why: NoWalk::Stayed(search_start()) };
        let mut said = Vec::new();
        let steered: Steered<Res> =
            steer_with(&w, Around::Heap, Some(&failed), &mut |s| said.push(s), &|| None, &|each| res(each, at, w.size));
        assert!(said[0].contains("NOT MOVED (Stayed("), "{said:?}");
        assert!(said[1].starts_with("loose") && said[1].contains(": usable") && !said[1].contains("NOT STEERED"), "{said:?}");
        assert_eq!(steered.usable.as_ref().map(|t| t.landed), Some(at));
        assert_eq!((steered.landed.clone(), steered.released.clone()), (vec![at], vec![]));
        assert_eq!(state(at), MEM_RESERVE, "the usable mapping is alive in what steer gives");
        drop(steered);
        assert_eq!(state(at), MEM_FREE);
        // No walk asked, or a walk that says it moved the start: the caller's limit stands.
        let moved = || Walk::Moved { from: search_start(), to: w.end, steps: 1, ms: 0.1 };
        for walk in [None, Some(&moved as &dyn Fn() -> Walk)] {
            let mut said = Vec::new();
            let steered: Steered<Res> =
                steer_with(&w, Around::Heap, walk, &mut |s| said.push(s), &|| None, &|_| panic!("steered past the limit"));
            assert!(said.last().is_some_and(|s| s.contains("NOT STEERED")), "{said:?}");
            assert!(steered.usable.is_none() && steered.landed.is_empty());
        }
        assert_eq!(live_holds(), 0);
    }

    #[test]
    fn steer_tells_every_landing_and_what_it_released_when_tight_lands_above_loose() {
        let _one = one();
        let Some(w) = under_the_start() else { return };
        let w = Want { down_most: usize::MAX, ..w };
        // Loose lands off the line; tight where its plan says, higher.
        let loose = w.end - 512 * MIB + GRAIN;
        let calls = std::cell::Cell::new(0);
        let mut said = Vec::new();
        let steered: Steered<Res> = steer_with(&w, Around::Heap, None, &mut |s| said.push(s), &|| None, &|each| {
            calls.set(calls.get() + 1);
            let at = if calls.get() == 1 { loose } else { plan(&free_stretches(user_top()), w, Mode::Tight).expect("a tight plan").at };
            res(each, at, w.size)
        });
        let tight = w.end - w.size - w.slack;
        assert!(said[0].starts_with("loose") && said[0].contains("OFF THE LINE"), "{said:?}");
        assert!(said[1].starts_with("tight") && said[1].contains(": usable"), "{said:?}");
        assert_eq!(steered.usable.as_ref().map(|t| t.landed), Some(tight));
        assert_eq!(steered.landed, vec![loose, tight]);
        assert_eq!(steered.released, vec![s(loose, w.size)]);
        assert_eq!((state(loose), state(tight)), (MEM_FREE, MEM_RESERVE));
        // The plug starts at the loose landing, not at the mapping that is kept.
        assert_eq!(plug_start(&steered.landed, 0, &w), Some(loose));
        drop(steered);
        // Off the line both times: nothing usable, nothing left mapped, both told.
        let (calls, mut said) = (std::cell::Cell::new(0), Vec::new());
        let steered: Steered<Res> = steer_with(&w, Around::Heap, None, &mut |s| said.push(s), &|| None, &|each| {
            calls.set(calls.get() + 1);
            res(each, if calls.get() == 1 { loose } else { tight + GRAIN }, w.size)
        });
        assert!(steered.usable.is_none(), "{said:?}");
        assert_eq!(steered.landed, vec![loose, tight + GRAIN]);
        assert_eq!(steered.released, vec![s(loose, w.size), s(tight + GRAIN, w.size)]);
        assert_eq!((state(loose), state(tight + GRAIN)), (MEM_FREE, MEM_FREE));
        assert_eq!(live_holds(), 0);
    }

    #[test]
    fn wait_free_waits_for_a_range_to_be_released_and_no_longer() {
        let _one = one();
        let f = far();
        let range = s(f.base, 64 * MIB);
        let spot = range.base + 32 * MIB;
        assert!(free_now(range));
        assert_eq!(reserve_at(spot, GRAIN), spot);
        assert!(!free_now(range) && free_now(s(range.base, 32 * MIB)) && !free_now(s(spot, GRAIN)));
        let began = Instant::now();
        assert_eq!(wait_free(range, Duration::from_millis(30), Duration::from_millis(1)), None);
        assert!(began.elapsed() >= Duration::from_millis(30) && began.elapsed() < Duration::from_secs(2));
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(40));
                // SAFETY: releases the reservation made above.
                unsafe { VirtualFree(spot as *mut _, 0, MEM_RELEASE) };
            });
            let waited = wait_free(range, Duration::from_secs(20), Duration::from_millis(1)).expect("released in time");
            assert!(waited >= Duration::from_millis(20), "{waited:?}");
        });
        assert!(free_now(range));
    }

    #[test]
    fn late_plug_reserves_a_released_mappings_addresses_once_they_read_free() {
        let _one = one();
        let f = far();
        let range = s(f.base + 128 * MIB, 64 * MIB);
        assert_eq!(reserve_at(range.base, range.len), range.base);
        let (plug, said) = late_plug(range, Duration::from_millis(30), Duration::from_millis(1));
        assert!(plug.is_none() && said.contains("NOT FREE") && said.ends_with("not plugged; a reservation with no base may land there once they are"), "{said}");
        let (plug, said) = std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(40));
                // SAFETY: releases the reservation made above.
                unsafe { VirtualFree(range.base as *mut _, 0, MEM_RELEASE) };
            });
            late_plug(range, Duration::from_secs(20), Duration::from_millis(1))
        });
        let plug = plug.expect("the late plug");
        assert!(said.contains("read free") && said.ends_with("plugged 64 MiB, kept for the run"), "{said}");
        assert_eq!((plug.bytes(), state(range.base), state(range.end() - GRAIN)), (range.len, MEM_RESERVE, MEM_RESERVE));
        drop(plug);
        assert!(free_now(range));
    }

    /// What the probe keeps for the run, released: a test's plugs are its own.
    pub(crate) fn unkeep() {
        KEPT.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
    }

    #[test]
    fn plug_after_plugs_from_the_lowest_landing_and_keeps_it_for_the_run() {
        let _one = one();
        let Some(w) = under_the_start() else { return };
        let (loose, tight) = (w.end - 512 * MIB + GRAIN, w.end - 128 * MIB);
        let kept = Res(reserve_at(tight, w.size));
        assert_eq!(kept.0, tight);
        let mut said = Vec::new();
        plug_after(&[loose, tight], &[s(loose, w.size)], &w, &mut |s| said.push(s));
        assert_eq!(said.len(), 1, "{said:?}");
        // From the loose landing to the window's end, but for the mapping: a grain under 512 - 64 MiB.
        assert!(said[0].starts_with("plugged 447 MiB of free addresses up to the window's end in 2 reservations, kept"), "{said:?}");
        for at in [loose, tight - GRAIN, tight + w.size, w.end - GRAIN] {
            assert_eq!(state(at), MEM_RESERVE, "{at:#x} is not plugged");
        }
        assert_eq!((state(loose - GRAIN), state(w.end)), (MEM_FREE, MEM_FREE), "plugged outside its range");
        // Nothing landed in the window and searches do not start there: nothing is reserved.
        let mut said = Vec::new();
        plug_after(&[], &[], &Want { end: w.end - GIB, ..w }, &mut |s| said.push(s));
        assert!(said.len() == 1 && said[0].starts_with("nothing to plug"), "{said:?}");
        assert_eq!(state(w.end - GIB - GRAIN), MEM_FREE);
        unkeep();
        assert_eq!(state(loose), MEM_FREE);
        assert_eq!(live_holds(), 0);
    }

    #[test]
    fn plug_after_plugs_a_released_mapping_whose_addresses_are_freed_late() {
        let _one = one();
        let Some(w) = under_the_start() else { return };
        // A released mapping the "driver" still holds, a grain off the 64 KiB lines' start and end.
        let range = s(w.end - 256 * MIB, 64 * MIB);
        assert_eq!(reserve_at(range.base, range.len), range.base);
        let kept = || KEPT.lock().unwrap_or_else(std::sync::PoisonError::into_inner).len();
        let before = kept();
        let mut said = Vec::new();
        let asked = [s(range.base + 4096, range.len - 8192)];
        plug_after_within(&[range.base], &asked, &w, Duration::from_millis(20), Duration::from_secs(20), &mut |s| said.push(s));
        assert!(said[0].contains("are not free 20 ms after its release: plugged without them; looked at again for 20 s"), "{said:?}");
        // Plugged around it meanwhile: 256 MiB less the mapping's 64.
        assert!(said[1].starts_with("plugged 192 MiB"), "{said:?}");
        assert_eq!((said.len(), kept()), (2, before + 1));
        // The driver frees it: the thread plugs its whole 64 KiB lines and keeps them.
        // SAFETY: releases the reservation made above.
        unsafe { VirtualFree(range.base as *mut _, 0, MEM_RELEASE) };
        let began = Instant::now();
        while kept() < before + 2 && began.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(kept(), before + 2, "the late plug was not taken and kept");
        assert_eq!((state(range.base), state(range.end() - GRAIN)), (MEM_RESERVE, MEM_RESERVE));
        unkeep();
        assert!(free_now(s(range.base, 256 * MIB)));
        // A released mapping outside the window is not waited for.
        let mut said = Vec::new();
        let held = Res(reserve_at(w.end + GIB, 64 * MIB));
        plug_after_within(&[], &[s(held.0, 64 * MIB)], &w, Duration::from_secs(20), Duration::from_secs(20), &mut |s| said.push(s));
        assert!(said.len() == 1 && said[0].starts_with("nothing to plug"), "{said:?}");
    }

    #[test]
    fn the_probe_walks_unless_told_not_to_and_keeps_its_plugs_over_the_released_mapping() {
        let _one = one();
        let Some(w) = under_the_start() else { return };
        let at = w.end - 256 * MIB;
        let mut said = Vec::new();
        probe_with(parse(Some("probe")), &w, &mut |s| said.push(s), &|| None, &|each| res(each, at, w.size));
        // The walk is tried first; whatever it did, the steering is made (the limit is 0 here).
        assert!(said[0].starts_with("base-less searches start"), "{said:?}");
        assert!(said[1].starts_with("loose") && said[1].contains(": usable"), "{said:?}");
        // Plugged while the mapping lived, then over its own addresses once it was released.
        assert!(said[2].starts_with("plugged 192 MiB"), "{said:?}");
        assert!(said[3].starts_with("released; 0 holds left standing"), "{said:?}");
        assert!(said[4].starts_with("plugged 64 MiB"), "{said:?}");
        assert_eq!(said.len(), 5, "{said:?}");
        for at in [at, at + w.size, w.end - GRAIN] {
            assert_eq!(state(at), MEM_RESERVE, "{at:#x} is not kept plugged after the probe");
        }
        unkeep();
        assert!(free_now(s(at, 256 * MIB)));
        // `no-walk`: no walk line, and the caller's limit stands.
        let mut said = Vec::new();
        probe_with::<Res>(parse(Some("probe,no-walk")), &w, &mut |s| said.push(s), &|| None, &|_| panic!("steered past the limit"));
        assert!(said[0].starts_with("loose") && said[0].contains("NOT STEERED"), "{said:?}");
        assert!(said.iter().all(|s| !s.starts_with("base-less searches start")), "{said:?}");
        assert_eq!(live_holds(), 0);
    }

    #[test]
    fn parse_no_walk() {
        assert!(parse(Some("probe,no-walk")).no_walk);
        assert!(!parse(Some("probe")).no_walk);
    }

    #[test]
    fn parse_taken_routes() {
        assert_eq!(parse(Some("taken")).taken, Some(Route::Rings));
        assert_eq!(parse(Some("taken-all")).taken, Some(Route::All));
        assert_eq!(parse(Some("probe")).taken, None);
        assert_eq!(parse(None).taken, None);
        assert_eq!((Route::Rings.region_bytes(), Route::All.region_bytes()), (64 << 20, 1 << 30));
        use crate::wcheap::Kind;
        assert!(Route::Rings.routes(Kind::TakenRing) && !Route::Rings.routes(Kind::Taken));
        assert!(Route::All.routes(Kind::TakenRing) && Route::All.routes(Kind::Taken));
        for kind in [Kind::Mirrored, Kind::Object, Kind::ReadbackObject, Kind::Borrowed, Kind::Texture] {
            assert!(!Route::All.routes(kind), "{kind:?}");
        }
    }

    #[test]
    fn walk_line_says_what_the_walk_did() {
        assert_eq!(
            walk_line(Walk::Moved { from: 0x1c5_0000_0000, to: 0x100_0000_0000, steps: 2, ms: 3.5 }),
            "base-less searches started at 0x1c500000000: moved to 0x10000000000 in 2 reservations, 3.50 ms"
        );
        assert_eq!(
            walk_line(Walk::NotNeeded(0xff_0000_0000)),
            "base-less searches start at 0xff00000000: at or under the window's end already"
        );
        assert_eq!(
            walk_line(Walk::Not { from: 0x1c5_0000_0000, why: NoWalk::NoPlan }),
            "base-less searches start at 0x1c500000000: NOT MOVED (NoPlan); the steering makes the system search \
             downward from there, seconds a TiB, once, every other thread's reservations waiting"
        );
    }

    #[test]
    fn the_limit_on_the_downward_search_after_the_walk() {
        let moved = Walk::Moved { from: TOP + 577 * GIB, to: TOP, steps: 1, ms: 2.0 };
        let not = Walk::Not { from: TOP + 577 * GIB, why: NoWalk::NoPlan };
        // Walked, or no walk asked: the caller's limit.
        assert_eq!(limit_after(Some(moved), DOWN_MOST), DOWN_MOST);
        assert_eq!(limit_after(Some(Walk::NotNeeded(TOP)), DOWN_MOST), DOWN_MOST);
        assert_eq!(limit_after(None, DOWN_MOST), DOWN_MOST);
        // The walk failed: the slow search is allowed once, up to the cold limit.
        assert_eq!(limit_after(Some(not), DOWN_MOST), DOWN_COLD_MOST);
        // No limit asked (`slow`): none.
        assert_eq!(limit_after(Some(not), usize::MAX), usize::MAX);
        assert!(DOWN_COLD_MOST >= 2 << 40);
    }

    #[test]
    fn steer_says_its_lines_and_gives_nothing_when_nothing_is_mapped() {
        let _one = one();
        let w = Want { size: 32 * MIB, ..want(64 * MIB) }; // under the least: no plan
        let mut said = Vec::new();
        let t: Steered =
            steer(&w, Around::Heap, false, &mut |s| said.push(s), &|| None, &|_| panic!("mapped with no plan"));
        assert!(t.usable.is_none() && t.landed.is_empty() && t.released.is_empty());
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].contains("no plan"), "{said:?}");
    }

    #[test]
    fn search_start_is_a_base_less_reservations_address() {
        let start = search_start();
        assert!(start != 0 && start.is_multiple_of(GRAIN), "{start:#x}");
    }

    #[test]
    fn attempt_does_not_steer_when_the_search_would_cross_too_far_down() {
        let _one = one();
        let start = search_start();
        if start < 128 * GIB {
            println!("searches start at {start:#x}: no window 64 GiB under it to test with");
            return;
        }
        // A window wholly under where searches start, 64 GiB short of it,
        // and no downward crossing allowed.
        let end = (start - 64 * GIB) / (2 * MIB) * (2 * MIB);
        let w = Want { end, down_most: 0, ..want(64 * MIB) };
        let t: Try = attempt(&w, Some(Mode::Loose), Around::All, HOLD_MOST, false, &|| None, &|_| {
            panic!("mapped though not to be steered")
        });
        let (from, down, most) = t.slow.expect("not steered for the downward search");
        assert!(from >= end && down >= 64 * GIB && most == 0, "{from:#x} {down:#x} {most}");
        assert_eq!((t.pieces, t.held_ms, t.verdict, t.calls_ms), (Some(0), 0.0, Landing::Refused, [None; 3]));
        assert_eq!(live_holds(), 0);
    }

    #[test]
    fn line_says_why_a_search_was_not_steered() {
        let t = Try {
            mode: Some(Mode::Loose),
            slow: Some((0x1c5_0000_0000, 900 * GIB, 64 * GIB)),
            calls_ms: [None; 3],
            verdict: Landing::Refused,
            landed: 0,
            ..tried()
        };
        assert_eq!(
            line(&t, 64 * MIB, None),
            "loose, 64 MiB: planned 0x200000000 under 7 holds; NOT STEERED: base-less searches start at \
             0x1c500000000, 900 GiB above where this one must land, past the limit of 64 GiB (the system \
             crosses that downward under the holds, some seconds a TiB, every other thread's reservations \
             waiting); nothing held, nothing mapped"
        );
    }

    #[test]
    fn released_line_says_only_what_was_seen() {
        // Nothing observes the allocations other threads made while the
        // holds stood: a refusal in code that handles it (the driver's, the
        // system's) does not end the process. The line must not say none
        // failed.
        assert_eq!(released_line(0, [0, 0]), "released; 0 holds left standing");
        assert_eq!(released_line(2, [0, 0]), "released; 2 holds left standing");
        // Where the system's searches start, before the probe and after: a
        // steered landing moves it down for good.
        assert_eq!(
            released_line(0, [0x1c5_1000_0000, 0xff_0000_0000]),
            "released; 0 holds left standing; base-less searches started at 0x1c510000000 before the probe, \
             at 0xff00000000 now (MOVED DOWN: later reservations of the process land from there)"
        );
        assert_eq!(
            released_line(0, [0x1c5_1000_0000, 0x1c5_1000_0000]),
            "released; 0 holds left standing; base-less searches started at 0x1c510000000 before the probe, \
             at 0x1c510000000 now"
        );
    }

    #[test]
    fn line_says_no_plan_and_holds_that_were_not_taken() {
        let t = Try { planned: None, verdict: Landing::Refused, landed: 0, ..tried() };
        let said = line(&t, 64 * MIB, None);
        assert!(said.starts_with("tight, 64 MiB: no plan") && said.ends_with("nothing mapped"), "{said}");
        let said = line(&Try { pieces: None, ..tried() }, 64 * MIB, None);
        assert!(said.contains("under 7 holds (NOT TAKEN: mapped without them); calls Heap"), "{said}");
    }

    /// `attempt` with a stand-in for the device: the three calls are told
    /// in order and the first one refuses or the last one does.
    ///
    /// The other tests of this binary allocate beside it, so the window
    /// here is all of the address space but its last 64 GiB, and the holds
    /// are loose: nothing another thread would be given is held. (With
    /// the title's window and searches starting above it, the system's own
    /// search goes down past the holds, for seconds:
    /// `tests/titlebar_hold_cost.rs`.)
    fn attempt_with(around: Around, fail_at: Call) -> (Try, Vec<(Call, bool, usize)>) {
        let seen = std::cell::RefCell::new(Vec::new());
        let no = NoMap { call: Some(fail_at), hresult: -1, removed: None };
        let w = Want { lowest: 0, end: user_top() - 64 * GIB, ..want(64 * MIB) };
        let t = attempt(&w, Some(Mode::Loose), around, HOLD_MOST, false, &|| Some(7), &|each| {
            for call in [Call::Heap, Call::Buffer, Call::Map] {
                each(call, false);
                seen.borrow_mut().push((call, false, live_holds()));
                each(call, true);
                seen.borrow_mut().push((call, true, live_holds()));
                if call == fail_at {
                    break;
                }
            }
            Err(no)
        });
        (t, seen.into_inner())
    }

    /// The count of standing holds is the process's: one test with holds at a time.
    pub(crate) fn one() -> std::sync::MutexGuard<'static, ()> {
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        ONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    #[test]
    fn attempt_holds_only_around_the_call_asked() {
        let _one = one();
        for (around, first, last) in [
            (Around::All, Call::Heap, Call::Map),
            (Around::Heap, Call::Heap, Call::Heap),
            (Around::Buffer, Call::Buffer, Call::Buffer),
            (Around::Map, Call::Map, Call::Map),
        ] {
            let (t, seen) = attempt_with(around, Call::Map);
            assert_eq!(seen.len(), 6, "{around:?}: every call is told before and after");
            for (call, done, live) in seen {
                let standing = (call as usize, done) >= (first as usize, false) && (call as usize, done) < (last as usize, true);
                assert_eq!(live > 0, standing, "{around:?}: holds standing at {call:?} done={done}");
            }
            assert_eq!(live_holds(), 0);
            assert!(t.pieces.is_some_and(|p| p > 0) && t.held_ms > 0.0, "{around:?}: {:?} {}", t.pieces, t.held_ms);
            assert_eq!((t.verdict, t.landed, t.local), (Landing::Refused, 0, [Some(7), None]));
            assert_eq!(t.refusal.map(|no| no.call), Some(Some(Call::Map)));
        }
    }

    #[test]
    fn attempt_releases_the_holds_when_a_call_before_their_end_refuses() {
        let _one = one();
        let (t, seen) = attempt_with(Around::All, Call::Heap);
        assert_eq!(seen.len(), 2);
        assert!(seen[1].2 > 0, "the holds still stand when the heap is refused: they end at Map");
        assert_eq!(live_holds(), 0, "and are released before attempt returns");
        assert!(t.held_ms > 0.0);
        assert_eq!(t.refusal.map(|no| no.call), Some(Some(Call::Heap)));
    }

    #[test]
    fn attempt_without_a_plan_maps_nothing() {
        // No free stretch takes a size no address space has.
        let w = Want { size: usize::MAX / 2, most: usize::MAX, ..want(64 * MIB) };
        let t: Try = attempt(&w, Some(Mode::Loose), Around::All, HOLD_MOST, false, &|| None, &|_| {
            panic!("mapped without a plan")
        });
        assert_eq!((t.planned, t.verdict), (None, Landing::Refused));
        assert!(line(&t, w.size, None).contains("no plan"));
    }

    /// A stand-in for the device whose `slow` call takes `ms`; it refuses
    /// at Map. What `live_holds` was at the start and the end of the slow
    /// call is returned with the try.
    fn attempt_slow(around: Around, slow: Call, ms: u64, most: Duration) -> (Try, [usize; 2]) {
        let seen = std::cell::Cell::new([0, 0]);
        let w = Want { lowest: 0, end: user_top() - 64 * GIB, ..want(64 * MIB) };
        let t = attempt(&w, Some(Mode::Loose), around, most, false, &|| None, &|each| {
            for call in [Call::Heap, Call::Buffer, Call::Map] {
                each(call, false);
                if call == slow {
                    let first = live_holds();
                    std::thread::sleep(Duration::from_millis(ms));
                    seen.set([first, live_holds()]);
                }
                each(call, true);
            }
            Err(NoMap { call: Some(Call::Map), hresult: -1, removed: None })
        });
        (t, seen.get())
    }

    #[test]
    fn attempt_releases_the_holds_at_the_limit_while_a_call_runs() {
        let _one = one();
        let (t, [first, last]) = attempt_slow(Around::All, Call::Buffer, 600, Duration::from_millis(50));
        assert!(first > 0, "the holds stood when the slow call began");
        assert_eq!(last, 0, "and were released at the limit, before it ended");
        assert!(t.cut);
        assert!((50.0..550.0).contains(&t.held_ms), "stood {} ms", t.held_ms);
        assert_eq!(live_holds(), 0);
    }

    #[test]
    fn holds_around_the_heap_call_do_not_stand_through_a_slow_later_call() {
        let _one = one();
        // The last call takes 300 ms; the holds ended with the heap call.
        let (t, _) = attempt_slow(Around::default(), Call::Map, 300, HOLD_MOST);
        assert!(!t.cut && t.held_ms < 150.0, "stood {} ms", t.held_ms);
    }

    #[test]
    fn attempt_unwinds_and_releases_the_holds_when_a_call_panics() {
        let _one = one();
        let (sent, got) = std::sync::mpsc::channel();
        // On a thread of its own, so a hang fails the test instead of the run.
        std::thread::spawn(move || {
            let w = Want { lowest: 0, end: user_top() - 64 * GIB, ..want(64 * MIB) };
            let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                attempt::<Mapped>(&w, Some(Mode::Loose), Around::All, HOLD_MOST, false, &|| None, &|each| {
                    each(Call::Heap, false);
                    panic!("a call that panics under the holds");
                })
            }))
            .is_err();
            let _ = sent.send((unwound, live_holds()));
        });
        let (unwound, live) = got.recv_timeout(Duration::from_secs(20)).expect("attempt hung after a panic under the holds");
        assert!(unwound);
        assert_eq!(live, 0, "holds left standing");
    }

    #[test]
    fn attempt_does_not_cut_holds_that_end_in_time() {
        let _one = one();
        let (t, [first, last]) = attempt_slow(Around::All, Call::Buffer, 20, Duration::from_secs(30));
        assert!(first > 0 && last > 0, "the holds stood all through the call");
        assert!(!t.cut);
        assert!(t.held_ms >= 20.0, "stood {} ms", t.held_ms);
        assert_eq!(live_holds(), 0);
    }

    #[test]
    fn attempt_times_each_call_and_the_taking_of_the_holds() {
        let _one = one();
        let (t, _) = attempt_slow(Around::Map, Call::Buffer, 40, HOLD_MOST);
        let [heap, buffer, map] = t.calls_ms;
        assert!(heap.is_some_and(|ms| ms < 40.0), "{heap:?}");
        assert!(buffer.is_some_and(|ms| ms >= 40.0), "{buffer:?}");
        assert!(map.is_some(), "the refused call is timed too");
        assert!(t.take_ms >= 0.0 && t.take_ms <= t.held_ms, "taken in {} ms, stood {} ms", t.take_ms, t.held_ms);
        assert!(t.held_ms < 40.0, "held around Map only, not the slow Buffer call: {} ms", t.held_ms);
        // A call never made is not timed.
        let (t, _) = attempt_slow(Around::All, Call::Map, 0, HOLD_MOST);
        assert!(t.calls_ms.iter().all(Option::is_some));
        let w = Want { lowest: 0, end: user_top() - 64 * GIB, ..want(64 * MIB) };
        let t: Try = attempt(&w, Some(Mode::Loose), Around::All, HOLD_MOST, false, &|| None, &|each| {
            each(Call::Heap, false);
            each(Call::Heap, true);
            Err(NoMap { call: Some(Call::Heap), hresult: -1, removed: None })
        });
        assert_eq!((t.calls_ms[1], t.calls_ms[2]), (None, None));
    }

    /// Bytes a second written to `len` bytes at `at`, `threads` at a time
    /// each on its own part: from a 1 MiB source in order, or in 256-byte
    /// pieces at scattered places.
    fn write_rate(at: *mut u8, len: usize, threads: usize, scattered: bool) -> f64 {
        let source = vec![0x5a_u8; MIB];
        let part = len / threads / MIB * MIB;
        let at = at as usize;
        let started = Instant::now();
        std::thread::scope(|scope| {
            for t in 0..threads {
                let source = &source;
                scope.spawn(move || {
                    let base = (at + t * part) as *mut u8;
                    if scattered {
                        let mut x = 0x9e37_79b9_usize + t;
                        for _ in 0..part / 256 {
                            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                            let to = (x >> 20) % (part / 256) * 256;
                            // SAFETY: 256 bytes inside this thread's part of the mapping.
                            unsafe { std::ptr::copy_nonoverlapping(source.as_ptr(), base.add(to), 256) };
                        }
                    } else {
                        for to in (0..part).step_by(MIB) {
                            // SAFETY: 1 MiB inside this thread's part of the mapping.
                            unsafe { std::ptr::copy_nonoverlapping(source.as_ptr(), base.add(to), MIB) };
                        }
                    }
                });
            }
        });
        (part * threads) as f64 / started.elapsed().as_secs_f64()
    }

    /// Write and read rates of `len` bytes at `at`, in one line.
    fn rates(what: &str, at: *mut u8, len: usize) -> String {
        let gbs = |rate: f64| rate / 1e9;
        let w1 = write_rate(at, len, 1, false);
        let w4 = write_rate(at, len, 4, false);
        let s1 = write_rate(at, len, 1, true);
        let s4 = write_rate(at, len, 4, true);
        let mut back = vec![0_u8; MIB];
        let started = Instant::now();
        // SAFETY: the first 1 MiB of the mapping, written above.
        unsafe { std::ptr::copy_nonoverlapping(at, back.as_mut_ptr(), MIB) };
        let read = MIB as f64 / started.elapsed().as_secs_f64();
        std::hint::black_box(&back);
        format!(
            "{what}: writes in order {:.2} GB/s (1 thread) {:.2} (4); scattered 256-byte writes {:.2} GB/s (1) {:.2} (4); 1 MiB read back {:.3} GB/s",
            gbs(w1),
            gbs(w4),
            gbs(s1),
            gbs(s4),
            gbs(read)
        )
    }

    /// What the system's calls answer on mapped card memory at `at`: recorded, not judged.
    fn facts(at: usize) -> String {
        use windows_sys::Win32::Foundation::GetLastError;
        use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
        use windows_sys::Win32::System::Memory::{GetWriteWatch, PAGE_READONLY, VirtualProtect};
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        let info = query(at);
        // SAFETY: calls on one page of a live mapping; each may refuse, and what it answers is the record.
        unsafe {
            let mut old = 0;
            let protected = VirtualProtect(at as *const _, 4096, PAGE_READONLY, &mut old);
            let protect_error = GetLastError();
            if protected != 0 {
                VirtualProtect(at as *const _, 4096, old, &mut old);
            }
            let (mut pages, mut count, mut grain) = ([std::ptr::null_mut(); 16], 16_usize, 0_u32);
            let watch = GetWriteWatch(0, at as *const _, GRAIN, pages.as_mut_ptr(), &mut count, &mut grain);
            let watch_error = GetLastError();
            let (mut buffer, mut read) = ([0_u8; 4096], 0_usize);
            let rpm = ReadProcessMemory(GetCurrentProcess(), at as *const _, buffer.as_mut_ptr().cast(), 4096, &mut read);
            let rpm_error = GetLastError();
            format!(
                "VirtualQuery state {:#x} type {:#x} protect {:#x} region {:#x}; VirtualProtect(READONLY) {} (error {protect_error}); GetWriteWatch {watch} (error {watch_error}); ReadProcessMemory {} with {read} bytes (error {rpm_error})",
                info.map_or(0, |i| i.State),
                info.map_or(0, |i| i.Type),
                info.map_or(0, |i| i.Protect),
                info.map_or(0, |i| i.RegionSize),
                protected != 0,
                rpm != 0,
            )
        }
    }

    /// Where `Map` lands on this card, plain and steered, per size; which
    /// of the three calls takes the address space; what the mapping
    /// takes; what the system's calls answer on it; write rates against
    /// an UPLOAD buffer and the PC's memory in the same run.
    ///
    /// Run it alone, with no game running:
    /// `cargo test -p leonida-gpu --lib -- --ignored --nocapture --test-threads 1 title_rebar_probe`.
    /// Each row is made on a device of its own, sizes ascending, so a
    /// refusal that removes the device cannot spoil a later row. A size
    /// the card has no room for is passed over. It asserts only that the
    /// smallest size lands usable when steered, and that no hold is left.
    #[test]
    #[ignore = "GPU: needs a D3D12 device with GPU_UPLOAD; run only when no game is running"]
    fn title_rebar_probe() {
        let _one = one();
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
        use windows::Win32::Graphics::Dxgi::{
            CreateDXGIFactory1, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, DXGI_MEMORY_SEGMENT_GROUP_LOCAL,
            DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter3, IDXGIFactory6,
        };
        // SAFETY: plain creation and queries.
        let factory: IDXGIFactory6 = unsafe { CreateDXGIFactory1() }.expect("a DXGI factory");
        let adapter: IDXGIAdapter3 =
            unsafe { factory.EnumAdapterByGpuPreference(0, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE) }.expect("an adapter");
        let figures = || {
            let mut own = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            // SAFETY: a plain query that fills our structure.
            unsafe { adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut own) }
                .ok()
                .map(|()| (own.Budget, own.CurrentUsage))
        };
        let local = || figures().map(|(_, used)| used);
        let device = || {
            let mut device: Option<ID3D12Device> = None;
            // SAFETY: plain creation.
            unsafe { D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device) }.expect("D3D12CreateDevice");
            device.expect("a device")
        };
        if !gpu_upload_supported(&device()) {
            println!("skipped: this device has no GPU_UPLOAD heaps");
            return;
        }
        let started = Instant::now();
        // The GPU hold this test runs under lasts 30 minutes at most.
        let late = || started.elapsed() > Duration::from_secs(25 * 60);
        // The holds are never cut here: how long they stand by themselves is
        // what is measured.
        let uncut = Duration::from_secs(600);
        let fits = |size: usize| {
            let Some((budget, used)) = figures() else { panic!("no figures for the card's memory") };
            let fits = room(budget, used, size as u64, budget - budget / 10 * 8);
            if !fits {
                println!("{} MiB: passed over, no room ({} of {} MiB in use)", size >> 20, used >> 20, budget >> 20);
            }
            fits
        };
        // K1 first: 20 tries at the size a later stage maps (the title's
        // write-combined heap), each with a plain mapping and then the
        // in-game probe's own steering (loose, tight if off the line), each
        // on a device of its own.
        // If the card refuses one mapping of the heap's size, the tries are
        // made at 3 GiB (a later stage would then map part of the heap).
        // Where base-less reservations of this process start now: the system
        // searches up from there, and down from there only when nothing fits
        // above (slowly, about 7-9 s a TiB of taken addresses crossed on the
        // PC it was measured on; and only that moves the start, down).
        let start = || {
            // SAFETY: reserves 64 KiB anywhere and releases it at once.
            let at = unsafe { VirtualAlloc(std::ptr::null(), 64 << 10, MEM_RESERVE, PAGE_NOACCESS) } as usize;
            if at != 0 {
                // SAFETY: releases the reservation made above.
                unsafe { VirtualFree(at as *mut _, 0, MEM_RELEASE) };
            }
            at
        };
        println!("[start] base-less reservations start at {:#x}", start());
        // A driver that places its mappings from the top down would make a
        // steered mapping cross some 127 TiB of holds down (a quarter of an
        // hour by the figure above): no steered row then.
        let mut steer_ok = true;
        let mut stage3 = 0xF000_0000_usize;
        if fits(stage3) {
            let device = device();
            let w = Want { size: stage3, align: 2 * MIB, lowest: 4 * GIB, end: TOP, most: stage3, slack: SLACK, hold_low: true, down_most: usize::MAX };
            let t = attempt(&w, None, Around::All, uncut, false, &local, &|each| mapped_heap(&device, stage3 as u64, each));
            println!("[K1 size check] {}", line(&t, stage3, thread_count()));
            if t.landed >= user_top() - (16 << 40) {
                steer_ok = false;
                println!("[K1] Map placed it in the top 16 TiB (from the top down): no steered row");
            }
            if t.refusal.is_some() {
                stage3 = 3 * GIB;
                println!("[K1] the card refuses one mapping of 3840 MiB: the tries are made at 3072 MiB");
            }
        }
        let w = Want { size: stage3, align: 2 * MIB, lowest: 4 * GIB, end: TOP, most: stage3, slack: SLACK, hold_low: true, down_most: usize::MAX };
        let (mut usable, mut stood, mut maps) = (0, Vec::new(), [Vec::new(), Vec::new()]);
        let mut tries = 0;
        for n in 0..20 {
            if late() || !fits(stage3) {
                break;
            }
            tries += 1;
            for steered in [false, true] {
                if steered && !steer_ok {
                    continue;
                }
                if steered {
                    println!("[K1 try {n}] base-less reservations start at {:#x}", start());
                }
                let device = device();
                let map = |each: &mut dyn FnMut(Call, bool)| mapped_heap(&device, stage3 as u64, each);
                let mut t = attempt(&w, steered.then_some(Mode::Loose), Around::All, uncut, false, &local, &map);
                let mut said = line(&t, stage3, thread_count());
                if steered && matches!(t.verdict, Landing::Misaligned(_)) {
                    drop(t);
                    t = attempt(&w, Some(Mode::Tight), Around::All, uncut, false, &local, &map);
                    said = format!("{said}\n        then {}", line(&t, stage3, thread_count()));
                }
                println!("[K1 try {n}, {}] {said}", if steered { "steered" } else { "plain" });
                if let Some(ms) = t.calls_ms[2] {
                    maps[usize::from(steered)].push(ms);
                }
                if steered {
                    usable += usize::from(matches!(t.verdict, Landing::Usable(_)));
                    stood.push(t.held_ms);
                }
            }
        }
        let most = |v: &[f64]| v.iter().copied().fold(0.0_f64, f64::max);
        let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len().max(1) as f64;
        println!(
            "[K1] {} MiB: steered usable {usable} of {tries}; holds stood mean {:.1} ms, most {:.1} ms; \
             Map took mean {:.1} ms plain, {:.1} ms steered (most {:.1} ms)",
            stage3 >> 20,
            mean(&stood),
            most(&stood),
            mean(&maps[0]),
            mean(&maps[1]),
            most(&maps[1])
        );
        let mut smallest_usable = false;
        for size in [64 * MIB, GIB, 2 * GIB, 3 * GIB, 0xF000_0000] {
            if late() {
                println!("{} MiB and up: left out, the time for this test is up", size >> 20);
                break;
            }
            if !fits(size) {
                continue;
            }
            let w = Want { size, align: 2 * MIB, lowest: 4 * GIB, end: TOP, most: size, slack: SLACK, hold_low: true, down_most: usize::MAX };
            // The call the plain row shows taking address space, if it is one call.
            let mut taker = None;
            let rows = [
                ("plain", None, SLACK, Around::All),
                ("loose", Some(Mode::Loose), SLACK, Around::All),
                ("tight, exact fit", Some(Mode::Tight), 0, Around::All),
                ("tight, 2 MiB slack", Some(Mode::Tight), 2 * MIB, Around::All),
                ("tight", Some(Mode::Tight), SLACK, Around::All),
                ("tight, held around the taking call only", Some(Mode::Tight), SLACK, Around::Map),
            ];
            for (n, (name, mode, slack, around)) in rows.into_iter().enumerate() {
                if mode.is_some() && !steer_ok {
                    continue;
                }
                let around = if n == 5 {
                    let Some(taker) = taker else {
                        println!("{name}: passed over, the plain row did not name one call");
                        continue;
                    };
                    taker
                } else {
                    around
                };
                let device = device();
                let t = attempt(&Want { slack, ..w }, mode, around, uncut, true, &local, &|each| {
                    mapped_heap(&device, size as u64, each)
                });
                println!("[{name}, held around {around:?}] {}", line(&t, size, thread_count()));
                for (call, took) in [Call::Heap, Call::Buffer, Call::Map].into_iter().zip(&t.took) {
                    let bytes: usize = took.iter().map(|s| s.len).sum();
                    let holds_landing = took.iter().any(|s| s.base <= t.landed && t.landed < s.end());
                    println!(
                        "    {call:?} took {} stretches, {} KiB of address space{}",
                        took.len(),
                        bytes >> 10,
                        if holds_landing { ", the landing among them" } else { "" }
                    );
                    if n == 0 && holds_landing {
                        taker = Some(match call {
                            Call::Heap => Around::Heap,
                            Call::Buffer => Around::Buffer,
                            Call::Map => Around::Map,
                        });
                    }
                }
                if mode.is_some() && size == 64 * MIB && matches!(t.verdict, Landing::Usable(_)) {
                    smallest_usable = true;
                }
                if n == 4 && t.mapped.is_some() {
                    println!("    {}", facts(t.landed));
                    let span = size.min(64 * MIB);
                    println!("    {}", rates("mapped card memory", t.landed as *mut u8, span));
                    let mut ram = vec![0_u8; span];
                    println!("    {}", rates("the PC's memory", ram.as_mut_ptr(), span));
                    let mut upload: Option<ID3D12Resource> = None;
                    let mut data = std::ptr::null_mut();
                    // SAFETY: plain creation and mapping of an upload buffer, unmapped below.
                    let made = unsafe {
                        device
                            .CreateCommittedResource(
                                &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_UPLOAD, ..Default::default() },
                                D3D12_HEAP_FLAG_NONE,
                                &D3D12_RESOURCE_DESC {
                                    Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                                    Width: span as u64,
                                    Height: 1,
                                    DepthOrArraySize: 1,
                                    MipLevels: 1,
                                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                                    Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                                    ..Default::default()
                                },
                                D3D12_RESOURCE_STATE_GENERIC_READ,
                                None,
                                &mut upload,
                            )
                            .and_then(|()| upload.as_ref().expect("the buffer").Map(0, None, Some(&mut data)))
                    };
                    match made {
                        Ok(()) => println!("    {}", rates("an UPLOAD buffer", data.cast(), span)),
                        Err(e) => println!("    no UPLOAD buffer to compare with: {e}"),
                    }
                }
                drop(t);
            }
        }
        assert_eq!(live_holds(), 0, "holds left standing");
        assert!(smallest_usable, "64 MiB did not land usable under any steered row");
    }

    /// The high-performance card's device, its vendor and device numbers
    /// said; `None` (said) if it has no `GPU_UPLOAD` heaps.
    fn upload_device() -> Option<ID3D12Device> {
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
        use windows::Win32::Graphics::Dxgi::{
            CreateDXGIFactory1, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, IDXGIAdapter3, IDXGIFactory6,
        };
        // SAFETY: plain creation and queries.
        let factory: IDXGIFactory6 = unsafe { CreateDXGIFactory1() }.expect("a DXGI factory");
        let adapter: IDXGIAdapter3 =
            unsafe { factory.EnumAdapterByGpuPreference(0, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE) }.expect("an adapter");
        // SAFETY: a plain query.
        let desc = unsafe { adapter.GetDesc1() }.expect("the adapter's description");
        println!("adapter vendor {:#06x} device {:#06x}", desc.VendorId, desc.DeviceId);
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: plain creation.
        unsafe { D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device) }.expect("D3D12CreateDevice");
        let device = device.expect("a device");
        if !gpu_upload_supported(&device) {
            println!("skipped: this device has no GPU_UPLOAD heaps");
            return None;
        }
        Some(device)
    }

    /// On a device, the first steering of a process, as the probe makes it:
    /// the walk is tried and, whatever it did, the mapping lands usable. The
    /// landing leaves base-less searches starting in the window; with the
    /// plug they start at or above the window's end. Then the mapping is
    /// released: once its addresses read free they draw the searches back
    /// into the window, and plugged too, searches start at or above the
    /// window's end again. (The plug moves the start to the window's end;
    /// it does not put it back where it was before the steering.)
    ///
    /// 1 GiB: a size whose addresses the one driver measured frees at the
    /// release ([`FREE_WAIT`]), so the released case can be judged. Run
    /// alone, by its exact name: it moves the process's search start, and
    /// its first steering can stand for many seconds.
    #[test]
    #[ignore = "GPU: needs a D3D12 device with GPU_UPLOAD; run alone, only when no game is running"]
    fn a_steered_mapping_lands_usable_and_the_plug_moves_the_search_start_to_the_windows_end() {
        let _one = one();
        let Some(device) = upload_device() else { return };
        let size = GIB;
        let w = Want { size, align: 2 * MIB, lowest: 4 * GIB, end: TOP, most: size, slack: SLACK, hold_low: true, down_most: DOWN_MOST };
        let before = search_start();
        let mut said = Vec::new();
        let map = |each: &mut dyn FnMut(Call, bool)| mapped_heap(&device, size as u64, each);
        let mut tell = |line: String| {
            println!("{line}");
            said.push(line);
        };
        let mut steered = steer(&w, Around::default(), true, &mut tell, &|| None, &map);
        let t = steered.usable.take().expect("a usable landing");
        assert!(said[0].starts_with("base-less searches start"), "no walk line first: {}", said[0]);
        assert!(said.iter().all(|line| !line.contains("NOT STEERED")), "the steering was refused");
        // The control: without a plug, searches start in the window now.
        let with_mapping = search_start();
        println!(
            "searches started at {before:#x} before the steering; at {with_mapping:#x} after it, the mapping alive at {:#x}",
            t.landed
        );
        assert!(
            with_mapping >= w.lowest && with_mapping < w.end,
            "the steering did not leave the start in the window: nothing here for a plug to show"
        );
        plug_after(&steered.landed, &steered.released, &w, &mut |line| println!("{line}"));
        let plugged = search_start();
        println!("searches start at {plugged:#x} with the mapping alive and the plug");
        assert!(plugged >= w.end, "a reservation landed in the window with the plug: {plugged:#x}");
        // Released: judged only once the driver has given the addresses back.
        let made = taken(&t, &w).expect("the mapping's addresses");
        drop(t);
        let freed = wait_free(made, Duration::from_secs(10), Duration::from_micros(200));
        match freed {
            Some(after) => println!(
                "the released mapping's addresses {:#x}+{:#x} read free {:.2} ms after the release",
                made.base,
                made.len,
                ms(after)
            ),
            None => println!("the released mapping's addresses {:#x}+{:#x} are NOT FREE 10 s after the release", made.base, made.len),
        }
        assert!(freed.is_some(), "the driver kept the mapping's addresses: the released case cannot be judged");
        let hole = search_start();
        println!("searches start at {hole:#x} with the mapping released and its addresses not plugged yet");
        assert!(hole >= made.base && hole < made.end(), "the freed addresses did not draw the searches back: {hole:#x}");
        plug_after(&steered.landed, &[made], &w, &mut |line| println!("{line}"));
        let released = search_start();
        println!("searches start at {released:#x} with the mapping released and its addresses plugged");
        for at in [made.base, made.base + made.len / 2, made.end() - GRAIN] {
            assert_eq!(state(at), MEM_RESERVE, "{at:#x} of the released mapping is not plugged");
        }
        assert!(released >= w.end, "a reservation landed in the window once the mapping was released: {released:#x}");
        assert_eq!(live_holds(), 0);
        unkeep();
    }

    /// The target for a steering made in the game process, not what was
    /// measured: the walk moves the start down first, and the holds of the
    /// first steering then stand under a second. On the one PC tried
    /// (Windows 11, the 3090) the walk never moves the start and the first
    /// steering stands for seconds, so this fails there: it is kept to say
    /// what is missing and to show the day a system or a driver changes it.
    /// Run alone, by its exact name.
    #[test]
    #[ignore = "GPU: a target that the one PC measured does not meet; needs a D3D12 device with GPU_UPLOAD; run alone"]
    fn target_the_walk_moves_the_start_and_the_first_steering_stands_under_a_second() {
        let _one = one();
        let Some(device) = upload_device() else { return };
        let size = 64 * MIB;
        let w = Want { size, align: 2 * MIB, lowest: 4 * GIB, end: TOP, most: size, slack: SLACK, hold_low: true, down_most: DOWN_MOST };
        let mut said = Vec::new();
        let map = |each: &mut dyn FnMut(Call, bool)| mapped_heap(&device, size as u64, each);
        let mut tell = |line: String| {
            println!("{line}");
            said.push(line);
        };
        let steered = steer(&w, Around::default(), true, &mut tell, &|| None, &map);
        let outcome = steered.usable.as_ref().map(|t| (t.held_ms, t.cut));
        plug_after(&steered.landed, &steered.released, &w, &mut |line| println!("{line}"));
        drop(steered);
        unkeep();
        assert_eq!(live_holds(), 0);
        let walked = said[0].contains("moved to") || said[0].contains("already");
        let (stood, cut) = outcome.expect("a usable landing");
        println!("the walk moved the start: {walked}; the holds stood {stood:.2} ms{}", if cut { ", cut at the limit" } else { "" });
        assert!(walked, "the start was not walked down: {}", said[0]);
        assert!(stood < ms(HOLD_TARGET) && !cut, "the holds stood {stood} ms");
    }
}
