
//! Final ranges of title memory: bytes the title said, through one of its own calls, it will not write again
//! until a later call of its own says otherwise (`LEONIDA_STREAMED_FINALS=1`, off by default).
//!
//! One class only, the streamed chunks ([`crate::streamed`]); a write-combined heap class, frame counts and
//! diagnostics-only reader classes are not here.
//!
//! A final range has a generation no other range has had. A new placement over a final range replaces it; a release
//! of the title's ends it; and so does a write of our own into the range ([`written`]: a file or storage read, a title
//! copy the submission runs, what shaders wrote put back). A host copy of title memory ([`crate::shadow::Shadow`])
//! takes the bytes of a final range through its usual refresh once per generation, notes that it holds them
//! ([`Held`]) and from then on neither asks the write watch about them nor looks at them again ([`plan`],
//! [`all_held`]). Outside final ranges, and for a range that stopped being final, everything is as before.
//!
//! With the switch off nothing makes a range final (the title's functions are not hooked), so [`touches`] is false
//! at the cost of two relaxed loads and no lock.
//!
//! `LEONIDA_STREAMED_FINALS_CHECK=1` checks the title's statement: a checksum of each final range's bytes is taken
//! when a copy first holds it and again, at most once a second per range, when a copy passes over it; a difference
//! is counted and said once per range.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, RwLock};

/// `LEONIDA_STREAMED_FINALS=1`: the title's pager events make its streamed chunks final ranges.
pub const STREAMED_FINALS_ENV: &str = "LEONIDA_STREAMED_FINALS";
/// `LEONIDA_STREAMED_FINALS_CHECK=1`: the title's statement is checked.
pub const CHECK_ENV: &str = "LEONIDA_STREAMED_FINALS_CHECK";

/// Whether the switch is on (read once): with `LEONIDA_STREAMED_FINALS=1` or event memory, unless the bisection cut
/// says otherwise ([`cut`]).
pub(crate) fn asked() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| asked_with(crate::switch::on(STREAMED_FINALS_ENV), crate::event_memory::on(), cut()))
}

/// Bisection only (`LEONIDA_EVM_CUT=finals`, diagnostics builds, `crate::event_memory::cut`): no range is made final,
/// whatever asks for it (the streamed chunks' placements, the buffer objects' unlocks), so host copies ask the write
/// watch about those bytes as they do without final ranges. The events that make ranges are still heard (their hooks
/// serve the pieces and the video planes too); only the making is left out ([`make_chunk`]).
fn cut() -> bool {
    crate::event_memory::cut("finals")
}

/// [`asked`] of the switch, event memory and the bisection cut.
fn asked_with(switch: bool, event_memory: bool, cut: bool) -> bool {
    !cut && (switch || event_memory)
}

/// A final range: title addresses `[start, end)` (for a streamed chunk, the address the GPU is given).
pub(crate) struct Final {
    pub(crate) start: usize,
    pub(crate) end: usize,
    /// No other range has had it.
    pub(crate) generation: u64,
    /// The chunk the title placed, before it was cut to whole pages ([`crate::streamed::placed`]): its bytes and
    /// the offset of its first byte in its page (`crate::watch::PAGE`). Said by the check, without an address.
    chunk: (usize, usize),
    check: Check,
}

/// What the check keeps of a range (untouched with the check off).
#[derive(Default)]
struct Check {
    /// Taken when a copy first holds the range: `None` not yet, `Some(None)` its bytes could not be read.
    sum: Mutex<Option<Option<u64>>>,
    /// When it was last checksummed again, in milliseconds since the first use (0: never).
    again_ms: AtomicU64,
    said: AtomicBool,
}

/// Final ranges by start; they never overlap.
static FINALS: RwLock<BTreeMap<usize, Arc<Final>>> = RwLock::new(BTreeMap::new());
/// The lowest start and highest end any final range had (never narrowed): most ranges asked about lie outside,
/// and are answered without a lock.
static SPAN: [AtomicUsize; 2] = [AtomicUsize::new(usize::MAX), AtomicUsize::new(0)];
static GENERATION: AtomicU64 = AtomicU64::new(1);

fn finals() -> std::sync::RwLockReadGuard<'static, BTreeMap<usize, Arc<Final>>> {
    FINALS.read().unwrap_or_else(|e| e.into_inner())
}

fn finals_mut() -> std::sync::RwLockWriteGuard<'static, BTreeMap<usize, Arc<Final>>> {
    FINALS.write().unwrap_or_else(|e| e.into_inner())
}

/// Counts for the commit breakdown and the journal: ranges made, ended by a write of ours, ended by the title's
/// release; ranges final now and their bytes; bytes of refresh asks passed over (a sum over refreshes: the same held
/// bytes count again at each refresh that passes them, work saved and not memory); bytes a copy took once; bytes of
/// host copies let go early because they lay in final ranges; ranges whose bytes changed (the check).
static COUNTS: [AtomicU64; 12] = [const { AtomicU64::new(0) }; 12];
const MADE: usize = 0;
const ENDED_BY_US: usize = 1;
const ENDED_BY_TITLE: usize = 2;
const NOW: usize = 3;
const NOW_BYTES: usize = 4;
const SKIPPED_BYTES: usize = 5;
const TAKEN_BYTES: usize = 6;
const LET_GO_BYTES: usize = 7;
const CHANGED: usize = 8;
/// Refreshes passed over without asking the write watch (one per refresh, whatever its bytes).
const ASKS_AVOIDED: usize = 9;
/// Placed chunks with no whole page in them, left to the write watch and the guards as before (sub-page).
const SUBPAGE_CHUNKS: usize = 10;
/// Bytes of placed chunks left to the guards: those chunks whole, and the edges of the others.
const SUBPAGE_BYTES: usize = 11;

/// A placed chunk's bytes outside the whole pages made final (`whole`: the chunk had none) are left to the guards.
pub(crate) fn left_to_guards(bytes: usize, whole: bool) {
    if whole {
        COUNTS[SUBPAGE_CHUNKS].fetch_add(1, Relaxed);
    }
    COUNTS[SUBPAGE_BYTES].fetch_add(bytes as u64, Relaxed);
}
/// Per frame: the frame the count below is for, its count so far, the count of the frame before, and the frame
/// of the first avoided ask (plus one; 0 none yet). Racy by a few asks at a frame's edge, which is fine for a count.
static FRAME_ASKS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// A refresh was passed over without asking the write watch.
fn ask_avoided() {
    COUNTS[ASKS_AVOIDED].fetch_add(1, Relaxed);
    let frame = crate::frame::current();
    let _ = FRAME_ASKS[3].compare_exchange(0, frame + 1, Relaxed, Relaxed);
    let seen = FRAME_ASKS[0].load(Relaxed);
    if seen != frame && FRAME_ASKS[0].compare_exchange(seen, frame, Relaxed, Relaxed).is_ok() {
        // The frame moved on: what was counted is the last frame's. (A frame with no ask leaves 0 only if the
        // next one is the very next; older counts stand until a frame with asks comes.)
        FRAME_ASKS[2].store(FRAME_ASKS[1].swap(0, Relaxed), Relaxed);
    }
    FRAME_ASKS[1].fetch_add(1, Relaxed);
}
/// Bytes the copies hold at their ranges' current generation (a range counts once per copy), and entries of
/// [`Held`] alive.
static HELD: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// A rough size of one registry or held entry (the node of the tree and the entry's own bytes): what the
/// switch costs in memory is counted with it (`LEONIDA_COMMIT_BREAKDOWN`).
const ENTRY_BYTES: u64 = 160;

/// Whether `[from, to)` may share a byte with a final range. No lock.
#[inline]
pub(crate) fn touches(from: usize, to: usize) -> bool {
    from < to && from < SPAN[1].load(Relaxed) && to > SPAN[0].load(Relaxed)
}

/// The final ranges sharing a byte with `[from, to)`, in address order.
fn overlapping(map: &BTreeMap<usize, Arc<Final>>, from: usize, to: usize) -> Vec<Arc<Final>> {
    // Ranges do not overlap, so their ends rise with their starts.
    let mut v: Vec<Arc<Final>> = map
        .range(..to)
        .rev()
        .take_while(|(_, f)| f.end > from)
        .map(|(_, f)| f.clone())
        .collect();
    v.reverse();
    v
}

/// The classes of final ranges. Here every final range is a streamed resource's physical chunk
/// (`crate::streamed`): the write-combined heap's buffers are not final ranges ([`docs/event-memory-gaps.md`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Class {
    /// A streamed resource's physical chunk.
    Streamed = 0,
    /// A buffer of the write-combined heap (none are kept here).
    #[allow(dead_code)]
    WcHeap = 1,
}

/// Whether the byte at `at` lies in a final range of `class`.
pub(crate) fn in_class(class: Class, at: usize) -> bool {
    class == Class::Streamed && touches(at, at + 1) && !overlapping(&finals(), at, at + 1).is_empty()
}

/// Why final ranges stopped being final.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ended {
    /// The title released the chunk (`xmem_stream_free_single_chunk_q`) or the map holding it
    /// (`xmem_resource_map_release_q`).
    Released,
    /// A write of ours: a file or storage read, a title copy, what shaders wrote put back.
    Written,
    /// The title opened a write lock over it (`crate::bufobj`, counted there).
    Opened,
}

/// Takes the final ranges sharing a byte with `[from, to)` out of the registry and counts them under `why`.
fn end_in(map: &mut BTreeMap<usize, Arc<Final>>, from: usize, to: usize, why: Option<Ended>) {
    let gone = overlapping(map, from, to);
    for f in &gone {
        map.remove(&f.start);
        COUNTS[NOW].fetch_sub(1, Relaxed);
        COUNTS[NOW_BYTES].fetch_sub((f.end - f.start) as u64, Relaxed);
        match why {
            Some(Ended::Released) => COUNTS[ENDED_BY_TITLE].fetch_add(1, Relaxed),
            Some(Ended::Written) => COUNTS[ENDED_BY_US].fetch_add(1, Relaxed),
            Some(Ended::Opened) | None => 0,
        };
    }
}

/// Ends the final ranges sharing a byte with `[from, to)`, counted under `why`; the write lock only if there
/// are any.
pub(crate) fn end(from: usize, to: usize, why: Ended) {
    if !touches(from, to) {
        return;
    }
    if overlapping(&finals(), from, to).is_empty() {
        return;
    }
    end_in(&mut finals_mut(), from, to, Some(why));
}

/// `[start, end)` is final from now on, with a new generation, in place of any final range it overlaps. `_origin`
/// is the address the title's calls name the range by (not kept: the check says no address). Returns the generation.
#[cfg(test)]
pub(crate) fn make(start: usize, end: usize, _origin: usize) -> u64 {
    make_chunk(start, end, (end - start, start % crate::watch::PAGE))
}

/// `make` of the whole pages of a placed chunk: `chunk` is the chunk's bytes and its first byte's offset in its
/// page, for the check to say.
pub(crate) fn make_chunk(start: usize, end: usize, chunk: (usize, usize)) -> u64 {
    make_chunk_unless(cut(), start, end, chunk)
}

/// [`make_chunk`], or with `cut` ([`cut`]) nothing made: 0, a generation no range has (the first refusal is said).
fn make_chunk_unless(cut: bool, start: usize, end: usize, chunk: (usize, usize)) -> u64 {
    if cut {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| tracing::info!("final ranges: none is made (LEONIDA_EVM_CUT=finals, bisection cut)"));
        return 0;
    }
    let generation = GENERATION.fetch_add(1, Relaxed);
    let mut map = finals_mut();
    // A placement over a final range replaces it (the tiny slab handing a range to another resource).
    end_in(&mut map, start, end, None);
    map.insert(
        start,
        Arc::new(Final {
            start,
            end,
            generation,
            chunk,
            check: Check::default(),
        }),
    );
    let first = COUNTS[MADE].fetch_add(1, Relaxed) == 0;
    COUNTS[NOW].fetch_add(1, Relaxed);
    COUNTS[NOW_BYTES].fetch_add((end - start) as u64, Relaxed);
    SPAN[0].fetch_min(start, Relaxed);
    SPAN[1].fetch_max(end, Relaxed);
    drop(map);
    if first && let Some(line) = line() {
        tracing::info!("{line}");
    }
    generation
}

/// A placement over `[from, to)`: the final ranges sharing a byte with it end, counted as neither a release nor a
/// write of ours (as [`make_chunk`] does for the range it makes); the write lock only if there are any.
pub(crate) fn replaced(from: usize, to: usize) {
    if !touches(from, to) || overlapping(&finals(), from, to).is_empty() {
        return;
    }
    end_in(&mut finals_mut(), from, to, None);
}

/// A write of ours into title memory `[at, at + len)` is about to be made (`crate::watch::writing` and
/// `kernel_writing`, which every write of the runtime into title memory goes through; what shaders wrote put
/// back is declared before, `Shadow::gpu_writes`). What is final there stops being so: the write watch and the
/// guards see the write, as everywhere else. Addresses in the pager's window A are found at their window-B
/// address too (`crate::streamed::alias`).
pub(crate) fn written(at: usize, len: usize) {
    if len == 0 {
        return;
    }
    // Each address is looked up on its own ([`end`] answers without a lock outside the span). The registry's span
    // is in window B: a write into window A lies outside it, and a test of `at` alone before the alias was taken
    // left the chunk final while we wrote it (`LEONIDA_STREAMED_FINALS_CHECK` counted those writes as the title's).
    let to = at.saturating_add(len);
    end(at, to, Ended::Written);
    if let Some(bound) = crate::streamed::alias(at) {
        end(bound, bound.saturating_add(len), Ended::Written);
    }
}

/// Whether `[from, to)` lies wholly inside final ranges that touch each other or one range.
pub(crate) fn covers(from: usize, to: usize) -> bool {
    if !touches(from, to) {
        return false;
    }
    let over = overlapping(&finals(), from, to);
    let mut at = from;
    for f in &over {
        if f.start > at {
            return false;
        }
        at = at.max(f.end);
        if at >= to {
            return true;
        }
    }
    false
}

/// What a host copy holds of final ranges: per range (by start), its generation and the parts of it the copy took
/// at that generation, in order and apart.
#[derive(Default)]
pub(crate) struct Held(Mutex<BTreeMap<usize, (u64, Vec<(usize, usize)>)>>);

fn bytes_of(parts: &[(usize, usize)]) -> u64 {
    parts.iter().map(|&(a, b)| (b - a) as u64).sum()
}

impl Held {
    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<usize, (u64, Vec<(usize, usize)>)>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `[a, b)` of `f` is in the copy now, at `f`'s generation.
    pub(crate) fn mark(&self, f: &Final, a: usize, b: usize) {
        let mut held = self.lock();
        let fresh = !held.contains_key(&f.start);
        let entry = held
            .entry(f.start)
            .or_insert_with(|| (f.generation, Vec::new()));
        if fresh {
            HELD[1].fetch_add(1, Relaxed);
        }
        if entry.0 != f.generation {
            // Another generation took the entry meanwhile: what was copied here is not its bytes, and a copy
            // that passed over an older generation's range holds nothing of this one.
            if entry.0 < f.generation {
                HELD[0].fetch_sub(bytes_of(&entry.1), Relaxed);
                *entry = (f.generation, Vec::new());
            } else {
                return;
            }
        }
        let before = bytes_of(&entry.1);
        let parts = &mut entry.1;
        parts.push((a, b));
        parts.sort_unstable();
        let mut joined: Vec<(usize, usize)> = Vec::with_capacity(parts.len());
        for &(x, y) in parts.iter() {
            match joined.last_mut() {
                Some(last) if x <= last.1 => last.1 = last.1.max(y),
                _ => joined.push((x, y)),
            }
        }
        *parts = joined;
        let after = bytes_of(parts);
        HELD[0].fetch_add(after - before, Relaxed);
        COUNTS[TAKEN_BYTES].fetch_add(after - before, Relaxed);
        drop(held);
        check_taken(f);
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let held = self.0.get_mut().unwrap_or_else(|e| e.into_inner());
        HELD[0].fetch_sub(
            held.values().map(|(_, parts)| bytes_of(parts)).sum(),
            Relaxed,
        );
        HELD[1].fetch_sub(held.len() as u64, Relaxed);
    }
}

/// `[a, b)` without `parts` (in order, apart).
fn missing(parts: &[(usize, usize)], a: usize, b: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut at = a;
    for &(x, y) in parts {
        if y <= at {
            continue;
        }
        if x >= b {
            break;
        }
        if x > at {
            out.push((at, x));
        }
        at = at.max(y);
        if at >= b {
            break;
        }
    }
    if at < b {
        out.push((at, b));
    }
    out
}

/// What a refresh of `[from, to)` does with final ranges ([`plan`]).
pub(crate) struct Plan {
    /// Parts outside final ranges: refreshed as before, in order.
    pub(crate) plain: Vec<(usize, usize)>,
    /// Parts of final ranges the copy does not hold at their generation: refreshed as before and then marked
    /// ([`Held::mark`]).
    pub(crate) take: Vec<(usize, usize, Arc<Final>)>,
}

/// Splits `[from, to)` for a host copy that holds `held`: the parts it already holds of final ranges are left
/// alone (nothing is asked of the write watch about them), the parts it does not hold and the parts outside final
/// ranges come back for the refresh to do as before. `None` if no final range meets `[from, to)`.
pub(crate) fn plan(held: &Held, from: usize, to: usize) -> Option<Plan> {
    if !touches(from, to) {
        return None;
    }
    let over = overlapping(&finals(), from, to);
    if over.is_empty() {
        return None;
    }
    let mut plan = Plan {
        plain: Vec::new(),
        take: Vec::new(),
    };
    let mut skipped = 0u64;
    let mut passed: Vec<&Arc<Final>> = Vec::new();
    {
        let mut h = held.lock();
        // Entries of ranges no longer final, inside what is asked: gone.
        let gone: Vec<usize> = h
            .iter()
            .filter(|&(&start, (generation, _))| {
                from <= start
                    && start < to
                    && !over
                        .iter()
                        .any(|f| f.start == start && f.generation == *generation)
            })
            .map(|(&start, _)| start)
            .collect();
        for start in gone {
            if let Some((_, parts)) = h.remove(&start) {
                HELD[0].fetch_sub(bytes_of(&parts), Relaxed);
                HELD[1].fetch_sub(1, Relaxed);
            }
        }
        let mut at = from;
        for f in &over {
            let (a, b) = (f.start.max(from), f.end.min(to));
            if at < a {
                plan.plain.push((at, a));
            }
            let wanted = match h.get(&f.start) {
                Some((generation, parts)) if *generation == f.generation => missing(parts, a, b),
                _ => vec![(a, b)],
            };
            let taking: usize = wanted.iter().map(|r| r.1 - r.0).sum();
            if taking < b - a {
                skipped += (b - a - taking) as u64;
                passed.push(f);
            }
            plan.take
                .extend(wanted.into_iter().map(|(x, y)| (x, y, f.clone())));
            at = b;
        }
        if at < to {
            plan.plain.push((at, to));
        }
    }
    if skipped != 0 {
        COUNTS[SKIPPED_BYTES].fetch_add(skipped, Relaxed);
        ask_avoided();
    }
    for f in passed {
        check_passed(f);
    }
    Some(plan)
}

/// Whether the copy holding `held` holds all of `[from, to)` at the current generations of the final ranges
/// that cover it: a refresh of it would do nothing and ask nothing.
pub(crate) fn all_held(held: &Held, from: usize, to: usize) -> bool {
    if !touches(from, to) {
        return false;
    }
    let over = overlapping(&finals(), from, to);
    let h = held.lock();
    let mut at = from;
    for f in &over {
        let (a, b) = (f.start.max(from), f.end.min(to));
        if a > at {
            return false;
        }
        match h.get(&f.start) {
            Some((generation, parts))
                if *generation == f.generation && missing(parts, a, b).is_empty() => {}
            _ => return false,
        }
        at = at.max(b);
    }
    let all = at >= to;
    drop(h);
    if all {
        COUNTS[SKIPPED_BYTES].fetch_add((to - from) as u64, Relaxed);
        ask_avoided();
        for f in &over {
            check_passed(f);
        }
    }
    all
}

/// A host copy of title memory `bytes` long was let go earlier than it would have been because it lay in final
/// ranges (`crate::shadow::let_go_idle`).
pub(crate) fn let_go(bytes: u64) {
    COUNTS[LET_GO_BYTES].fetch_add(bytes, Relaxed);
}

/// The counts for the commit breakdown (`crate::commit_breakdown`): final ranges now and their bytes, bytes of
/// refresh asks passed over, bytes copies took once, bytes of host copies let go early, ranges that changed
/// while final (the check), bytes the copies hold, and the registry's and the copies' notes' own memory
/// (an estimate).
pub(crate) struct Stats {
    pub(crate) ranges: u64,
    pub(crate) range_bytes: u64,
    pub(crate) skipped: u64,
    pub(crate) taken: u64,
    pub(crate) let_go: u64,
    pub(crate) changed: u64,
    /// Refreshes passed over without asking the write watch, since the start.
    pub(crate) asks_avoided: u64,
    pub(crate) held: u64,
    pub(crate) own_bytes: u64,
}

pub(crate) fn stats() -> Stats {
    let ranges = COUNTS[NOW].load(Relaxed);
    Stats {
        ranges,
        range_bytes: COUNTS[NOW_BYTES].load(Relaxed),
        skipped: COUNTS[SKIPPED_BYTES].load(Relaxed),
        taken: COUNTS[TAKEN_BYTES].load(Relaxed),
        let_go: COUNTS[LET_GO_BYTES].load(Relaxed),
        changed: COUNTS[CHANGED].load(Relaxed),
        asks_avoided: COUNTS[ASKS_AVOIDED].load(Relaxed),
        held: HELD[0].load(Relaxed),
        own_bytes: (ranges + HELD[1].load(Relaxed)) * ENTRY_BYTES,
    }
}

/// Asks avoided a frame on average, from the frame of the first one.
fn per_frame(total: u64) -> f64 {
    let first = FRAME_ASKS[3].load(Relaxed).saturating_sub(1);
    let frames = crate::frame::current().saturating_sub(first).max(1);
    total as f64 / frames as f64
}

/// The journal's line about the ranges (every 10 s with `LEONIDA_COMMIT_BREAKDOWN`, and at the first range).
pub(crate) fn line() -> Option<String> {
    if COUNTS[MADE].load(Relaxed) == 0 {
        return None;
    }
    let s = stats();
    const MB: f64 = 1_048_576.0;
    Some(format!(
        "streamed final ranges: {} now ({:.1} MB), {} made, {} ended by the title's releases, {} by writes of ours; \
         {} chunks and {:.1} MB left to the guards (sub-page); \
         copies took {:.1} MB once, {:.1} MB held now, {:.1} MB of host copies let go early; \
         refreshes passed over {:.1} GB of held bytes in all ({:.1} MB a frame on average; the same bytes count at each \
         refresh); {} write-watch asks avoided since the start, {} in the last whole frame and {:.0} a frame on average; \
         {} ranges whose bytes changed while final (the check, expected 0)",
        s.ranges,
        s.range_bytes as f64 / MB,
        COUNTS[MADE].load(Relaxed),
        COUNTS[ENDED_BY_TITLE].load(Relaxed),
        COUNTS[ENDED_BY_US].load(Relaxed),
        COUNTS[SUBPAGE_CHUNKS].load(Relaxed),
        COUNTS[SUBPAGE_BYTES].load(Relaxed) as f64 / MB,
        s.taken as f64 / MB,
        s.held as f64 / MB,
        s.let_go as f64 / MB,
        s.skipped as f64 / (MB * 1024.0),
        per_frame(s.skipped) / MB,
        s.asks_avoided,
        FRAME_ASKS[2].load(Relaxed),
        per_frame(s.asks_avoided),
        s.changed,
    ))
}

fn check_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::switch::on(CHECK_ENV);
        if on {
            tracing::info!(
                "{CHECK_ENV}: each final range's bytes are checksummed when a copy first holds them and again, \
                 once a second, when a copy passes over them"
            );
        }
        on
    })
}

fn now_ms() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_millis() as u64
        + 1
}

/// The first 8 bytes of the BLAKE3 of title memory `[start, end)`; `None` if a page of it cannot be read.
fn sum(start: usize, end: usize) -> Option<u64> {
    let mut bytes = vec![0u8; end - start];
    if !crate::host::read_into(start as *const u8, &mut bytes) {
        return None;
    }
    let hash = blake3::hash(&bytes);
    let mut first = [0u8; 8];
    first.copy_from_slice(&hash.as_bytes()[..8]);
    Some(u64::from_le_bytes(first))
}

/// A copy took part of `f`: its checksum is taken if it has none.
fn check_taken(f: &Final) {
    if !check_on() {
        return;
    }
    let mut kept = f.check.sum.lock().unwrap_or_else(|e| e.into_inner());
    if kept.is_none() {
        *kept = Some(sum(f.start, f.end));
    }
}

/// A copy passed over part of `f`: at most once a second its bytes are checksummed again and held against the
/// first.
fn check_passed(f: &Arc<Final>) {
    if !check_on() {
        return;
    }
    let now = now_ms();
    let last = f.check.again_ms.load(Relaxed);
    if last != 0 && now - last < 1000 {
        return;
    }
    f.check.again_ms.store(now, Relaxed);
    let Some(Some(first)) = *f.check.sum.lock().unwrap_or_else(|e| e.into_inner()) else {
        return;
    };
    let Some(again) = sum(f.start, f.end) else {
        return;
    };
    // The range ended while its bytes were read (a release, a placement, a write of ours): what was read says
    // nothing about this range.
    if again != first
        && !finals()
            .get(&f.start)
            .is_some_and(|g| g.generation == f.generation)
    {
        return;
    }
    if again != first && !f.check.said.swap(true, Relaxed) {
        let n = COUNTS[CHANGED].fetch_add(1, Relaxed) + 1;
        let (chunk, offset) = f.chunk;
        tracing::warn!(
            class = if chunk < crate::streamed::TINY { "tiny slab" } else { "pager" },
            chunk_bytes = chunk,
            final_bytes = f.end - f.start,
            page_offset = offset,
            alignment = alignment(offset),
            generation = f.generation,
            ranges_so_far = n,
            "streamed chunks: a final range's title bytes changed after its placement ({CHECK_ENV}; said once per range)"
        );
    }
}

/// The alignment of a chunk whose first byte is `offset` bytes into its page (a whole page when 0).
fn alignment(offset: usize) -> usize {
    if offset == 0 { crate::watch::PAGE } else { 1 << offset.trailing_zeros() }
}

#[cfg(test)]
pub(crate) fn clear_for_tests() {
    finals_mut().clear();
    // The span too: a span left wide by an earlier test hid a lookup that a run's narrow span misses.
    SPAN[0].store(usize::MAX, Relaxed);
    SPAN[1].store(0, Relaxed);
    for c in COUNTS.iter().chain(&FRAME_ASKS) {
        c.store(0, Relaxed);
    }
}

#[cfg(test)]
pub(crate) static TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    /// The registry is a process-wide table: the tests take turns.
    fn fresh() -> std::sync::MutexGuard<'static, ()> {
        let guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_for_tests();
        guard
    }

    // Addresses far from any real memory the other tests' registry could hold.
    const A: usize = 0x7000_0000_0000;

    /// With the bisection cut (`LEONIDA_EVM_CUT=finals`) the switch is off whatever asks for it, and a range the
    /// title would make final is not made: nothing is final there, and the generation given is 0, none's.
    /// Red before: the cut was not heard.
    #[test]
    fn with_the_cut_nothing_is_made_final() {
        let _t = fresh();
        for (switch, event_memory) in [(false, false), (true, false), (false, true), (true, true)] {
            assert_eq!(asked_with(switch, event_memory, false), switch || event_memory);
            assert!(!asked_with(switch, event_memory, true), "cut: {switch} {event_memory}");
        }
        assert_eq!(make_chunk_unless(true, A, A + 0x4000, (0x4000, 0)), 0);
        assert!(!covers(A, A + 0x4000));
        assert!(!touches(A, A + 0x4000), "nothing widened the span");
        assert_eq!(stats().ranges, 0);
        assert_ne!(make_chunk_unless(false, A, A + 0x4000, (0x4000, 0)), 0);
        assert!(covers(A, A + 0x4000));
    }

    #[test]
    fn nothing_is_final_until_the_title_says_so() {
        let _t = fresh();
        let held = Held::default();
        assert!(!all_held(&held, A, A + 0x1000));
        assert!(plan(&held, A, A + 0x1000).is_none());
        assert!(!covers(A, A + 0x1000));
    }

    #[test]
    fn a_placement_classes_its_range_and_the_parts_around_it_stay_plain() {
        let _t = fresh();
        make(A + 0x2000, A + 0x6000, A + 0x2000);
        let held = Held::default();
        let p = plan(&held, A, A + 0x8000).expect("the range meets the ask");
        assert_eq!(p.plain, [(A, A + 0x2000), (A + 0x6000, A + 0x8000)]);
        assert_eq!(p.take.len(), 1);
        assert_eq!((p.take[0].0, p.take[0].1), (A + 0x2000, A + 0x6000));
        assert!(covers(A + 0x2000, A + 0x6000));
        assert!(!covers(A + 0x1000, A + 0x6000));
        // A range elsewhere is not touched.
        assert!(plan(&held, A + 0x10000, A + 0x11000).is_none());
    }

    #[test]
    fn a_copy_that_holds_a_range_is_not_asked_again() {
        let _t = fresh();
        make(A, A + 0x4000, A);
        let held = Held::default();
        let p = plan(&held, A, A + 0x4000).unwrap();
        assert!(!all_held(&held, A, A + 0x4000));
        for (a, b, f) in &p.take {
            held.mark(f, *a, *b);
        }
        assert!(all_held(&held, A, A + 0x4000));
        assert!(all_held(&held, A + 0x1000, A + 0x2000));
        let again = plan(&held, A, A + 0x4000).unwrap();
        assert!(
            again.take.is_empty() && again.plain.is_empty(),
            "nothing to do for a copy that holds it"
        );
        // Another copy holds nothing.
        assert!(!all_held(&Held::default(), A, A + 0x4000));
    }

    #[test]
    fn a_part_of_a_range_is_held_by_part() {
        let _t = fresh();
        make(A, A + 0x4000, A);
        let held = Held::default();
        let p = plan(&held, A + 0x1000, A + 0x2000).unwrap();
        let (a, b, f) = &p.take[0];
        held.mark(f, *a, *b);
        assert!(all_held(&held, A + 0x1000, A + 0x2000));
        assert!(!all_held(&held, A, A + 0x2000));
        let rest = plan(&held, A, A + 0x4000).unwrap();
        let parts: Vec<(usize, usize)> = rest.take.iter().map(|t| (t.0, t.1)).collect();
        assert_eq!(parts, [(A, A + 0x1000), (A + 0x2000, A + 0x4000)]);
    }

    #[test]
    fn a_write_of_ours_over_a_range_ends_it() {
        let _t = fresh();
        make(A, A + 0x4000, A);
        let held = Held::default();
        let p = plan(&held, A, A + 0x4000).unwrap();
        for (a, b, f) in &p.take {
            held.mark(f, *a, *b);
        }
        // Outside the range: nothing ends.
        written(A + 0x8000, 0x100);
        assert!(all_held(&held, A, A + 0x4000));
        // A write that touches its last byte.
        written(A + 0x3fff, 2);
        assert!(!all_held(&held, A, A + 0x4000));
        assert!(
            plan(&held, A, A + 0x4000).is_none(),
            "the whole range went back to the usual refresh"
        );
        assert_eq!(stats().ranges, 0);
    }

    #[test]
    fn a_release_ends_it_and_a_new_placement_is_another_generation() {
        let _t = fresh();
        let first = make(A, A + 0x4000, A);
        let held = Held::default();
        for (a, b, f) in plan(&held, A, A + 0x4000).unwrap().take {
            held.mark(&f, a, b);
        }
        end(A, A + 0x4000, Ended::Released);
        assert!(!all_held(&held, A, A + 0x4000));
        // The tiny slab hands the range to another resource: a placement over a range replaces it...
        let second = make(A, A + 0x800, A);
        let third = make(A, A + 0x800, A);
        assert!(first < second && second < third);
        // ...and what a copy held of an older generation does not count.
        for (a, b, f) in plan(&held, A, A + 0x800).unwrap().take {
            held.mark(&f, a, b);
        }
        let again = make(A, A + 0x800, A);
        assert!(again > third);
        assert!(
            !all_held(&held, A, A + 0x800),
            "the copy holds the generation before this one"
        );
        assert_eq!(stats().ranges, 1);
    }

    #[test]
    fn a_mark_of_an_older_generation_does_not_hold_a_newer_one() {
        let _t = fresh();
        make(A, A + 0x1000, A);
        let held = Held::default();
        let old = plan(&held, A, A + 0x1000).unwrap().take.remove(0).2;
        // The title places the range again while the copy was taking the old bytes.
        make(A, A + 0x1000, A);
        held.mark(&old, A, A + 0x1000);
        assert!(!all_held(&held, A, A + 0x1000));
        let now = plan(&held, A, A + 0x1000).unwrap();
        assert_eq!(now.take.len(), 1, "the new generation is taken again");
    }

    #[test]
    fn ranges_touching_each_other_cover_an_ask_that_spans_them() {
        let _t = fresh();
        make(A, A + 0x2000, A);
        make(A + 0x2000, A + 0x4000, A + 0x2000);
        assert!(covers(A + 0x1000, A + 0x3000));
        assert!(!covers(A + 0x1000, A + 0x5000));
        let held = Held::default();
        for (a, b, f) in plan(&held, A, A + 0x4000).unwrap().take {
            held.mark(&f, a, b);
        }
        assert!(all_held(&held, A + 0x1000, A + 0x3000));
    }

    #[test]
    fn the_notes_of_a_copy_that_goes_are_taken_out_of_the_counts() {
        let _t = fresh();
        make(A, A + 0x2000, A);
        let before = stats().held;
        {
            let held = Held::default();
            for (a, b, f) in plan(&held, A, A + 0x2000).unwrap().take {
                held.mark(&f, a, b);
            }
            assert_eq!(stats().held, before + 0x2000);
        }
        assert_eq!(stats().held, before);
    }

    #[test]
    fn the_line_says_the_asks_avoided_in_total_and_per_frame() {
        let _t = fresh();
        assert!(line().is_none(), "nothing made, nothing said");
        make(A, A + 0x4000, A);
        let said = line().expect("said once a range is made");
        assert!(said.contains("0 write-watch asks avoided since the start, 0 in the last whole frame"), "{said}");
        assert!(said.starts_with("streamed final ranges: 1 now"), "{said}");
        let held = Held::default();
        for (a, b, f) in plan(&held, A, A + 0x4000).unwrap().take {
            held.mark(&f, a, b);
        }
        // Three refreshes passed over in this frame (one by `plan`, two by `all_held`), then the next frame begins.
        assert!(all_held(&held, A, A + 0x4000));
        assert!(all_held(&held, A, A + 0x1000));
        assert!(plan(&held, A, A + 0x4000).unwrap().take.is_empty());
        assert_eq!(stats().asks_avoided, 3);
        crate::frame::test_advance();
        assert!(all_held(&held, A, A + 0x4000));
        let said = line().unwrap();
        // (Other tests may move the frame counter meanwhile: the last frame's own count is not pinned.)
        assert!(said.contains("4 write-watch asks avoided since the start, "), "{said}");
        assert!(said.contains(" in the last whole frame and "), "{said}");
        assert!(said.contains("GB of held bytes in all ("), "{said}");
        assert!(!said.contains("MB of refresh asks passed over"), "a sum over refreshes is not a size: {said}");
    }
}
