//! Which class of the title's memory the copy layer watches and copies, counted
//! (`LEONIDA_CLASS_STATS=1` or `check`, off by default).
//!
//! `leonida-hle` keeps the table of the title's memory ranges by class (cpu, noaccess, gpu_ro, wc,
//! coherent, noncoherent_rw, commands, other) and cannot be a dependency of this crate, so it registers
//! a hook, `fn(address) -> class index`, at its first measure ([`register`]). Until then [`on`] is
//! `false` and every call site costs one relaxed load.
//!
//! The table is also kept without the measure (`LEONIDA_FILL_AT_CLOSE`, `LEONIDA_CLASS_TABLE=1`): the hook
//! is then only published ([`publish`]), [`class_of`] serves it, and [`on`] stays `false` so nothing is
//! counted.
//!
//! What is counted, per class, is what the copy layer does with an address range and how many of its
//! bytes lie in the class (a range that crosses classes is split every 64 KiB):
//! - [`Kind::Refresh`]: bytes a refresh step asks to bring up to date (`Step::Refresh`);
//! - [`Kind::Copy`]: bytes of title memory taken into a host copy by a refresh of a watched range
//!   (`Shadow::take`: what the write-watch said was written, or the pages never taken);
//! - [`Kind::Whole`]: bytes copied whole because their memory is not write-watched (`update_free`);
//! - [`Kind::TitleCopy`]: bytes of the title's own copies and fills the submission runs
//!   (`Step::Copy`, `Fill`, `Placed`), by the class of the destination;
//! - [`Kind::Land`]: bytes shaders wrote that were put into title memory (`land_card`);
//! - [`Kind::Watch`]: bytes of memory asked of the kernel's write-watch (pages watched);
//! - [`Kind::Written`]: bytes of pages the write-watch (or the guard) reported written.
//!
//! With `check` a range that lands in `cpu` or `noaccess` memory (nothing the card reads) is logged once
//! per kind, class and MiB, at most [`LOGGED_MAX`] lines: the proof that nothing is lost by no longer
//! watching or copying those pages. Nothing here changes what is done with the memory.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

/// The class names, in the order of the hook's answers (`leonida-hle`'s `memclass::CLASSES`).
pub const NAMES: [&str; 8] = ["cpu", "noaccess", "gpu_ro", "wc", "coherent", "noncoherent_rw", "commands", "other"];
/// Index of `cpu` and `noaccess`: the classes the card does not read.
const CPU: u8 = 0;
const NOACCESS: u8 = 1;
/// A range is split at multiples of this.
const CHUNK: usize = 64 << 10;
/// Most lookups of the hook for one range (a bigger range is split in coarser pieces).
const LOOKUPS: usize = 4096;
/// Most lines `check` logs.
pub const LOGGED_MAX: usize = 64;

/// What the copy layer did with a range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Refresh,
    Copy,
    Whole,
    TitleCopy,
    Land,
    Watch,
    Written,
}

const KINDS: usize = 7;
const KIND_NAMES: [&str; KINDS] = ["refresh", "copy", "whole", "titlecopy", "land", "watch", "written"];

/// Counters per kind and class, in bytes, and the ranges `check` has said.
pub(crate) struct Counters {
    /// Lines said (read before the lock: nothing takes it once the cap is reached).
    lines: AtomicU64,
    bytes: [[AtomicU64; NAMES.len()]; KINDS],
    frames: AtomicU64,
    said: Mutex<BTreeSet<(u8, u8, usize)>>,
}

impl Counters {
    pub(crate) const fn new() -> Counters {
        Counters {
            bytes: [const { [const { AtomicU64::new(0) }; NAMES.len()] }; KINDS],
            lines: AtomicU64::new(0),
            frames: AtomicU64::new(0),
            said: Mutex::new(BTreeSet::new()),
        }
    }

    /// `bytes` of the range `[at, at + len)` (of which `bytes <= len` were copied or watched) go to the
    /// classes `hook` says, in proportion to the part of the range each covers.
    pub(crate) fn note(&self, hook: fn(u64) -> u8, check: bool, kind: Kind, at: usize, len: usize, bytes: usize) {
        if len == 0 || bytes == 0 {
            return;
        }
        let bytes = bytes.min(len);
        // (Multiples of 64 KiB, and a coarser step for a range of many of them.)
        let step = (len / LOOKUPS).div_ceil(CHUNK).max(1) * CHUNK;
        let end = at.saturating_add(len);
        let mut from = at;
        while from < end {
            let to = (from / step).checked_add(1).and_then(|n| n.checked_mul(step)).map_or(end, |n| n.min(end));
            let class = usize::from(hook(from as u64)).min(NAMES.len() - 1);
            let share = ((to - from) as u128 * bytes as u128 / len as u128) as u64;
            self.bytes[kind as usize][class].fetch_add(share, Relaxed);
            if check && class <= usize::from(NOACCESS) && share > 0 {
                self.said_once(kind, class as u8, from, to - from);
            }
            from = to;
        }
    }

    /// `check` logs a range of the card-blind classes once per kind, class and MiB.
    fn said_once(&self, kind: Kind, class: u8, at: usize, len: usize) {
        debug_assert!(class == CPU || class == NOACCESS);
        if self.lines.load(Relaxed) >= LOGGED_MAX as u64 {
            return;
        }
        let mut said = self.said.lock().unwrap_or_else(|e| e.into_inner());
        if said.len() >= LOGGED_MAX || !said.insert((kind as u8, class, at >> 20)) {
            return;
        }
        self.lines.store(said.len() as u64, Relaxed);
        tracing::info!(
            "MEMCLASS_CHECK {} of the copy layer on {:#x}+{:#x} in class {}: the card does not read this memory ({} of {} lines)",
            KIND_NAMES[kind as usize],
            at,
            len,
            NAMES[usize::from(class)],
            said.len(),
            LOGGED_MAX
        );
    }

    /// The ranges `check` has said so far.
    #[cfg(test)]
    pub(crate) fn said(&self) -> usize {
        self.said.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// The counters taken (back to 0) with the frames presented meanwhile.
    pub(crate) fn take(&self) -> ([[u64; NAMES.len()]; KINDS], u64) {
        let mut out = [[0; NAMES.len()]; KINDS];
        for (row, from) in out.iter_mut().zip(&self.bytes) {
            for (n, c) in row.iter_mut().zip(from) {
                *n = c.swap(0, Relaxed);
            }
        }
        (out, self.frames.swap(0, Relaxed))
    }
}

/// The line for what was taken: per class `name=refresh/copy/whole/titlecopy/land` in KiB per frame,
/// then `watch/written` in 4 KiB pages per frame; `total` is the sum of the classes.
pub(crate) fn format(taken: &([[u64; NAMES.len()]; KINDS], u64)) -> String {
    let (bytes, frames) = taken;
    let per = frames.max(&1);
    let kib = |v: u64| v as f64 / 1024.0 / *per as f64;
    let pages = |v: u64| v as f64 / 4096.0 / *per as f64;
    let mut text = format!("MEMCLASS_COPIES frames={frames} (refresh/copy/whole/titlecopy/land KiB per frame, watch/written pages per frame)");
    let cell = |class: Option<usize>| {
        let at = |kind: usize| match class {
            Some(c) => bytes[kind][c],
            None => bytes[kind].iter().sum(),
        };
        format!("{:.1}/{:.1}/{:.1}/{:.1}/{:.1}/{:.1}/{:.1}", kib(at(0)), kib(at(1)), kib(at(2)), kib(at(3)), kib(at(4)), pages(at(5)), pages(at(6)))
    };
    for (i, name) in NAMES.iter().enumerate() {
        text.push_str(&format!(" {name}={}", cell(Some(i))));
    }
    text.push_str(&format!(" total={}", cell(None)));
    text
}

static ON: AtomicBool = AtomicBool::new(false);
static CHECK: AtomicBool = AtomicBool::new(false);
/// Said by `leonida-hle` when it can publish no more snapshots: the classes [`class_of`] answers are the last
/// published ones.
static FROZEN: AtomicBool = AtomicBool::new(false);
static HOOK: OnceLock<fn(u64) -> u8> = OnceLock::new();
static COUNTERS: Counters = Counters::new();

/// Registered by `leonida-hle` when `LEONIDA_CLASS_STATS` is `1` or `check`: `hook` says the class
/// index (into [`NAMES`]) of a title address, and the copy layer counts per class from then on. The first
/// hook kept is the one served: a later call with another hook turns counting on and keeps the first.
pub fn register(hook: fn(u64) -> u8, check: bool) {
    let _ = HOOK.set(hook);
    CHECK.store(check, Relaxed);
    ON.store(true, Relaxed);
}

/// Registered by `leonida-hle` when it keeps the table without counting (`LEONIDA_FILL_AT_CLOSE`,
/// `LEONIDA_CLASS_TABLE=1`): [`class_of`] serves `hook` and [`on`] stays `false`. The first hook kept is
/// the one served, as for [`register`].
pub fn publish(hook: fn(u64) -> u8) {
    let _ = HOOK.set(hook);
}

/// The class index (into [`NAMES`]) of the title `address`; `None` while no table is published and `None`
/// once it has stopped being published ([`frozen`]) — a stale class is a wrong answer, so the answer says
/// it is gone rather than an old one. Served without counting and without the lock the table is kept under.
pub fn class_of(address: u64) -> Option<u8> {
    if frozen() {
        return None;
    }
    served(HOOK.get().copied(), address)
}

/// Said by `leonida-hle` when the snapshots' budget is spent and it publishes no more: from then on
/// [`class_of`] answers nothing, since the last snapshot may not hold ranges reserved since. One way:
/// there is no thaw, because the publisher has no budget left to publish one.
pub fn freeze() {
    FROZEN.store(true, Relaxed);
}

/// Whether the table has stopped being published ([`freeze`]): read it to know why [`class_of`] answers
/// nothing — no table was ever published, or the one that was is stale and is no longer served.
pub fn frozen() -> bool {
    FROZEN.load(Relaxed)
}

/// [`class_of`]'s answer from an optional hook: the part a test can exercise without the global.
fn served(hook: Option<fn(u64) -> u8>, address: u64) -> Option<u8> {
    hook.map(|hook| hook(address).min((NAMES.len() - 1) as u8))
}

/// Whether the hook is registered (the one test of the call sites).
#[inline]
pub(crate) fn on() -> bool {
    ON.load(Relaxed)
}

/// [`Counters::note`] of the registered hook. Counts only with counting on: a table published without
/// the measure ([`publish`]) answers [`class_of`] and counts nothing, whatever a call site asks.
#[inline]
pub(crate) fn note(kind: Kind, at: usize, len: usize, bytes: usize) {
    if !on() {
        return;
    }
    if let Some(hook) = HOOK.get() {
        COUNTERS.note(*hook, CHECK.load(Relaxed), kind, at, len, bytes);
    }
}

/// [`note`] of the pieces of `size` bytes at `addresses` (ascending: neighbours are one range).
pub(crate) fn note_runs(kind: Kind, addresses: impl Iterator<Item = usize>, size: usize) {
    runs(addresses, size, |from, len| note(kind, from, len, len));
}

/// The ranges `addresses` of pieces of `size` bytes make, neighbours joined, each to `put(start, len)`.
fn runs(addresses: impl Iterator<Item = usize>, size: usize, mut put: impl FnMut(usize, usize)) {
    let mut run: Option<(usize, usize)> = None;
    for at in addresses {
        run = match run {
            Some((from, len)) if from + len == at => Some((from, len + size)),
            Some((from, len)) => {
                put(from, len);
                Some((at, size))
            }
            None => Some((at, size)),
        };
    }
    if let Some((from, len)) = run {
        put(from, len);
    }
}

/// A frame was presented.
#[inline]
pub(crate) fn presented() {
    if on() {
        COUNTERS.frames.fetch_add(1, Relaxed);
    }
}

/// The line of what was counted since the last one, `None` if nothing was.
pub fn line() -> Option<String> {
    let taken = COUNTERS.take();
    let any = taken.0.iter().flatten().any(|n| *n != 0);
    any.then(|| format(&taken))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Class by the address's 4 GiB window: 0 cpu, 1 noaccess, 2 gpu_ro, 7 other.
    fn by_window(address: u64) -> u8 {
        (address >> 32) as u8
    }

    const W: usize = 1 << 32;

    #[test]
    fn a_range_is_split_by_class_in_proportion() {
        let c = Counters::new();
        // 256 KiB, the first 128 KiB in window 2 and the rest in window 3 (a class index 3 = wc).
        let at = 3 * W - (128 << 10);
        c.note(by_window, false, Kind::Copy, at, 256 << 10, 256 << 10);
        let (bytes, _) = c.take();
        assert_eq!(bytes[Kind::Copy as usize][2], 128 << 10);
        assert_eq!(bytes[Kind::Copy as usize][3], 128 << 10);
        assert_eq!(bytes[Kind::Copy as usize].iter().sum::<u64>(), 256 << 10);
    }

    #[test]
    fn fewer_bytes_than_the_range_are_shared_by_the_parts() {
        let c = Counters::new();
        let at = 2 * W - (64 << 10);
        // 128 KiB asked, 64 KiB really copied: 32 KiB to each class.
        c.note(by_window, false, Kind::Refresh, at, 128 << 10, 64 << 10);
        let (bytes, _) = c.take();
        assert_eq!(bytes[Kind::Refresh as usize][1], 32 << 10);
        assert_eq!(bytes[Kind::Refresh as usize][2], 32 << 10);
    }

    #[test]
    fn empty_and_huge_ranges_are_cheap_and_exact() {
        let c = Counters::new();
        c.note(by_window, false, Kind::Watch, 0x1000, 0, 0);
        c.note(by_window, false, Kind::Watch, 0x1000, 10, 0);
        // 3 GiB in window 0: one class, at most LOOKUPS lookups, all the bytes.
        c.note(by_window, false, Kind::Watch, 0x10000, 3 << 30, 3 << 30);
        let (bytes, _) = c.take();
        assert_eq!(bytes[Kind::Watch as usize][0], 3 << 30);
        // The end of the address space does not wrap.
        c.note(by_window, false, Kind::Watch, usize::MAX - 100, 1000, 1000);
        assert!(c.take().0[Kind::Watch as usize].iter().sum::<u64>() <= 1000);
    }

    #[test]
    fn a_hook_answer_out_of_range_counts_as_the_last_class() {
        let c = Counters::new();
        c.note(|_| 200, false, Kind::Land, 0x10000, 0x1000, 0x1000);
        assert_eq!(c.take().0[Kind::Land as usize][NAMES.len() - 1], 0x1000);
    }

    #[test]
    fn check_says_a_card_blind_range_once_and_not_the_others() {
        let c = Counters::new();
        for _ in 0..5 {
            c.note(by_window, true, Kind::Copy, 0x10000, 0x4000, 0x4000);
        }
        // Another class, another kind, another MiB.
        c.note(by_window, true, Kind::Copy, W + 0x10000, 0x4000, 0x4000);
        c.note(by_window, true, Kind::Whole, 0x10000, 0x4000, 0x4000);
        c.note(by_window, true, Kind::Copy, 0x30_0000, 0x4000, 0x4000);
        c.note(by_window, true, Kind::Copy, 2 * W, 0x4000, 0x4000);
        c.note(by_window, true, Kind::Copy, 7 * W, 0x4000, 0x4000);
        assert_eq!(c.said(), 4, "cpu once, noaccess, the other kind, the other MiB; gpu_ro and other not");
        // Counting without check says nothing.
        let quiet = Counters::new();
        quiet.note(by_window, false, Kind::Copy, 0x10000, 0x4000, 0x4000);
        assert_eq!(quiet.said(), 0);
    }

    #[test]
    fn check_stops_at_its_cap() {
        let c = Counters::new();
        for i in 0..LOGGED_MAX * 3 {
            c.note(by_window, true, Kind::Copy, i << 20, 0x1000, 0x1000);
        }
        assert_eq!(c.said(), LOGGED_MAX);
        // The counts go on.
        assert_eq!(c.take().0[Kind::Copy as usize][0], (LOGGED_MAX as u64 * 3) * 0x1000);
    }

    #[test]
    fn the_line_has_a_column_per_class_and_the_totals_add_up() {
        let c = Counters::new();
        c.frames.store(2, Relaxed);
        c.note(by_window, false, Kind::Copy, 0x10000, 0x4000, 0x4000);
        c.note(by_window, false, Kind::Copy, 2 * W, 0x8000, 0x8000);
        c.note(by_window, false, Kind::Watch, 2 * W, 0x8000, 0x8000);
        let taken = c.take();
        let line = format(&taken);
        assert!(line.starts_with("MEMCLASS_COPIES frames=2 "), "{line}");
        for name in NAMES {
            assert!(line.contains(&format!(" {name}=")), "{name} in {line}");
        }
        // 16 KiB over 2 frames = 8.0 KiB in cpu; 32 KiB = 16.0 in gpu_ro; the total 24.0.
        assert!(line.contains(" cpu=0.0/8.0/0.0/0.0/0.0/0.0/0.0"), "{line}");
        assert!(line.contains(" gpu_ro=0.0/16.0/0.0/0.0/0.0/4.0/0.0"), "{line}");
        assert!(line.contains(" total=0.0/24.0/0.0/0.0/0.0/4.0/0.0"), "{line}");
        // Taken, they are back to 0.
        assert!(c.take().0.iter().flatten().all(|n| *n == 0));
    }

    #[test]
    fn neighbouring_pages_make_one_run_and_separate_ones_two() {
        let mut got = Vec::new();
        runs([0x1000, 0x2000, 0x3000, 0x8000, 0x9000, 0x20000].into_iter(), 0x1000, |a, n| got.push((a, n)));
        assert_eq!(got, [(0x1000, 0x3000), (0x8000, 0x2000), (0x20000, 0x1000)]);
        got.clear();
        runs(std::iter::empty(), 0x1000, |a, n| got.push((a, n)));
        assert!(got.is_empty());
        runs(std::iter::once(0x5000), 0x1000, |a, n| got.push((a, n)));
        assert_eq!(got, [(0x5000, 0x1000)]);
    }

    // This one takes the crate's `HOOK` and `FROZEN` for good: it publishes a hook and freezes the
    // table, and neither can be undone, so no other test of this crate may expect a virgin state.
    #[test]
    fn a_published_table_answers_a_class_without_counting() {
        assert_eq!(served(None, 0x1000), None, "no table, no answer");
        // Class by the address's 4 GiB window, as `leonida-hle` numbers them.
        assert_eq!(served(Some(|a| (a >> 32) as u8), 2 << 32), Some(2));
        assert_eq!(served(Some(|_| 200), 0), Some(NAMES.len() as u8 - 1), "an answer past the names is the last");
        // The published API itself: a hook handed over without the measure answers and counts nothing.
        assert_eq!(class_of(2 << 32), None, "nothing published before this test");
        publish(|a| (a >> 32) as u8);
        assert_eq!(class_of(2 << 32), Some(2), "the published hook answers");
        assert!(!on(), "publishing a hook counts nothing");
        note(Kind::Copy, 0x10000, 0x1000, 0x1000);
        presented();
        assert!(line().is_none(), "a published table records nothing");
        // The stop is carried by the answer: a stale class is a wrong answer, not an old one.
        assert!(!frozen(), "published until told otherwise");
        freeze();
        assert!(frozen());
        assert_eq!(class_of(2 << 32), None, "a frozen table answers nothing");
    }

    #[test]
    fn without_a_hook_nothing_is_counted() {
        // (One test publishes the global hook; counting is what `on()` says, and it is off here.)
        assert!(!on());
        note(Kind::Copy, 0x10000, 0x1000, 0x1000);
        presented();
        assert!(line().is_none());
    }
}
