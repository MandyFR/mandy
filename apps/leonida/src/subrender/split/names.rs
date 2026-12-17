//! Whether the pieces of a split phase find bound what the whole phase finds.
//!
//! The title's passes bind textures, buffers and constants by name into
//! their thread's context, where a later pass may read what an earlier one
//! bound. A piece begins with an empty context and what `super::bind_common`
//! binds again. A name it lacks is read as nothing: a black mirror, a light
//! without its shadow.
//!
//! So what each phase reads as nothing is looked at where the title reads it:
//! when it fills a descriptor table from the names ([`table_read`], each draw's
//! and dispatch's; [`block_read`], a global block's). While the phase is whole
//! ([`LEARN`] frames at first) every name read as nothing is noted, by the
//! stretch between two cuts it is read in: one bound only later in the phase is
//! nothing to the passes before, and not to those behind. A piece that reads
//! another name as nothing there lacks it: the phase is whole for
//! [`AGAIN`] frames, as the place or the weather may have changed what it
//! reads, and a name a piece lacks once more after that ends the split for
//! good, with the names in the log. (A table may hold a name its program does
//! not use: then the split ends for nothing. `LEONIDA_PHASE_SPLIT_NAMES=0` only
//! logs, to see whether the picture differs.)
//!
//! It does not see a name that is bound to something else than in the whole
//! phase. The pieces are given names by the title's own functions only, from
//! the title's words, which no piece writes.

use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

/// Where a context keeps what is bound by name, an address each: views that
/// are read, views that are written, constants.
const SRV_AT: usize = 0x40;
const UAV_AT: usize = 0x39C0;
pub(super) const CBV_AT: usize = 0x5540;
/// How many names each has.
const SRVS: usize = (UAV_AT - SRV_AT) / 8;
const UAVS: usize = (CBV_AT - UAV_AT) / 8;
pub(super) const CBVS: usize = (0x6200 - CBV_AT) / 8;
const NAMES: usize = SRVS + UAVS + CBVS;
/// The stretches between the cuts of a phase: up to three cuts.
const STRETCHES: usize = 4;
const WORDS: usize = (NAMES * STRETCHES).div_ceil(64);

/// Where the part of a context lies that the title passes to its table fill.
const FILL_AT: usize = 0x1_2780;

/// Frames the whole phase is looked at before it is split, and again after a
/// piece lacked a name.
pub(super) const LEARN: u32 = 120;
pub(super) const AGAIN: u32 = 30;

/// What a thread reads names for: nothing looked at, the whole phase, a piece
/// (of lighting, 0, or phase 11, 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reads {
    None,
    Whole(u8),
    Piece(u8),
}

thread_local! {
    static READS: Cell<Reads> = const { Cell::new(Reads::None) };
    /// Which stretch of the phase this thread records.
    static STRETCH: Cell<usize> = const { Cell::new(0) };
}

/// This thread begins to record a phase or a piece, or ends it.
pub(super) fn reads(what: Reads) {
    READS.set(what);
    STRETCH.set(0);
}

/// This thread is at the cut in front of `stretch`, in a piece that begins
/// there or in the whole phase.
pub(super) fn at_cut(stretch: usize) {
    STRETCH.set(stretch.min(STRETCHES - 1));
}

/// Whether this thread's reads are looked at.
pub(super) fn reading() -> bool {
    READS.get() != Reads::None
}

type Bits = [AtomicU64; WORDS];

fn has(bits: &Bits, name: usize) -> bool {
    bits[name / 64].load(Ordering::Relaxed) & 1 << (name % 64) != 0
}

/// Adds `name`; whether it was not there.
fn add(bits: &Bits, name: usize) -> bool {
    let bit = 1u64 << (name % 64);
    let word = &bits[name / 64];
    word.load(Ordering::Relaxed) & bit == 0 && word.fetch_or(bit, Ordering::Relaxed) & bit == 0
}

/// What is known of one phase's names, by stretch and name
/// (`stretch * NAMES + name`).
pub(super) struct Names {
    /// Read as nothing by the whole phase.
    whole: Bits,
    /// Read as nothing by a piece, and not by the whole phase so far: this
    /// frame, and in an earlier one.
    lacked: Bits,
    doubted: Bits,
    any_lacked: AtomicBool,
    /// Frames still to be looked at whole, and whether one was this frame.
    left: AtomicU32,
    ran_whole: AtomicBool,
    off: AtomicBool,
}

/// Whether a name the pieces lack ends the split.
fn decides() -> bool {
    static DECIDES: OnceLock<bool> = OnceLock::new();
    *DECIDES.get_or_init(|| decides_by(std::env::var("LEONIDA_PHASE_SPLIT_NAMES").ok().as_deref()))
}

fn decides_by(text: Option<&str>) -> bool {
    !matches!(text.map(|t| t.trim().to_ascii_lowercase()).as_deref(), Some("0" | "off" | "false" | "no"))
}

pub(super) static LIGHT: Names = Names::new();
pub(super) static P11: Names = Names::new();

impl Names {
    const fn new() -> Self {
        Self {
            whole: [const { AtomicU64::new(0) }; WORDS],
            lacked: [const { AtomicU64::new(0) }; WORDS],
            doubted: [const { AtomicU64::new(0) }; WORDS],
            any_lacked: AtomicBool::new(false),
            left: AtomicU32::new(LEARN),
            ran_whole: AtomicBool::new(false),
            off: AtomicBool::new(false),
        }
    }

    pub(super) fn may_split(&self) -> bool {
        self.left.load(Ordering::Relaxed) == 0 && !self.off.load(Ordering::Relaxed)
    }

    /// `name` was read with nothing bound, by a `piece` or the whole phase.
    fn read_as_nothing(&self, name: usize, piece: bool) {
        if !piece {
            add(&self.whole, name);
        } else if !has(&self.whole, name) && add(&self.lacked, name) {
            self.any_lacked.store(true, Ordering::Relaxed);
        }
    }

    /// A frame's render phases are recorded: no thread reads a name now.
    pub(super) fn frame_ended(&self, phase: &str) {
        self.ended(phase, decides());
    }

    fn ended(&self, phase: &str, decides: bool) {
        if self.ran_whole.swap(false, Ordering::Relaxed) {
            let left = self.left.load(Ordering::Relaxed);
            self.left.store(left.saturating_sub(1), Ordering::Relaxed);
        }
        if !self.any_lacked.swap(false, Ordering::Relaxed) {
            return;
        }
        let mut names = Vec::new();
        let (mut again, mut new) = (false, false);
        for name in (0..NAMES * STRETCHES).filter(|&name| has(&self.lacked, name)) {
            let first = add(&self.doubted, name);
            again |= !first;
            new |= first;
            names.push(format!("{}{}", called(name), id_words(name)));
        }
        for word in &self.lacked {
            word.store(0, Ordering::Relaxed);
        }
        let names = names.join(" ");
        if !decides {
            if new {
                tracing::info!("phase split: {phase}: a piece found nothing bound for {names} (LEONIDA_PHASE_SPLIT_NAMES=0: only said)");
            }
        } else if again {
            self.off.store(true, Ordering::Relaxed);
            tracing::warn!(
                "phase split: {phase} stays whole from now on: a piece found nothing bound where the whole phase does not, twice: {names}"
            );
        } else {
            self.left.store(AGAIN, Ordering::Relaxed);
            tracing::info!("phase split: {phase} is looked at whole for {AGAIN} frames: a piece found nothing bound for {names}");
        }
    }

    /// For the 30 s line.
    pub(super) fn says(&self) -> &'static str {
        let lacks = || self.doubted.iter().any(|w| w.load(Ordering::Relaxed) != 0);
        match (self.off.load(Ordering::Relaxed), self.left.load(Ordering::Relaxed)) {
            (true, _) => "lacked by its pieces, whole for good",
            (_, 0) if lacks() && !decides() => "lacked by its pieces, split all the same",
            (_, 0) => "as in the whole phase",
            _ => "being learned",
        }
    }
}

/// A name for the log: the stretch, the kind as a shader has it, the number.
fn called(name: usize) -> String {
    let (stretch, name) = (name / NAMES, name % NAMES);
    match name {
        n if n < SRVS => format!("{stretch}:t{n}"),
        n if n < SRVS + UAVS => format!("{stretch}:u{}", n - SRVS),
        n => format!("{stretch}:b{}", n - SRVS - UAVS),
    }
}

/// Where the title keeps the numbers of the names its lighting and phase 11
/// bind (a name's number is given when the title starts): offsets in the image.
const ID_WORDS: [(usize, usize); 12] = [
    (0x763_B900, 0x763_BA00),
    (0x765_8A00, 0x765_8B00),
    (0x766_6700, 0x766_7800),
    (0x7B9_A300, 0x7B9_A500),
    (0x840_6000, 0x840_6500),
    (0x849_B300, 0x849_B500),
    (0x84D_CB00, 0x84D_CF00),
    (0x852_7B00, 0x852_7D00),
    (0x856_2600, 0x856_2700),
    (0x876_9C00, 0x877_0000),
    (0x8D4_1D00, 0x8D4_2300),
    (0x9E6_F100, 0x9E6_F200),
];

/// For the log: the title's words that hold the number of `name`, by which its
/// binding is found in the title's code. Empty without the title.
fn id_words(name: usize) -> String {
    let base = super::BASE.load(Ordering::Relaxed);
    if !super::PLACED.load(Ordering::Acquire) {
        return String::new();
    }
    let name = match name % NAMES {
        n if n < SRVS => n,
        n if n < SRVS + UAVS => n - SRVS,
        n => n - SRVS - UAVS,
    };
    let mut at = Vec::new();
    for (from, to) in ID_WORDS {
        for rva in (from..to).step_by(2) {
            // SAFETY: the title's data, in the image the places are of.
            let word = unsafe { ((base + rva) as *const u16).read_volatile() };
            if word != 0 && usize::from(word >> 2) == name {
                at.push(format!("{rva:x}"));
            }
        }
    }
    at.truncate(8);
    format!("({})", at.join(","))
}

/// Each name that `layout` takes from `gctx` and that has nothing bound. Its
/// entries are a word each from +0x18 on (the name in the low 11 bits): as
/// many as `counts` says of views that are read, views that are written and
/// constants.
///
/// # Safety
/// `gctx` is a live context, `layout` one of the title's table layouts (or a
/// test's memory as long).
unsafe fn unbound(gctx: usize, layout: usize, counts: [usize; 3], mut each: impl FnMut(usize)) {
    let mut entry = layout + 0x18;
    let kinds = [(SRV_AT, SRVS, 0), (UAV_AT, UAVS, SRVS), (CBV_AT, CBVS, SRVS + UAVS)];
    for (count, (at, most, first)) in counts.into_iter().zip(kinds) {
        for _ in 0..count {
            // SAFETY: by contract; a name is looked up inside its array.
            unsafe {
                let name = (entry as *const u32).read() as usize & 0x7FF;
                if name < most && ((gctx + at + name * 8) as *const usize).read() == 0 {
                    each(first + name);
                }
            }
            entry += 4;
        }
    }
}

/// Looks at what this thread reads by `layout` from `gctx`; `counts` are the
/// entries' by kind, from the layout's bytes.
///
/// # Safety
/// As [`unbound`].
unsafe fn look(gctx: usize, layout: usize, counts: impl FnOnce(&dyn Fn(usize) -> usize) -> [usize; 3]) {
    let (phase, piece) = match READS.get() {
        Reads::None => return,
        Reads::Whole(phase) => (phase, false),
        Reads::Piece(phase) => (phase, true),
    };
    if gctx == 0 || layout == 0 {
        return;
    }
    let names = if phase == 0 { &LIGHT } else { &P11 };
    if !piece {
        names.ran_whole.store(true, Ordering::Relaxed);
    }
    // SAFETY: by contract: a byte of the layout.
    let byte = |at: usize| usize::from(unsafe { ((layout + at) as *const u8).read() });
    let from = STRETCH.get() * NAMES;
    // SAFETY: by contract.
    unsafe { unbound(gctx, layout, counts(&byte), |name| names.read_as_nothing(from + name, piece)) };
}

/// The title is about to fill a draw's or dispatch's table by `layout` from
/// the context whose part at `fill` it is given (`title+0x4d9efd0`).
///
/// # Safety
/// The arguments of that function.
pub(crate) unsafe fn table_read(fill: usize, layout: usize) {
    // SAFETY: by contract.
    unsafe { look(fill.wrapping_sub(FILL_AT), layout, |byte| [byte(0xB), byte(0xD), byte(0xF)]) };
}

/// The title filled a global block's table by `layout` from `gctx`
/// (`title+0x4fd29e0`).
///
/// # Safety
/// As [`unbound`].
pub(super) unsafe fn block_read(gctx: usize, layout: usize) {
    // SAFETY: by contract.
    unsafe { look(gctx, layout, |byte| [byte(0xA) + byte(0xB), byte(0xC) + byte(0xD), byte(0xF)]) };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A context's names.
    fn context() -> Vec<u64> {
        vec![0; 0x6200 / 8]
    }

    /// The layout of a table that takes `srvs`, `uavs` and `cbvs` from them.
    fn layout(srvs: &[u32], uavs: &[u32], cbvs: &[u32]) -> Vec<u32> {
        let mut words = vec![0u32; 6];
        words[2] = u32::from_le_bytes([0, 0, 0, srvs.len() as u8]);
        words[3] = u32::from_le_bytes([0, uavs.len() as u8, 0, cbvs.len() as u8]);
        // (The bits above the name say where in the table the entry goes.)
        words.extend([srvs, uavs, cbvs].concat().iter().enumerate().map(|(i, n)| n | (i as u32) << 16));
        words
    }

    fn bind(context: &mut [u64], at: usize, name: usize) {
        context[at / 8 + name] = 0xABC0;
    }

    fn found(context: &[u64], layout: &[u32]) -> Vec<String> {
        let mut out = Vec::new();
        let at = layout.as_ptr() as usize;
        // SAFETY: the test's own memory, as long as the title's.
        unsafe {
            let byte = |n: usize| usize::from(((at + n) as *const u8).read());
            unbound(context.as_ptr() as usize, at, [byte(0xB), byte(0xD), byte(0xF)], |n| out.push(called(n)));
        }
        out
    }

    #[test]
    fn the_arrays_are_where_the_title_clears_them() {
        assert_eq!((SRVS, UAVS, CBVS), (1840, 880, 408));
    }

    #[test]
    fn only_names_with_nothing_bound_are_found() {
        let mut c = context();
        let l = layout(&[3, 1839], &[7, 8], &[0, 407]);
        assert_eq!(found(&c, &l), ["0:t3", "0:t1839", "0:u7", "0:u8", "0:b0", "0:b407"]);
        bind(&mut c, SRV_AT, 3);
        bind(&mut c, UAV_AT, 8);
        bind(&mut c, CBV_AT, 407);
        assert_eq!(found(&c, &l), ["0:t1839", "0:u7", "0:b0"]);
        // A name past its array's end is not looked up.
        assert!(found(&c, &layout(&[], &[], &[2000])).is_empty());
    }

    fn whole_frames(names: &Names, n: u32) {
        for _ in 0..n {
            names.ran_whole.store(true, Ordering::Relaxed);
            names.frame_ended("test");
        }
    }

    #[test]
    fn a_phase_is_split_once_it_was_looked_at() {
        let names = Names::new();
        names.frame_ended("test");
        whole_frames(&names, LEARN - 1);
        assert!(!names.may_split(), "a frame without the phase does not count");
        whole_frames(&names, 1);
        assert!(names.may_split());
        assert_eq!(names.says(), "as in the whole phase");
    }

    #[test]
    fn what_the_whole_phase_reads_as_nothing_a_piece_may() {
        let names = Names::new();
        names.read_as_nothing(12, false);
        whole_frames(&names, LEARN);
        names.read_as_nothing(12, true);
        names.frame_ended("test");
        assert!(names.may_split());
    }

    #[test]
    fn a_name_the_pieces_lack_ends_the_split() {
        let names = Names::new();
        whole_frames(&names, LEARN);
        names.read_as_nothing(12, true);
        names.read_as_nothing(12, true);
        names.frame_ended("test");
        assert!(!names.may_split(), "whole again, to look");
        // The whole phase has it bound.
        whole_frames(&names, AGAIN);
        assert!(names.may_split());
        names.read_as_nothing(12, true);
        names.frame_ended("test");
        assert!(!names.may_split());
        whole_frames(&names, LEARN * 2);
        assert!(!names.may_split(), "for good");
        assert_eq!(names.says(), "lacked by its pieces, whole for good");
    }

    #[test]
    fn told_only_to_say_so_a_lacked_name_does_not_end_the_split() {
        assert!(decides_by(None) && decides_by(Some("1")) && !decides_by(Some(" off ")));
        let names = Names::new();
        whole_frames(&names, LEARN);
        for _ in 0..3 {
            names.read_as_nothing(12, true);
            names.ended("test", false);
            assert!(names.may_split());
        }
    }

    #[test]
    fn a_name_that_has_become_nothing_for_the_whole_phase_too_does_not() {
        let names = Names::new();
        whole_frames(&names, LEARN);
        names.read_as_nothing(12, true);
        names.frame_ended("test");
        names.read_as_nothing(12, false);
        whole_frames(&names, AGAIN);
        names.read_as_nothing(12, true);
        names.frame_ended("test");
        assert!(names.may_split());
        // Another one is looked at by itself.
        names.read_as_nothing(13, true);
        names.frame_ended("test");
        assert!(!names.may_split() && !names.off.load(Ordering::Relaxed));
    }

    #[test]
    fn the_titles_two_fills_are_looked_at_by_who_records() {
        let mut c = context();
        bind(&mut c, SRV_AT, 40);
        let gctx = c.as_ptr() as usize;
        let l = layout(&[40, 41], &[], &[]);
        let at = l.as_ptr() as usize;
        let whole = |n: usize| has(&P11.whole, n);
        // SAFETY: the test's own memory.
        unsafe {
            table_read(gctx + FILL_AT, at);
            assert!(!whole(41), "a thread that records another phase is not looked at");
            reads(Reads::Whole(1));
            table_read(gctx + FILL_AT, at);
            assert!(whole(41) && !whole(40) && P11.ran_whole.load(Ordering::Relaxed));
            reads(Reads::Piece(1));
            block_read(gctx, at);
            assert!(!P11.any_lacked.load(Ordering::Relaxed));
            // Behind a cut the whole phase was not seen to read it so.
            at_cut(1);
            block_read(gctx, at);
            assert!(P11.any_lacked.load(Ordering::Relaxed) && has(&P11.lacked, NAMES + 41));
            assert_eq!(called(NAMES + 41), "1:t41");
            reads(Reads::None);
        }
        assert!(!reading());
    }
}
