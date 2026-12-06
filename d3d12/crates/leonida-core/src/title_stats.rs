//! Diagnostics: what our code does on the title's threads, outside the spans
//! the timeline already has: the faults our vectored exception handlers take
//! (by what they did with them), the console instructions we emulate (by
//! opcode), the detours and import hooks the title runs into, the HLE calls it
//! makes most and its list calls.
//!
//! Two consumers, both off by default:
//! - `LEONIDA_TITLE_THREAD_STATS=1` logs one line per presented frame: for
//!   each category, the entries and the milliseconds they took, summed over
//!   every thread that ran them ([`frame_line`]);
//! - a timeline (`LEONIDA_TIMELINE`, in `leonida-gpu`) installs a [`set_sink`]:
//!   every entry then also becomes a span of its category's name, so the
//!   summary names what it used to call "outside our spans".
//!
//! An entry is an [`Entry`] guard: made where our code begins, dropped where it
//! ends; [`Entry::set`] says what it turned out to be. With both consumers off
//! a guard is one relaxed load of a flag and nothing else (no clock read, no
//! store). With either on it is two reads of the performance counter and one
//! atomic addition (count and nanoseconds packed in one word), plus the sink's
//! own work. No thread-local state, no lock, no allocation: it may run inside
//! an exception handler, on any thread, at any time.
//!
//! Entries nest: a fault taken inside an HLE call counts in both.

use std::sync::atomic::{AtomicU8, AtomicU64, AtomicUsize, Ordering::Relaxed};

/// What our code did on a title thread.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Cat {
    /// The write watch opened a guarded block for a write (`watch.rs`).
    WatchOpen,
    /// The write watch did a store for the title beside a guarded block
    /// (`titlewrite::store`).
    WatchStore,
    /// A read of a block the watch had taken away came back (`came_back`).
    WatchRead,
    /// One of our own guarded copies (`safecopy`) faulted and failed.
    OurCopy,
    /// A `PAGE_GUARD` page of ours was touched (`shadow/noncoherent`).
    PageGuard,
    /// A page of the write-combined heap was committed on demand
    /// (`wcdemand`).
    WcPage,
    /// A page of an alias view was committed on demand (`xmem_alias`).
    AliasPage,
    /// A handler of ours looked at a fault and passed it on.
    Declined,
    /// `clwb` emulated (`console_insn.rs`).
    InsnClwb,
    /// `monitorx` emulated.
    InsnMonitorx,
    /// `mwaitx` emulated (its wait included).
    InsnMwaitx,
    /// `clzero` emulated.
    InsnClzero,
    /// A whole `clzero` loop emulated in one exception.
    InsnClzeroLoop,
    /// `rdpru` emulated.
    InsnRdpru,
    /// `extrq`/`insertq` emulated.
    InsnSse4a,
    /// Another console instruction emulated (`crash.rs`'s fallback path:
    /// `clwb` loops, SSE4a).
    InsnOther,
    /// An exception none of ours took: the crash handler saw it pass.
    Exception,
    /// Our part of the title's `memcpy`/`memmove`/`memset` beside a guarded
    /// block (`titlewrite`).
    HookCopy,
    /// Our part of a detour on a title function (streamed chunks, view
    /// slots, the write-combined heap).
    Detour,
    /// `XMemAllocDefault`, `XMemFreeDefault`, `XMemVirtualAlloc`,
    /// `XMemVirtualQuery`.
    HleXmem,
    /// `XAsyncGetStatus`, `XAsyncGetResultSize`, `XAsyncGetResult`.
    HleXasync,
    /// A list call of the title's (THIN appends included), as `copystat`
    /// times it. Never a span: the timeline has these as its own events.
    ListCall,
}

/// How many categories there are.
pub const CATS: usize = Cat::ListCall as usize + 1;

/// Every category, in order.
pub const ALL: [Cat; CATS] = [
    Cat::WatchOpen,
    Cat::WatchStore,
    Cat::WatchRead,
    Cat::OurCopy,
    Cat::PageGuard,
    Cat::WcPage,
    Cat::AliasPage,
    Cat::Declined,
    Cat::InsnClwb,
    Cat::InsnMonitorx,
    Cat::InsnMwaitx,
    Cat::InsnClzero,
    Cat::InsnClzeroLoop,
    Cat::InsnRdpru,
    Cat::InsnSse4a,
    Cat::InsnOther,
    Cat::Exception,
    Cat::HookCopy,
    Cat::Detour,
    Cat::HleXmem,
    Cat::HleXasync,
    Cat::ListCall,
];

impl Cat {
    /// The span's name in a timeline, and the category's in the line.
    pub const fn name(self) -> &'static str {
        match self {
            Cat::WatchOpen => "fault: write watch opened a block",
            Cat::WatchStore => "fault: write watch stored beside a guard",
            Cat::WatchRead => "fault: watched read came back",
            Cat::OurCopy => "fault: our copy failed",
            Cat::PageGuard => "fault: PAGE_GUARD of ours",
            Cat::WcPage => "fault: wc heap page committed",
            Cat::AliasPage => "fault: alias view page committed",
            Cat::Declined => "fault: looked at, passed on",
            Cat::InsnClwb => "insn: clwb",
            Cat::InsnMonitorx => "insn: monitorx",
            Cat::InsnMwaitx => "insn: mwaitx",
            Cat::InsnClzero => "insn: clzero",
            Cat::InsnClzeroLoop => "insn: clzero loop",
            Cat::InsnRdpru => "insn: rdpru",
            Cat::InsnSse4a => "insn: extrq/insertq",
            Cat::InsnOther => "insn: other",
            Cat::Exception => "exception: not ours",
            Cat::HookCopy => "hook: copy beside a guard",
            Cat::Detour => "detour: our part",
            Cat::HleXmem => "hle: XMem",
            Cat::HleXasync => "hle: XAsync",
            Cat::ListCall => "list calls",
        }
    }

    /// The short key in the per-frame line.
    pub const fn key(self) -> &'static str {
        match self {
            Cat::WatchOpen => "watch_open",
            Cat::WatchStore => "watch_store",
            Cat::WatchRead => "watch_read",
            Cat::OurCopy => "our_copy",
            Cat::PageGuard => "page_guard",
            Cat::WcPage => "wc_page",
            Cat::AliasPage => "alias_page",
            Cat::Declined => "declined",
            Cat::InsnClwb => "insn_clwb",
            Cat::InsnMonitorx => "insn_monitorx",
            Cat::InsnMwaitx => "insn_mwaitx",
            Cat::InsnClzero => "insn_clzero",
            Cat::InsnClzeroLoop => "insn_clzero_loop",
            Cat::InsnRdpru => "insn_rdpru",
            Cat::InsnSse4a => "insn_sse4a",
            Cat::InsnOther => "insn_other",
            Cat::Exception => "exception",
            Cat::HookCopy => "hook_copy",
            Cat::Detour => "detour",
            Cat::HleXmem => "hle_xmem",
            Cat::HleXasync => "hle_xasync",
            Cat::ListCall => "list_call",
        }
    }
}

/// Bits of [`ACTIVE`].
const STATS: u8 = 1;
const SINK: u8 = 2;

/// Who wants entries: [`STATS`] and/or [`SINK`]. Zero: nobody, a guard does
/// nothing.
static ACTIVE: AtomicU8 = AtomicU8::new(0);
/// A span sink: `fn(name, t0, t1)` in performance-counter ticks.
static SINK_FN: AtomicUsize = AtomicUsize::new(0);

/// A category's word: entries in the top 24 bits, nanoseconds in the low
/// [`NANO_BITS`] (18 minutes; the line takes them every frame).
const NANO_BITS: u32 = 40;
const NANO_MASK: u64 = (1 << NANO_BITS) - 1;

/// The packed word that adds `count` entries of `nanos` in all.
#[inline(always)]
const fn pack(count: u64, nanos: u64) -> u64 {
    (count << NANO_BITS).wrapping_add(nanos & NANO_MASK)
}

/// Entries and nanoseconds of a packed word.
#[inline(always)]
const fn unpack(word: u64) -> (u64, u64) {
    (word >> NANO_BITS, word & NANO_MASK)
}

/// Counts since the last frame, packed.
static WORDS: [AtomicU64; CATS] = [const { AtomicU64::new(0) }; CATS];

/// Whether `value` (of `LEONIDA_TITLE_THREAD_STATS`) asks for the line.
fn wanted(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "1")
}

/// Whether this build honours `value`: only the diagnostics build, the one
/// whose present (`frame_ends` in leonida-gpu) takes the counters every frame.
/// Elsewhere nobody would empty them and the packed words would overflow.
fn wanted_in_this_build(value: Option<&str>) -> bool {
    cfg!(feature = "diagnostics") && wanted(value)
}

/// Reads `LEONIDA_TITLE_THREAD_STATS` once (`=1`: one line of what our code
/// did on the title's threads per presented frame; off by default; without
/// effect outside the diagnostics build). Called before title code runs and at
/// every frame; cheap after the first time.
pub fn init() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // `LEONIDA_TITLE_THREAD_STATS=1` logs one line per presented frame: entries and ms of our faults,
        // emulated instructions, hooks and HLE calls on the title's threads, by category (off by default).
        if wanted_in_this_build(std::env::var("LEONIDA_TITLE_THREAD_STATS").ok().as_deref()) {
            ACTIVE.fetch_or(STATS, Relaxed);
        }
    });
}

/// Whether the per-frame line is on.
pub fn stats_on() -> bool {
    ACTIVE.load(Relaxed) & STATS != 0
}

/// Every entry from now on is also handed to `sink` as a span of its
/// category's name (`t0`, `t1` in performance-counter ticks); [`Cat::ListCall`]
/// excepted. The sink must be callable from an exception handler on any
/// thread.
pub fn set_sink(sink: fn(&'static str, u64, u64)) {
    SINK_FN.store(sink as usize, Relaxed);
    ACTIVE.fetch_or(SINK, Relaxed);
}

/// The performance counter on Windows (the timeline's clock); nanoseconds
/// since the first call elsewhere.
#[inline(always)]
pub fn ticks() -> u64 {
    #[cfg(windows)]
    {
        let mut t = 0i64;
        // SAFETY: a valid out pointer.
        unsafe { windows_sys::Win32::System::Performance::QueryPerformanceCounter(&mut t) };
        t as u64
    }
    #[cfg(not(windows))]
    {
        static BASE: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        BASE.get_or_init(std::time::Instant::now).elapsed().as_nanos() as u64 + 1
    }
}

/// [`ticks`] per second.
fn frequency() -> u64 {
    static FREQ: AtomicU64 = AtomicU64::new(0);
    let f = FREQ.load(Relaxed);
    if f != 0 {
        return f;
    }
    #[cfg(windows)]
    let f = {
        let mut f = 0i64;
        // SAFETY: a valid out pointer.
        unsafe { windows_sys::Win32::System::Performance::QueryPerformanceFrequency(&mut f) };
        (f as u64).max(1)
    };
    #[cfg(not(windows))]
    let f = 1_000_000_000;
    FREQ.store(f, Relaxed);
    f
}

/// Nanoseconds in `ticks` at `freq` ticks a second.
#[inline(always)]
const fn nanos_of(ticks: u64, freq: u64) -> u64 {
    ((ticks as u128 * 1_000_000_000) / freq as u128) as u64
}

/// Our code on a title thread, from where it is made until it is dropped.
#[must_use = "the entry ends where it is dropped"]
pub struct Entry {
    /// When it began (0: nobody wants it).
    t0: u64,
    cat: Cat,
}

/// An entry of `cat` begins (see [`Entry::set`] to say later what it was).
#[inline(always)]
pub fn enter(cat: Cat) -> Entry {
    Entry {
        t0: if ACTIVE.load(Relaxed) != 0 { ticks() } else { 0 },
        cat,
    }
}

impl Entry {
    /// What this entry turned out to be.
    #[inline(always)]
    pub fn set(&mut self, cat: Cat) {
        self.cat = cat;
    }
}

impl Drop for Entry {
    #[inline(always)]
    fn drop(&mut self) {
        if self.t0 != 0 {
            finish(self.cat, self.t0);
        }
    }
}

#[inline(never)]
fn finish(cat: Cat, t0: u64) {
    let t1 = ticks();
    let active = ACTIVE.load(Relaxed);
    if active & STATS != 0 {
        WORDS[cat as usize].fetch_add(pack(1, nanos_of(t1.saturating_sub(t0), frequency())), Relaxed);
    }
    if active & SINK != 0 && cat != Cat::ListCall {
        let sink = SINK_FN.load(Relaxed);
        if sink != 0 {
            // SAFETY: stored by `set_sink` from a `fn(&'static str, u64, u64)`.
            let sink: fn(&'static str, u64, u64) = unsafe { std::mem::transmute(sink) };
            sink(cat.name(), t0, t1);
        }
    }
}

/// `count` entries of `cat` that took `nanos` in all, timed by the caller
/// (counted only for the line, never a span).
#[inline(always)]
pub fn add(cat: Cat, count: u64, nanos: u64) {
    if ACTIVE.load(Relaxed) & STATS != 0 {
        WORDS[cat as usize].fetch_add(pack(count, nanos), Relaxed);
    }
}

/// Entries and nanoseconds of each category since the last call, the
/// counters set back to zero.
pub fn take() -> [(u64, u64); CATS] {
    std::array::from_fn(|i| unpack(WORDS[i].swap(0, Relaxed)))
}

/// The line of one frame: `took` entries and nanoseconds by category (as
/// [`take`] gives them), the categories with none left out.
pub fn format_line(frame: u64, took: &[(u64, u64); CATS]) -> String {
    use std::fmt::Write;
    let (mut count, mut nanos) = (0u64, 0u64);
    let mut parts = String::new();
    for (cat, &(n, ns)) in ALL.iter().zip(took) {
        if n == 0 && ns == 0 {
            continue;
        }
        if *cat != Cat::ListCall {
            count += n;
            nanos += ns;
        }
        let _ = write!(parts, " {}={}/{:.3}ms", cat.key(), n, ns as f64 / 1e6);
    }
    format!(
        "title-thread stats: frame {frame}: ours {count}/{:.3}ms (list calls apart);{}",
        nanos as f64 / 1e6,
        if parts.is_empty() { " nothing" } else { &parts }
    )
}

/// At a present: the line for the frame that ends, if `LEONIDA_TITLE_THREAD_STATS=1`.
pub fn frame_line() -> Option<String> {
    init();
    if !stats_on() {
        return None;
    }
    static FRAME: AtomicU64 = AtomicU64::new(0);
    let frame = FRAME.fetch_add(1, Relaxed);
    Some(format_line(frame, &take()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_keys_follow_the_order() {
        for (i, cat) in ALL.iter().enumerate() {
            assert_eq!(*cat as usize, i);
        }
        let mut keys: Vec<&str> = ALL.iter().map(|c| c.key()).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), CATS);
        let mut names: Vec<&str> = ALL.iter().map(|c| c.name()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), CATS);
    }

    #[test]
    fn a_word_adds_counts_and_nanoseconds_apart() {
        let mut word = 0u64;
        for ns in [1_000u64, 2_500, 999_999] {
            word = word.wrapping_add(pack(1, ns));
        }
        word = word.wrapping_add(pack(45_000, 7_000_000));
        assert_eq!(unpack(word), (45_003, 1_000 + 2_500 + 999_999 + 7_000_000));
        // A whole second of a frame, a million entries: both still fit.
        assert_eq!(unpack(pack(1_000_000, 1_000_000_000)), (1_000_000, 1_000_000_000));
    }

    #[test]
    fn ticks_become_nanoseconds() {
        assert_eq!(nanos_of(10, 10_000_000), 1_000);
        assert_eq!(nanos_of(3, 3), 1_000_000_000);
        assert_eq!(nanos_of(u64::MAX / 2, 10_000_000), ((u64::MAX / 2) as u128 * 100) as u64);
    }

    #[test]
    fn the_switch_wants_one() {
        assert!(wanted(Some("1")));
        assert!(wanted(Some(" 1 ")));
        assert!(!wanted(Some("0")));
        assert!(!wanted(Some("")));
        assert!(!wanted(None));
    }

    /// Only the diagnostics build, whose present empties the counters, turns
    /// the switch on; a release build ignores it.
    #[test]
    fn the_switch_is_diagnostics_only() {
        assert_eq!(wanted_in_this_build(Some("1")), cfg!(feature = "diagnostics"));
        assert!(!wanted_in_this_build(Some("0")));
        assert!(!wanted_in_this_build(None));
    }

    #[test]
    fn the_line_lists_what_happened_and_sums_ours() {
        let mut took = [(0u64, 0u64); CATS];
        took[Cat::WatchOpen as usize] = (12, 310_000);
        took[Cat::InsnMwaitx as usize] = (3, 4_500_000);
        took[Cat::ListCall as usize] = (45_000, 9_000_000);
        let line = format_line(7, &took);
        assert_eq!(
            line,
            "title-thread stats: frame 7: ours 15/4.810ms (list calls apart); \
             watch_open=12/0.310ms insn_mwaitx=3/4.500ms list_call=45000/9.000ms"
        );
        assert_eq!(
            format_line(0, &[(0, 0); CATS]),
            "title-thread stats: frame 0: ours 0/0.000ms (list calls apart); nothing"
        );
    }

    /// The global path: off, an entry counts nothing; on, entries from many
    /// threads add up and [`take`] empties the counters. One test, so that no
    /// other test of this module sees the flag on.
    #[test]
    fn entries_count_only_when_asked_and_add_up_across_threads() {
        // Off: nothing is timed or counted.
        {
            let e = enter(Cat::HleXmem);
            assert_eq!(e.t0, 0);
        }
        add(Cat::ListCall, 5, 5);
        assert!(take().iter().all(|&w| w == (0, 0)));

        ACTIVE.fetch_or(STATS, Relaxed);
        let threads: Vec<_> = (0..4)
            .map(|_| {
                std::thread::spawn(|| {
                    for i in 0..1000 {
                        let mut e = enter(Cat::Declined);
                        if i % 2 == 0 {
                            e.set(Cat::WatchOpen);
                        }
                    }
                    add(Cat::ListCall, 10, 1_000);
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        let took = take();
        ACTIVE.fetch_and(!STATS, Relaxed);
        assert_eq!(took[Cat::WatchOpen as usize].0, 2000);
        assert_eq!(took[Cat::Declined as usize].0, 2000);
        assert_eq!(took[Cat::ListCall as usize], (40, 4_000));
        assert!(take().iter().all(|&w| w == (0, 0)));
    }
}
