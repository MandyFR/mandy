//! Counters of the "fresh" descriptor tables `State::tables` builds (`LEONIDA_FRESH_TABLE_STATS=1`, off by default).
//!
//! Step E0 of the plan to read descriptor tables through index lists: numbers only, no change of behaviour. Off, a
//! call site costs one load of a `OnceLock` and a branch; on, relaxed atomic adds on plain statics (no allocation,
//! no lock, no `thread_local`), and one log line with the frame-rate line.
//!
//! What it tells (per frame): tables made fresh and built, tables found again in the same list, the size `n` of each
//! (1, 2-4, 5-16, 17-64, more), what made each fresh (a constant buffer, a 16-bit half view, an R9G9B9E5 cast, any
//! other need of a snapshot; the four as a bit set, so "constant buffer only" is its own count), tables too big for the
//! dynamic slots, constant buffers read in place or copied, constant copies made at submission, and tables built that
//! another list of the same frame had built already.
//!
//! Also, per frame: table constant buffers read from title memory where the bytes the card holds are the only ones (a
//! buffer the GPU owns, a piece a program writes, title memory flights in the air may write): what a port of the
//! card's own path for them would have to serve.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// A constant buffer in the table.
pub(crate) const WHY_CBV: u8 = 1;
/// A 16-bit view moved as integers.
pub(crate) const WHY_HALF: u8 = 2;
/// An R9G9B9E5 cast in conflict with a draw's writes.
pub(crate) const WHY_CAST: u8 = 4;
/// Anything else (a view beyond the title's own slots).
pub(crate) const WHY_OTHER: u8 = 8;

/// A table's constant buffer was read from title memory where the bytes the
/// card holds are the only ones: the GPU owns that memory (a taken buffer's),
/// a piece a program was declared to write (nothing is served: the slot is
/// null, its reads zeros), or title memory flights in the air may be writing.
pub(crate) const FROM_OWNED: usize = 0;
pub(crate) const FROM_WRITTEN_PIECE: usize = 1;
pub(crate) const FROM_FLIGHTS: usize = 2;
/// The number of reasons above.
pub(crate) const REASONS: usize = 3;

/// Sizes: 1, 2-4, 5-16, 17-64, more.
pub(crate) const BUCKETS: usize = 5;
const NAMES: [&str; BUCKETS] = ["1", "2-4", "5-16", "17-64", ">64"];

/// Whether the counters are on.
#[inline]
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LEONIDA_FRESH_TABLE_STATS").is_some_and(|v| v != "0"))
}

/// The bucket of a table of `n` descriptors.
pub(crate) fn bucket(n: u32) -> usize {
    match n {
        0..=1 => 0,
        2..=4 => 1,
        5..=16 => 2,
        17..=64 => 3,
        _ => 4,
    }
}

const SEEN: usize = 4096;

/// What was counted since the last line.
pub(crate) struct Counters {
    built: [AtomicU64; BUCKETS],
    found: [AtomicU64; BUCKETS],
    /// Built tables by the set of reasons (index: the bits above).
    why: [AtomicU64; 16],
    overflow: AtomicU64,
    cbv_in_place: AtomicU64,
    cbv_copied: AtomicU64,
    submit_copies: AtomicU64,
    elsewhere: AtomicU64,
    /// Table constant buffers read from title memory, by reason ([`FROM_OWNED`]: memory the GPU
    /// owns, [`FROM_WRITTEN_PIECE`]: a piece a program writes, [`FROM_FLIGHTS`]: flights' writes),
    /// and their bytes.
    constant_unread: [AtomicU64; REASONS],
    constant_unread_bytes: [AtomicU64; REASONS],
    seen: [AtomicU64; SEEN],
}

/// A copy of the counters, as [`Counters::take`] gives them.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub built: [u64; BUCKETS],
    pub found: [u64; BUCKETS],
    pub why: [u64; 16],
    pub overflow: u64,
    pub cbv_in_place: u64,
    pub cbv_copied: u64,
    pub submit_copies: u64,
    pub elsewhere: u64,
    pub constant_unread: [u64; REASONS],
    pub constant_unread_bytes: [u64; REASONS],
}

impl Counters {
    #[allow(clippy::declare_interior_mutable_const)]
    pub(crate) const fn new() -> Counters {
        Counters {
            built: [const { AtomicU64::new(0) }; BUCKETS],
            found: [const { AtomicU64::new(0) }; BUCKETS],
            why: [const { AtomicU64::new(0) }; 16],
            overflow: AtomicU64::new(0),
            cbv_in_place: AtomicU64::new(0),
            cbv_copied: AtomicU64::new(0),
            submit_copies: AtomicU64::new(0),
            elsewhere: AtomicU64::new(0),
            constant_unread: [const { AtomicU64::new(0) }; REASONS],
            constant_unread_bytes: [const { AtomicU64::new(0) }; REASONS],
            seen: [const { AtomicU64::new(0) }; SEEN],
        }
    }

    /// A fresh table of `n` descriptors was built, for the reasons `why`.
    pub(crate) fn built(&self, n: u32, why: u8) {
        self.built[bucket(n)].fetch_add(1, Relaxed);
        self.why[usize::from(why & 15)].fetch_add(1, Relaxed);
    }

    /// A fresh table of `n` descriptors was found again in the same list.
    pub(crate) fn found(&self, n: u32) {
        self.found[bucket(n)].fetch_add(1, Relaxed);
    }

    /// A fresh table was too big for the dynamic slots.
    pub(crate) fn overflow(&self) {
        self.overflow.fetch_add(1, Relaxed);
    }

    /// A table's constant buffer was read in place, or copied.
    pub(crate) fn cbv(&self, in_place: bool) {
        if in_place { &self.cbv_in_place } else { &self.cbv_copied }.fetch_add(1, Relaxed);
    }

    /// A constant copy was queued for the submission.
    pub(crate) fn submit_copy(&self) {
        self.submit_copies.fetch_add(1, Relaxed);
    }

    /// A table's constant buffer of `bytes` was read from title memory where
    /// the bytes the card holds are the only ones (`why`: [`FROM`]).
    pub(crate) fn constant_unread(&self, why: usize, bytes: u32) {
        self.constant_unread[why].fetch_add(1, Relaxed);
        self.constant_unread_bytes[why].fetch_add(u64::from(bytes), Relaxed);
    }

    /// Whether another list of frame `frame` built the table `key` already (then counted); marks it built in this
    /// one. A slot taken by another key forgets it, so the count can fall short, never exceed.
    pub(crate) fn built_elsewhere(&self, frame: u64, key: u64) -> bool {
        let h = mix(key);
        let tag = (h ^ frame.wrapping_mul(0x9E37_79B9_7F4A_7C15)) | 1;
        let slot = &self.seen[(h >> 20) as usize % SEEN];
        let again = slot.load(Relaxed) == tag;
        if again {
            self.elsewhere.fetch_add(1, Relaxed);
        } else {
            slot.store(tag, Relaxed);
        }
        again
    }

    /// The counts since the last call, set back to zero.
    pub(crate) fn take(&self) -> Snapshot {
        let mut s = Snapshot::default();
        for (to, from) in s.built.iter_mut().zip(&self.built) {
            *to = from.swap(0, Relaxed);
        }
        for (to, from) in s.found.iter_mut().zip(&self.found) {
            *to = from.swap(0, Relaxed);
        }
        for (to, from) in s.why.iter_mut().zip(&self.why) {
            *to = from.swap(0, Relaxed);
        }
        s.overflow = self.overflow.swap(0, Relaxed);
        s.cbv_in_place = self.cbv_in_place.swap(0, Relaxed);
        s.cbv_copied = self.cbv_copied.swap(0, Relaxed);
        s.submit_copies = self.submit_copies.swap(0, Relaxed);
        s.elsewhere = self.elsewhere.swap(0, Relaxed);
        for (to, from) in s.constant_unread.iter_mut().zip(&self.constant_unread) {
            *to = from.swap(0, Relaxed);
        }
        for (to, from) in s.constant_unread_bytes.iter_mut().zip(&self.constant_unread_bytes) {
            *to = from.swap(0, Relaxed);
        }
        s
    }
}

fn mix(mut x: u64) -> u64 {
    x ^= x >> 33;
    x = x.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    x ^= x >> 33;
    x = x.wrapping_mul(0xC4CE_B9FE_1A85_EC53);
    x ^ (x >> 33)
}

static COUNTERS: Counters = Counters::new();
static FRAME: AtomicU64 = AtomicU64::new(0);

pub(crate) fn built(n: u32, why: u8) {
    COUNTERS.built(n, why);
}
pub(crate) fn found(n: u32) {
    COUNTERS.found(n);
}
pub(crate) fn overflow() {
    COUNTERS.overflow();
}
pub(crate) fn cbv(in_place: bool) {
    COUNTERS.cbv(in_place);
}
pub(crate) fn submit_copy() {
    COUNTERS.submit_copy();
}
pub(crate) fn constant_unread(why: usize, bytes: u32) {
    if !on() {
        return;
    }
    COUNTERS.constant_unread(why, bytes);
}

/// Whether the copy at `src` still reads title memory at `address` rather than the piece's system
/// copy, which is none of the three cases. This says nothing about the memory itself: a read of
/// ordinary title memory is "from title memory" too, and is left to the caller's other tests.
pub(crate) fn from_title_memory(src: *const u8, address: u64) -> bool {
    std::ptr::eq(src, address as *const u8)
}

/// Marks the table `(a, n, h)` built in this frame; whether another list had built it.
pub(crate) fn built_elsewhere(key: (u64, u32, u64)) -> bool {
    let k = mix(key.0 ^ mix(u64::from(key.1) ^ mix(key.2)));
    COUNTERS.built_elsewhere(FRAME.load(Relaxed), k)
}

/// A frame was presented.
#[inline]
pub(crate) fn presented() {
    if on() {
        FRAME.fetch_add(1, Relaxed);
    }
}

/// The reasons a build has, as the log words them.
fn why_name(bits: usize) -> String {
    if bits == 0 {
        return "none".into();
    }
    let mut parts = Vec::new();
    for (bit, name) in [(1, "cbv"), (2, "half"), (4, "cast"), (8, "other")] {
        if bits & bit != 0 {
            parts.push(name);
        }
    }
    parts.join("+")
}

/// The log line for `s` over `frames` frames.
pub(crate) fn format(s: &Snapshot, frames: f64) -> String {
    let f = frames.max(1e-9);
    let hist = |h: &[u64; BUCKETS]| {
        NAMES.iter().zip(h).map(|(name, n)| format!("{name}:{:.0}", *n as f64 / f)).collect::<Vec<_>>().join(" ")
    };
    let why = s
        .why
        .iter()
        .enumerate()
        .filter(|(_, n)| **n != 0)
        .map(|(bits, n)| format!("{}:{:.0}", why_name(bits), *n as f64 / f))
        .collect::<Vec<_>>()
        .join(" ");
    let built: u64 = s.built.iter().sum();
    let found: u64 = s.found.iter().sum();
    format!(
        "fresh descriptor tables (LEONIDA_FRESH_TABLE_STATS=1) per frame: {:.0} built (by size {}), {:.0} found again in the list (by size {}); \
         built for: [{}]; {:.0} too big; constant buffers {:.0} in place, {:.0} copied; {:.0} constant copies at submission; \
         {:.0} built that another list of the frame had built; table constants read from title memory where the card's \
         bytes are the only ones: {} reads the GPU owns ({} MiB read), {} reads in a piece a program writes ({} MiB, \
         zeros), {} reads under flights' writes ({} MiB)",
        built as f64 / f,
        hist(&s.built),
        found as f64 / f,
        hist(&s.found),
        if why.is_empty() { "-".into() } else { why },
        s.overflow as f64 / f,
        s.cbv_in_place as f64 / f,
        s.cbv_copied as f64 / f,
        s.submit_copies as f64 / f,
        s.elsewhere as f64 / f,
        s.constant_unread[FROM_OWNED] as f64 / f,
        s.constant_unread_bytes[FROM_OWNED] as f64 / 1048576.0 / f,
        s.constant_unread[FROM_WRITTEN_PIECE] as f64 / f,
        s.constant_unread_bytes[FROM_WRITTEN_PIECE] as f64 / 1048576.0 / f,
        s.constant_unread[FROM_FLIGHTS] as f64 / f,
        s.constant_unread_bytes[FROM_FLIGHTS] as f64 / 1048576.0 / f,
    )
}

/// For the frame-rate line.
pub(crate) fn log(frames: f64) {
    if !on() {
        return;
    }
    let s = COUNTERS.take();
    if s == Snapshot::default() {
        return;
    }
    tracing::info!("{}", format(&s, frames));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_fall_in_their_buckets() {
        let at = [(1, 0), (2, 1), (4, 1), (5, 2), (16, 2), (17, 3), (64, 3), (65, 4), (500, 4)];
        for (n, b) in at {
            assert_eq!(bucket(n), b, "n = {n}");
        }
    }

    #[test]
    fn counts_add_up_and_reset() {
        let c = Counters::new();
        c.built(1, WHY_CBV);
        c.built(3, WHY_CBV);
        c.built(40, WHY_CBV | WHY_HALF);
        c.built(100, WHY_OTHER);
        c.found(3);
        c.overflow();
        c.cbv(true);
        c.cbv(false);
        c.cbv(false);
        c.submit_copy();
        c.constant_unread(FROM_OWNED, 100);
        c.constant_unread(FROM_WRITTEN_PIECE, 64);
        c.constant_unread(FROM_WRITTEN_PIECE, 64);
        let s = c.take();
        assert_eq!(s.built, [1, 1, 0, 1, 1]);
        assert_eq!(s.found, [0, 1, 0, 0, 0]);
        assert_eq!(s.why[1], 2);
        assert_eq!(s.why[3], 1);
        assert_eq!(s.why[8], 1);
        assert_eq!((s.overflow, s.cbv_in_place, s.cbv_copied, s.submit_copies), (1, 1, 2, 1));
        assert_eq!(s.constant_unread, [1, 2, 0]);
        assert_eq!(s.constant_unread_bytes, [100, 128, 0]);
        assert_eq!(c.take(), Snapshot::default());
    }

    #[test]
    fn another_list_of_the_frame_is_told() {
        let c = Counters::new();
        assert!(!c.built_elsewhere(7, 123));
        assert!(c.built_elsewhere(7, 123));
        // The next frame starts afresh.
        assert!(!c.built_elsewhere(8, 123));
        assert!(!c.built_elsewhere(8, 124));
        assert_eq!(c.take().elsewhere, 1);
    }

    #[test]
    fn the_line_names_the_reasons() {
        let c = Counters::new();
        c.built(2, WHY_CBV | WHY_CAST);
        let line = format(&c.take(), 2.0);
        assert!(line.contains("cbv+cast:0"), "{line}");
        assert!(line.contains("2-4:0"), "{line}");
        let c = Counters::new();
        for _ in 0..4 {
            c.built(2, WHY_CBV | WHY_CAST);
        }
        let line = format(&c.take(), 2.0);
        assert!(line.contains("cbv+cast:2"), "{line}");
        assert!(line.contains("2-4:2"), "{line}");
    }

    #[test]
    fn the_line_counts_the_constants_only_the_card_could_give() {
        let c = Counters::new();
        c.constant_unread(FROM_OWNED, 256);
        c.constant_unread(FROM_WRITTEN_PIECE, 128);
        c.constant_unread(FROM_WRITTEN_PIECE, 128);
        c.constant_unread(FROM_FLIGHTS, 64);
        let line = format(&c.take(), 1.0);
        assert!(line.contains("1 reads the GPU owns"), "{line}");
        assert!(line.contains("2 reads in a piece a program writes"), "{line}");
        assert!(line.contains("1 reads under flights' writes"), "{line}");
        // The byte totals are MiB and say so: 256 + 128 + 128 + 64 bytes over one frame is 0.0 MiB.
        assert!(line.contains("MiB"), "{line}");
    }

    /// The free count is the one the draw path calls, and it records nothing with the stats off: the
    /// guard that saves the two atomics per unread constant. (`on()` reads the switch once, so a run with
    /// it on cannot check this half; the counting half is `counts_add_up_and_reset` on a local `Counters`.)
    #[test]
    fn the_free_count_records_nothing_with_the_stats_off() {
        if on() {
            return;
        }
        constant_unread(FROM_OWNED, 64);
        constant_unread(FROM_FLIGHTS, 128);
        let s = COUNTERS.take();
        assert_eq!(s.constant_unread, [0; REASONS]);
        assert_eq!(s.constant_unread_bytes, [0; REASONS]);
    }

    #[test]
    fn a_read_served_from_the_system_copy_is_not_one_of_the_three() {
        let piece = [0u8; 256];
        let copy = [0u8; 256];
        let address = piece.as_ptr() as u64;
        assert!(from_title_memory(piece.as_ptr(), address), "a read of title memory is the caller's to classify");
        assert!(!from_title_memory(copy.as_ptr(), address), "the system copy is not");
    }
}
