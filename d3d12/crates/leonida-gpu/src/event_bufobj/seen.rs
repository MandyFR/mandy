//! Diagnostics: every buffer creation seen in the two heaps, with what
//! became of it (registered, or why not), and the asks that find no
//! registered object named by the creation they fall in (the miss count).
//!
//! The creations are kept from their creation to their release (the
//! release of the buffer's memory for memory the buffer owned, the
//! buffer's own release for borrowed memory); one that allocated memory
//! takes the place of every record over it. Records on borrowed memory may
//! lie over another's. In diagnostics builds each miss is counted by the
//! innermost creation holding its address (what became of it, borrowed or
//! not, its creation chain), or, inside none, by its 64 KiB page and the
//! ask's title return chain.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use super::rings::chain_words;
use super::{Heap, OUT_WORDS, Object, Out};
use crate::writers::{DEPTH, title_chain, title_chain_within};

/// What became of a creation.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Verdict {
    /// An object of the class, in this heap.
    Registered(Heap),
    /// Left out of the class.
    Out(Out),
    /// No class: a texture.
    Texture,
    /// No class: not decided (an empty buffer).
    Undecided,
}

impl Verdict {
    pub(crate) fn words(self, borrowed: bool) -> String {
        let what = match self {
            Verdict::Registered(Heap::WcHeap) => "registered (write-combined heap)",
            Verdict::Registered(Heap::Coherent) => "registered (coherent heap)",
            Verdict::Out(why) => OUT_WORDS[why as usize],
            Verdict::Texture => "no class (a texture)",
            Verdict::Undecided => "no class (not decided)",
        };
        if borrowed { format!("borrowed memory, {what}") } else { what.to_owned() }
    }
}

struct Creation {
    len: usize,
    borrowed: bool,
    verdict: Verdict,
    chain: [u64; DEPTH],
    /// The creator's bind flags and mem_flags, and whether it ran inside
    /// the title's ring fill (a ring member), as the creation hook read them
    /// (`crate::wcheap::creation_under_way`); `None`: not under way.
    flags: Option<(u16, u16, bool)>,
}

/// A creation seen in the two heaps, as the fault tables of
/// `crate::writers` name it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct Desc {
    pub(crate) start: usize,
    pub(crate) len: usize,
    pub(crate) borrowed: bool,
    pub(crate) verdict: Verdict,
    /// Bind flags, mem_flags, a ring member (`None`: not read).
    pub(crate) flags: Option<(u16, u16, bool)>,
    pub(crate) chain: [u64; DEPTH],
}

/// What names a group of creations: everything but the start and size.
#[allow(dead_code)] // Read by the write-fault tables of `crate::writers`.
pub(crate) type Kind = (bool, Verdict, Option<(u16, u16, bool)>, [u64; DEPTH]);

impl Desc {
    fn of(start: usize, c: &Creation) -> Desc {
        Desc { start, len: c.len, borrowed: c.borrowed, verdict: c.verdict, flags: c.flags, chain: c.chain }
    }

    #[allow(dead_code)] // Read by the write-fault tables of `crate::writers`.
    pub(crate) fn kind(&self) -> Kind {
        (self.borrowed, self.verdict, self.flags, self.chain)
    }

    /// Its bind, mem_flags with the GPU's kind and the readback mark (bit 2
    /// of the GPU's kind, `(mem_flags >> 3) & 3`), a ring member, what
    /// became of it, its creator.
    #[allow(dead_code)] // Read by the write-fault tables of `crate::writers`.
    pub(crate) fn kind_words(kind: &Kind) -> String {
        let (borrowed, verdict, flags, chain) = kind;
        let flags = match flags {
            Some((bind, mem_flags, ring)) => format!(
                "bind {bind:#x}, mem_flags {mem_flags:#x} (CPU's kind {}, GPU's kind {}{}){}",
                mem_flags & 3,
                (mem_flags >> 3) & 3,
                if (mem_flags >> 3) & 2 != 0 { ", the readback mark" } else { "" },
                if *ring { ", a ring member" } else { "" },
            ),
            None => "flags not read".to_owned(),
        };
        format!("{flags}, {}, created by {}", verdict.words(*borrowed), chain_words(chain))
    }

    /// As [`Desc::kind_words`], with its start and size first.
    #[allow(dead_code)] // Read by the write-fault tables of `crate::writers`.
    pub(crate) fn words(&self) -> String {
        format!("{} B at {:#x}, {}", self.len, self.start, Desc::kind_words(&self.kind()))
    }
}

/// By start and order of creation.
static CREATIONS: Mutex<BTreeMap<(usize, u64), Creation>> = Mutex::new(BTreeMap::new());
static SEQ: AtomicU64 = AtomicU64::new(0);

fn creations() -> std::sync::MutexGuard<'static, BTreeMap<(usize, u64), Creation>> {
    CREATIONS.lock().unwrap_or_else(|e| e.into_inner())
}

/// A creation of `[start, start + len)` in the two heaps returned true;
/// `object`: the object of the class it made (its chain is taken from it).
pub(crate) fn seen(start: usize, len: usize, borrowed: bool, verdict: Verdict, object: Option<&Object>) {
    if len == 0 {
        return;
    }
    let chain = object.map_or_else(title_chain, |o| o.chain);
    let flags = crate::wcheap::creation_under_way();
    let seq = SEQ.fetch_add(1, Relaxed);
    let end = start.saturating_add(len);
    let mut map = creations();
    if !borrowed {
        // Memory just allocated: what was recorded over it is gone.
        let gone: Vec<(usize, u64)> =
            map.range(..(end, 0)).rev().take(64).filter(|(k, c)| k.0 + c.len > start).map(|(k, _)| *k).collect();
        for k in gone {
            map.remove(&k);
        }
    }
    map.insert((start, seq), Creation { len, borrowed, verdict, chain, flags });
}

/// Records looked at back from an address (a creation starting before it
/// that holds it lies among them: records over one another are few).
const BACK: usize = 64;

/// The innermost creation holding `address` (the smallest), if any.
#[allow(dead_code)] // Read by the write-fault tables of `crate::writers`.
pub(crate) fn holding(address: usize) -> Option<Desc> {
    let map = creations();
    innermost(&map, address)
}

/// [`holding`] for the write-fault handler: if another thread holds the
/// table, this says none rather than waiting in the handler.
#[cfg(feature = "diagnostics")]
pub(crate) fn holding_at_fault(address: usize) -> Option<Desc> {
    let map = CREATIONS.try_lock().ok()?;
    innermost(&map, address)
}

fn innermost(map: &BTreeMap<(usize, u64), Creation>, address: usize) -> Option<Desc> {
    map.range(..=(address, u64::MAX))
        .rev()
        .take(BACK)
        .filter(|(k, c)| address < k.0 + c.len)
        .min_by_key(|(_, c)| c.len)
        .map(|(k, c)| Desc::of(k.0, c))
}

/// The creations sharing a byte with `[from, to)`, by start (at most
/// `most`; the count of all of them).
#[allow(dead_code)] // Read by the write-fault tables of `crate::writers`.
pub(crate) fn meeting(from: usize, to: usize, most: usize) -> (Vec<Desc>, usize) {
    meeting_in(&creations(), from, to, most)
}

fn meeting_in(
    map: &BTreeMap<(usize, u64), Creation>,
    from: usize,
    to: usize,
    most: usize,
) -> (Vec<Desc>, usize) {
    let mut v: Vec<Desc> = Vec::new();
    let mut n = 0;
    let mut before = 0;
    for (k, c) in map.range(..(to, 0)).rev() {
        if k.0 < from {
            before += 1;
            if before > BACK {
                break;
            }
            if k.0 + c.len <= from {
                continue;
            }
        }
        n += 1;
        if v.len() < most {
            v.push(Desc::of(k.0, c));
        }
    }
    v.reverse();
    (v, n)
}

/// [`meeting`] for the write-fault handler: if another thread holds the
/// table, none are named rather than waiting in the handler.
#[cfg(feature = "diagnostics")]
pub(crate) fn meeting_at_fault(from: usize, to: usize, most: usize) -> (Vec<Desc>, usize) {
    let Ok(map) = CREATIONS.try_lock() else { return (Vec::new(), 0) };
    meeting_in(&map, from, to, most)
}

/// Bytes of `[from, to)` by the innermost creation holding each (`None`:
/// in none), in address order. Only the 64 creations meeting it that
/// start highest are looked at: bytes of any others count as in none.
#[allow(dead_code)] // Read by the write-fault tables of `crate::writers`.
pub(crate) fn pieces(from: usize, to: usize) -> Vec<(usize, usize, Option<Desc>)> {
    let (meet, _) = meeting(from, to, 64);
    if meet.is_empty() {
        return vec![(from, to, None)];
    }
    let mut cuts: Vec<usize> = vec![from, to];
    for d in &meet {
        cuts.push(d.start.clamp(from, to));
        cuts.push((d.start + d.len).clamp(from, to));
    }
    cuts.sort_unstable();
    cuts.dedup();
    let mut out: Vec<(usize, usize, Option<Desc>)> = Vec::new();
    for w in cuts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let d = meet.iter().filter(|d| d.start <= a && b <= d.start + d.len).min_by_key(|d| d.len).copied();
        match out.last_mut() {
            Some(last) if last.1 == a && last.2 == d => last.1 = b,
            _ => out.push((a, b, d)),
        }
    }
    out
}

/// The buffer at `start` was released (`borrowed`: its memory was the
/// caller's): its records go.
pub(crate) fn gone(start: usize, borrowed: bool) {
    let mut map = creations();
    let gone: Vec<(usize, u64)> =
        map.range((start, 0)..=(start, u64::MAX)).filter(|(_, c)| c.borrowed == borrowed).map(|(k, _)| *k).collect();
    for k in gone {
        map.remove(&k);
    }
}

/// A miss inside a creation: (what became of it, borrowed, its chain).
type InKey = (Verdict, bool, [u64; DEPTH]);

#[derive(Default)]
struct InRow {
    asks: u64,
    /// Of them ending past the creation's end, and by how much at most.
    crossing: u64,
    over: usize,
    /// The last creation's start and bytes.
    start: usize,
    len: usize,
}

/// A miss inside no creation: (64 KiB page, the ask's title chain).
type PageKey = (usize, [u64; DEPTH]);

struct PageRow {
    asks: u64,
    min: usize,
    max: usize,
}

/// At most this many page rows; asks beyond them are counted only.
const PAGE_ROWS: usize = 4096;

static INSIDE: Mutex<Option<HashMap<InKey, InRow>>> = Mutex::new(None);
static OUTSIDE: Mutex<Option<HashMap<PageKey, PageRow>>> = Mutex::new(None);
/// Misses inside a creation, inside none, inside none past the page rows.
static NAMED: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// An ask for `[address, end)` in the two heaps found no registered
/// object (with the check on): counted by the creation it falls in.
pub(crate) fn missed(address: usize, end: usize) {
    let hit = {
        let map = creations();
        map.range(..=(address, u64::MAX))
            .rev()
            .take(64)
            .filter(|(k, c)| address < k.0 + c.len)
            .min_by_key(|(_, c)| c.len)
            .map(|(k, c)| (k.0, c.len, c.verdict, c.borrowed, c.chain))
    };
    match hit {
        Some((start, len, verdict, borrowed, chain)) => {
            NAMED[0].fetch_add(1, Relaxed);
            let mut rows = INSIDE.lock().unwrap_or_else(|e| e.into_inner());
            let row = rows.get_or_insert_with(HashMap::new).entry((verdict, borrowed, chain)).or_default();
            row.asks += 1;
            if end > start + len {
                row.crossing += 1;
                row.over = row.over.max(end - (start + len));
            }
            row.start = start;
            row.len = len;
        }
        None => {
            let chain = title_chain_within::<48>();
            let size = end - address;
            let mut rows = OUTSIDE.lock().unwrap_or_else(|e| e.into_inner());
            let rows = rows.get_or_insert_with(HashMap::new);
            let key = (address >> 16, chain);
            if let Some(row) = rows.get_mut(&key) {
                row.asks += 1;
                row.min = row.min.min(size);
                row.max = row.max.max(size);
                NAMED[1].fetch_add(1, Relaxed);
            } else if rows.len() < PAGE_ROWS {
                rows.insert(key, PageRow { asks: 1, min: size, max: size });
                NAMED[1].fetch_add(1, Relaxed);
            } else {
                NAMED[2].fetch_add(1, Relaxed);
            }
        }
    }
}

/// Rows printed per table.
const ROWS: usize = 12;

/// The report lines.
pub(crate) fn report() {
    let (now, by_verdict) = {
        let map = creations();
        let mut by: HashMap<(Verdict, bool), (u64, u64)> = HashMap::new();
        for c in map.values() {
            let e = by.entry((c.verdict, c.borrowed)).or_default();
            e.0 += 1;
            e.1 += c.len as u64;
        }
        (map.len(), by)
    };
    let mut kinds: Vec<((Verdict, bool), (u64, u64))> = by_verdict.into_iter().collect();
    kinds.sort_by_key(|k| std::cmp::Reverse(k.1.0));
    let kinds: Vec<String> = kinds
        .iter()
        .map(|((v, b), (n, bytes))| format!("{} {n} ({:.1} MB)", v.words(*b), *bytes as f64 / 1e6))
        .collect();
    tracing::debug!(
        "  buffer objects, creations seen in the two heaps and not released: {now}; by what became of them: {}",
        if kinds.is_empty() { "none".to_owned() } else { kinds.join(", ") },
    );
    let inside: Vec<String> = {
        let rows = INSIDE.lock().unwrap_or_else(|e| e.into_inner());
        let mut rows: Vec<(&InKey, &InRow)> = rows.iter().flatten().collect();
        rows.sort_by_key(|r| std::cmp::Reverse(r.1.asks));
        rows.iter()
            .take(ROWS)
            .map(|((verdict, borrowed, chain), r)| {
                format!(
                    "{} asks ({} ending past its end, by up to {} B): {}, {} B at {:#x}, created by {}",
                    r.asks,
                    r.crossing,
                    r.over,
                    verdict.words(*borrowed),
                    r.len,
                    r.start,
                    chain_words(chain)
                )
            })
            .collect()
    };
    let outside: Vec<String> = {
        let rows = OUTSIDE.lock().unwrap_or_else(|e| e.into_inner());
        let mut rows: Vec<(&PageKey, &PageRow)> = rows.iter().flatten().collect();
        rows.sort_by_key(|r| std::cmp::Reverse(r.1.asks));
        rows.iter()
            .take(ROWS)
            .map(|((page, chain), r)| {
                format!(
                    "page {:#x}: {} asks of {} to {} B, asked by {}",
                    page << 16,
                    r.asks,
                    r.min,
                    r.max,
                    chain_words(chain)
                )
            })
            .collect()
    };
    tracing::debug!(
        "  buffer objects, the misses named since the start: {} inside a creation seen \
         in the two heaps, {} inside none ({} more past {PAGE_ROWS} page rows, not named); by the creation they fall \
         in, the {ROWS} most: {}",
        NAMED[0].load(Relaxed),
        NAMED[1].load(Relaxed),
        NAMED[2].load(Relaxed),
        if inside.is_empty() { "none".to_owned() } else { inside.join("; ") },
    );
    tracing::debug!(
        "  buffer objects, the misses inside no creation since the start by 64 KiB page and the ask's title chain, the \
         {ROWS} most: {}",
        if outside.is_empty() { "none".to_owned() } else { outside.join("; ") },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Addresses no other test uses.
    const BASE: usize = 0x6300_0000_0000;

    fn count_meeting(from: usize, to: usize) -> usize {
        meeting(from, to, 0).1
    }

    #[test]
    fn a_creation_on_allocated_memory_takes_the_place_of_the_records_over_it() {
        let at = BASE;
        seen(at, 0x1000, true, Verdict::Out(Out::Over), None);
        assert_eq!(count_meeting(at, at + 0x2000), 1);
        // Memory just allocated over half of it: the record on borrowed memory there is gone.
        seen(at + 0x800, 0x1000, false, Verdict::Registered(Heap::WcHeap), None);
        assert_eq!(count_meeting(at, at + 0x2000), 1);
        let d = holding(at + 0x900).expect("the allocation holds it");
        assert_eq!((d.start, d.len, d.borrowed, d.verdict), (at + 0x800, 0x1000, false, Verdict::Registered(Heap::WcHeap)));
        assert!(holding(at + 0x7ff).is_none());
        assert!(holding(at + 0x1800).is_none());
        // A record on borrowed memory lies over another's, and is the innermost there.
        seen(at + 0x900, 0x100, true, Verdict::Out(Out::Over), None);
        assert_eq!(count_meeting(at, at + 0x2000), 2);
        assert_eq!(holding(at + 0x950).map(|d| d.len), Some(0x100));
        assert_eq!(holding(at + 0xa00).map(|d| d.len), Some(0x1000));
        // An empty creation is not kept.
        seen(at + 0x1900, 0, false, Verdict::Undecided, None);
        assert_eq!(count_meeting(at + 0x1900, at + 0x1901), 0);
        // A release takes the records at its start that are borrowed or not as it says.
        gone(at + 0x800, true);
        assert_eq!(count_meeting(at, at + 0x2000), 2);
        gone(at + 0x900, true);
        assert_eq!(count_meeting(at, at + 0x2000), 1);
        gone(at + 0x800, false);
        assert_eq!(count_meeting(at, at + 0x2000), 0);
    }

    #[test]
    fn the_creations_meeting_a_range_are_given_by_start_and_counted() {
        let at = BASE + 0x10_0000;
        for i in 0..4 {
            seen(at + i * 0x1000, 0x1000, false, Verdict::Registered(Heap::Coherent), None);
        }
        let (some, all) = meeting(at + 0xfff, at + 0x3001, 2);
        assert_eq!(all, 4);
        assert_eq!(some.iter().map(|d| d.start).collect::<Vec<_>>(), vec![at + 0x2000, at + 0x3000]);
        assert_eq!(meeting(at + 0x1000, at + 0x2000, 8).1, 1, "ends are exclusive");
        for i in 0..4 {
            gone(at + i * 0x1000, false);
        }
    }

    #[test]
    fn pieces_name_each_byte_by_the_innermost_creation() {
        let at = BASE + 0x20_0000;
        seen(at, 0x1000, false, Verdict::Registered(Heap::WcHeap), None);
        seen(at + 0x400, 0x100, true, Verdict::Out(Out::Over), None);
        let p: Vec<(usize, usize, Option<usize>)> =
            pieces(at - 0x100, at + 0x1100).into_iter().map(|(a, b, d)| (a, b, d.map(|d| d.len))).collect();
        assert_eq!(
            p,
            vec![
                (at - 0x100, at, None),
                (at, at + 0x400, Some(0x1000)),
                (at + 0x400, at + 0x500, Some(0x100)),
                (at + 0x500, at + 0x1000, Some(0x1000)),
                (at + 0x1000, at + 0x1100, None),
            ]
        );
        assert_eq!(pieces(at + 0x2000, at + 0x3000), vec![(at + 0x2000, at + 0x3000, None)]);
        gone(at + 0x400, true);
        gone(at, false);
    }

    #[cfg(feature = "diagnostics")]
    #[test]
    fn the_fault_lookups_do_not_wait_for_a_held_table() {
        // Held here, the table would deadlock a blocking lookup. Both
        // fault forms must return at once with nothing.
        let held = creations();
        assert!(holding_at_fault(BASE).is_none());
        assert_eq!(meeting_at_fault(BASE, BASE + 16, 0), (Vec::new(), 0));
        drop(held);
    }

    #[test]
    fn a_creation_with_an_object_takes_the_objects_chain() {
        let at = BASE + 0x30_0000;
        let object = Object {
            start: at,
            len: 0x100,
            bind: 0x8,
            mem_flags: 0x4,
            heap: Heap::WcHeap,
            left: Default::default(),
            open: Default::default(),
            borrowed: false,
            chain: [1, 2, 3, 4, 5, 6],
        };
        seen(at, 0x100, false, Verdict::Registered(Heap::WcHeap), Some(&object));
        assert_eq!(holding(at).map(|d| d.chain), Some([1, 2, 3, 4, 5, 6]));
        gone(at, false);
    }

    #[test]
    fn a_miss_is_counted_by_the_creation_it_falls_in_or_else_by_its_page() {
        let at = BASE + 0x40_0000;
        // A verdict no other test gives, so that its row is this test's.
        let verdict = Verdict::Out(Out::Elsewhere);
        seen(at, 0x1000, true, verdict, None);
        let named = |i: usize| NAMED[i].load(Relaxed);
        let (inside, outside) = (named(0), named(1));
        missed(at + 0xff0, at + 0x1010);
        missed(at + 0x10, at + 0x20);
        assert!(named(0) >= inside + 2);
        {
            let rows = INSIDE.lock().unwrap();
            let row = rows.as_ref().and_then(|r| r.iter().find(|(k, _)| k.0 == verdict && k.1).map(|(_, r)| r));
            let row = row.expect("the creation's row");
            assert_eq!((row.asks, row.crossing, row.over, row.start, row.len), (2, 1, 0x10, at, 0x1000));
        }
        // Inside no creation: by its 64 KiB page.
        missed(at + 0x5_0010, at + 0x5_0020);
        missed(at + 0x5_0100, at + 0x5_0180);
        assert!(named(1) >= outside + 2);
        let rows = OUTSIDE.lock().unwrap();
        let row = rows.as_ref().and_then(|r| r.iter().find(|(k, _)| k.0 == (at + 0x5_0000) >> 16).map(|(_, r)| r));
        let row = row.expect("the page's row");
        assert_eq!((row.asks, row.min, row.max), (2, 0x10, 0x80));
        drop(rows);
        gone(at, true);
    }

    #[test]
    fn a_creation_is_said_with_its_flags_what_became_of_it_and_its_creator() {
        assert_eq!(Verdict::Registered(Heap::Coherent).words(false), "registered (coherent heap)");
        assert_eq!(
            Verdict::Out(Out::ReadbackObject).words(true),
            "borrowed memory, a readback object (the GPU's, copied back behind its writers)"
        );
        let d = Desc {
            start: 0x1000,
            len: 64,
            borrowed: false,
            verdict: Verdict::Texture,
            flags: Some((0x108, 0x4 | (2 << 3), true)),
            chain: [0; DEPTH],
        };
        assert_eq!(
            d.words(),
            "64 B at 0x1000, bind 0x108, mem_flags 0x14 (CPU's kind 0, GPU's kind 2, the readback mark), a ring \
             member, no class (a texture), created by (no frame outside the layer)"
        );
        assert_eq!(Desc::kind_words(&d.kind()), d.words().trim_start_matches("64 B at 0x1000, "));
        let unread = Desc { flags: None, verdict: Verdict::Undecided, ..d };
        assert_eq!(unread.words(), "64 B at 0x1000, flags not read, no class (not decided), created by (no frame outside the layer)");
    }

    #[test]
    fn the_miss_count_names_its_misses_here() {
        let at = BASE + 0x50_0000;
        // A verdict no other test gives, so that its row is this test's.
        let verdict = Verdict::Undecided;
        seen(at, 0x100, true, verdict, None);
        crate::event_bufobj::missed(at + 0x10, 0x10, std::panic::Location::caller(), crate::event_bufobj::Miss::Unknown);
        let rows = INSIDE.lock().unwrap();
        let row = rows.as_ref().and_then(|r| r.iter().find(|(k, _)| k.0 == verdict && k.1).map(|(_, r)| (r.asks, r.start)));
        assert_eq!(row, Some((1, at)));
        drop(rows);
        gone(at, true);
    }

    #[test]
    fn the_report_says_the_creations_and_the_misses_named_by_them() {
        let at = BASE + 0x60_0000;
        // A verdict and a size no other test gives, so that its rows are this test's.
        let verdict = Verdict::Out(Out::Api);
        seen(at, 0x123, false, verdict, None);
        for _ in 0..3 {
            missed(at + 0x100, at + 0x140);
        }
        let log = crate::event_bufobj::captured(report);
        assert!(log.contains("buffer objects, creations seen in the two heaps and not released: "), "{log}");
        assert!(log.contains("an API resource made for it "), "{log}");
        assert!(
            log.contains(&format!(
                "3 asks (3 ending past its end, by up to 29 B): an API resource made for it, 291 B at {at:#x}, created by "
            )),
            "{log}"
        );
        assert!(log.contains("the misses inside no creation since the start by 64 KiB page"), "{log}");
        gone(at, false);
    }
}
