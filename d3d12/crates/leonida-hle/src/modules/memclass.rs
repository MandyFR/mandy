//! Memory classes, measured (off by default): `LEONIDA_CLASS_STATS=1` says MEMCLASS_STATS and MEMCLASS_COPIES, `check` adds MEMCLASS_CHECK (copies of cpu or noaccess memory).
//!
//! What the title asks of each range it reserves says who reaches it and how: its XMem flags and its
//! protection (the CPU bits of the host, 0x200 uncached, 0x400 write-combined, and the console's GPU
//! access bits 0x800-0x10000 with 0x20000 coherent). This keeps a table of disjoint ranges with those
//! two values, split and joined as ranges are replaced and freed, and counts per class. It changes
//! nothing of what is done with the memory: it only measures, so that a later step can decide which
//! pages the GPU side need not watch or copy.
//!
//! One line is logged every [`PERIOD`] while something changes, starting with `MEMCLASS_STATS`.
//!
//! The same switch also tells `leonida-gpu` the class of an address ([`class_index`], registered as a
//! hook at the first measure): the copy layer counts what it watches and copies per class and this
//! thread says it in a `MEMCLASS_COPIES` line each [`PERIOD`] (`leonida_gpu::classes`).
//! `LEONIDA_CLASS_STATS=check` counts the same and logs, once, each range the copy layer touches in a
//! `cpu` or `noaccess` class (`MEMCLASS_CHECK`). Neither changes what is done with the memory.
//!
//! `LEONIDA_FILL_AT_CLOSE` (`leonida_gpu::fillclose`) keeps the same table without the lines: the
//! snapshot also says which ranges are GPU execute-read ([`execute_read`]), the memory whose table
//! constant fills that switch does at the list's close.
//!
//! `LEONIDA_CLASS_TABLE=1` keeps the table for its classes alone, with no measure and no line: what a
//! counter of the copy layer's reads, or the page tracking, needs to ask the class of an address
//! (`leonida_gpu::classes::class_of`). Off, `enabled()` is the two switches above, as before.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicPtr, AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard, Once};
use std::time::Duration;

/// Seconds between two lines.
const PERIOD: Duration = Duration::from_secs(10);
/// Seconds between two snapshots of the table for the copy layer (a divisor of [`PERIOD`]).
const SNAPSHOT_EVERY: Duration = Duration::from_secs(1);

/// The console's GPU access bits of a protection (`0x800` none, `0x1000` read, `0x2000` read-write,
/// `0x4000` execute, `0x8000` execute-read, `0x10000` execute-read-write).
const GPU_ACCESS: u32 = 0x800 | 0x1000 | 0x2000 | 0x4000 | 0x8000 | 0x1_0000;
const GPU_NONE: u32 = 0x800;
const GPU_WRITES: u32 = 0x2000 | 0x1_0000;
const GPU_EXECUTE: u32 = 0x4000 | 0x8000 | 0x1_0000;
const GPU_COHERENT: u32 = 0x2_0000;
const WRITE_COMBINED: u32 = 0x400;
/// The low bits of the XMem flags: 3 is graphics memory (both processors reach it).
const GRAPHICS_MASK: u64 = 7;
const GRAPHICS: u64 = 3;

/// Who reaches a range, and how.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Class {
    /// Only the CPU (no GPU access bit, flags not graphics).
    CpuOnly,
    /// Graphics memory the GPU is not to touch (0x800).
    GpuNoAccess,
    /// The GPU reads it, nothing writes it from there (0x1000).
    GpuReadOnly,
    /// The CPU writes it and does not read it (0x400).
    WriteCombined,
    /// The GPU writes it and sees the CPU caches (0x2000 or 0x10000 with 0x20000).
    Coherent,
    /// The GPU writes it, the CPU sees that after flushing its caches (0x2000 or 0x10000 alone).
    NonCoherentRw,
    /// Command and argument memory: the GPU executes it (0x4000, 0x8000, with no write-combining).
    Commands,
    /// Anything else (graphics flags with no GPU bit, host memory, memory never reserved this way).
    Other,
}

/// The classes in the order of the line and of the counters.
pub(crate) const CLASSES: [Class; 8] = [
    Class::CpuOnly,
    Class::GpuNoAccess,
    Class::GpuReadOnly,
    Class::WriteCombined,
    Class::Coherent,
    Class::NonCoherentRw,
    Class::Commands,
    Class::Other,
];

impl Class {
    /// The name in the line.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::CpuOnly => "cpu",
            Self::GpuNoAccess => "noaccess",
            Self::GpuReadOnly => "gpu_ro",
            Self::WriteCombined => "wc",
            Self::Coherent => "coherent",
            Self::NonCoherentRw => "noncoherent_rw",
            Self::Commands => "commands",
            Self::Other => "other",
        }
    }

    fn index(self) -> usize {
        CLASSES.iter().position(|c| *c == self).unwrap_or(CLASSES.len() - 1)
    }
}

/// The class of memory asked for with these XMem `flags` and console `protect`. First match wins:
/// no access, write-combined (also with a read or execute bit: the CPU side is what matters to a
/// copy), commands, read-only, then read-write by coherence.
pub(crate) fn classify(flags: u64, protect: u32) -> Class {
    let gpu = protect & GPU_ACCESS;
    if gpu == 0 {
        return if flags & GRAPHICS_MASK == GRAPHICS { Class::Other } else { Class::CpuOnly };
    }
    if gpu & GPU_NONE != 0 && gpu & !GPU_NONE == 0 {
        return Class::GpuNoAccess;
    }
    if protect & WRITE_COMBINED != 0 {
        return Class::WriteCombined;
    }
    if gpu & GPU_WRITES != 0 {
        return if protect & GPU_COHERENT != 0 { Class::Coherent } else { Class::NonCoherentRw };
    }
    if gpu & GPU_EXECUTE != 0 {
        return Class::Commands;
    }
    Class::GpuReadOnly
}

/// Disjoint ranges `start -> (end, flags, protect)`.
#[derive(Default, Debug)]
pub(crate) struct Table {
    map: BTreeMap<usize, (usize, u64, u32)>,
}

impl Table {
    /// Cuts `[at, end)` out of every range that meets it; the bytes cut, per class.
    fn cut(&mut self, at: usize, end: usize) -> [usize; CLASSES.len()] {
        let mut cut = [0; CLASSES.len()];
        if at >= end {
            return cut;
        }
        let meeting: Vec<usize> = self
            .map
            .range(..end)
            .rev()
            .take_while(|(_, (e, _, _))| *e > at)
            .map(|(s, _)| *s)
            .collect();
        for start in meeting {
            let Some((e, flags, protect)) = self.map.remove(&start) else { continue };
            let (from, to) = (start.max(at), e.min(end));
            cut[classify(flags, protect).index()] += to - from;
            if start < at {
                self.map.insert(start, (at, flags, protect));
            }
            if e > end {
                self.map.insert(end, (e, flags, protect));
            }
        }
        cut
    }

    /// `[at, at + len)` is asked for with these values, whatever was there (a reservation, or a part
    /// replacing a placeholder's).
    pub(crate) fn set(&mut self, at: usize, len: usize, flags: u64, protect: u32) {
        let Some(end) = at.checked_add(len).filter(|e| *e > at) else { return };
        self.cut(at, end);
        self.map.insert(at, (end, flags, protect));
        self.join(at);
    }

    /// As [`Table::set`] but only where nothing is known: a commit keeps the attributes of the
    /// reservation it lands in.
    pub(crate) fn fill(&mut self, at: usize, len: usize, flags: u64, protect: u32) {
        let Some(end) = at.checked_add(len).filter(|e| *e > at) else { return };
        let mut gaps = Vec::new();
        let mut next = at;
        for (s, (e, _, _)) in self.map.range(..end) {
            if *e <= next {
                continue;
            }
            if *s > next {
                gaps.push((next, *s));
            }
            next = next.max(*e);
        }
        if next < end {
            gaps.push((next, end));
        }
        for (from, to) in gaps {
            self.map.insert(from, (to, flags, protect));
            self.join(from);
        }
    }

    /// Joins the range at `at` with its neighbours of the same values.
    fn join(&mut self, at: usize) {
        let Some(&(end, flags, protect)) = self.map.get(&at) else { return };
        let mut start = at;
        let mut end = end;
        if let Some((&ps, &(pe, pf, pp))) = self.map.range(..at).next_back()
            && pe == at
            && (pf, pp) == (flags, protect)
        {
            self.map.remove(&at);
            start = ps;
        }
        if let Some(&(ne, nf, np)) = self.map.get(&end)
            && (nf, np) == (flags, protect)
        {
            self.map.remove(&end);
            end = ne;
        }
        self.map.insert(start, (end, flags, protect));
    }

    /// `[at, at + len)` is freed or decommitted: it has no class any more. The bytes that had one, per class.
    pub(crate) fn remove(&mut self, at: usize, len: usize) -> [usize; CLASSES.len()] {
        match at.checked_add(len) {
            Some(end) => self.cut(at, end),
            None => [0; CLASSES.len()],
        }
    }

    /// The values `address` was asked for with, or `None`: no class.
    #[cfg(test)]
    pub(crate) fn class_of(&self, address: usize) -> Option<(u64, u32)> {
        let (_, &(end, flags, protect)) = self.map.range(..=address).next_back()?;
        (address < end).then_some((flags, protect))
    }

    /// Bytes held, per class.
    pub(crate) fn live(&self) -> [usize; CLASSES.len()] {
        let mut live = [0; CLASSES.len()];
        for (s, (e, f, p)) in &self.map {
            live[classify(*f, *p).index()] += e - s;
        }
        live
    }
}

/// Counts, per class: calls, bytes asked for, bytes freed.
struct Counters {
    calls: [AtomicU64; CLASSES.len()],
    asked: [AtomicU64; CLASSES.len()],
    freed: [AtomicU64; CLASSES.len()],
}

static COUNTERS: Counters = Counters {
    calls: [const { AtomicU64::new(0) }; CLASSES.len()],
    asked: [const { AtomicU64::new(0) }; CLASSES.len()],
    freed: [const { AtomicU64::new(0) }; CLASSES.len()],
};

static TABLE: LazyLock<Mutex<Table>> = LazyLock::new(Default::default);

fn table() -> MutexGuard<'static, Table> {
    TABLE.lock().unwrap_or_else(|e| e.into_inner())
}

/// What `LEONIDA_CLASS_STATS` asks: `1` measures, `check` measures and logs the ranges the copy layer
/// touches in the classes the card does not read.
fn mode(value: Option<&str>) -> Option<bool> {
    match value.map(str::trim) {
        Some("1") => Some(false),
        Some("check") => Some(true),
        _ => None,
    }
}

/// Whether the measure is on (`LEONIDA_CLASS_STATS=1` or `check`).
fn stats() -> bool {
    static ON: LazyLock<bool> = LazyLock::new(|| mode(std::env::var("LEONIDA_CLASS_STATS").ok().as_deref()).is_some());
    *ON
}

/// Whether `LEONIDA_FILL_AT_CLOSE` asks which memory is GPU execute-read.
fn fill_at_close() -> bool {
    #[cfg(windows)]
    return leonida_gpu::fillclose::mode() != leonida_gpu::fillclose::Mode::Off;
    #[cfg(not(windows))]
    false
}

/// What an on/off variable says: `1` or `true`.
fn on_off(value: Option<&str>) -> bool {
    matches!(value.map(str::trim), Some("1") | Some("true"))
}

/// Whether `LEONIDA_CLASS_TABLE=1` asks the table for its classes alone.
fn class_table() -> bool {
    static ON: LazyLock<bool> = LazyLock::new(|| on_off(std::env::var("LEONIDA_CLASS_TABLE").ok().as_deref()));
    *ON
}

/// Whether the table is kept: the measure, `LEONIDA_FILL_AT_CLOSE`, or `LEONIDA_CLASS_TABLE` (read once: this
/// is asked on every allocation and free of the title).
pub(crate) fn enabled() -> bool {
    static ON: LazyLock<bool> = LazyLock::new(|| stats() || fill_at_close() || class_table());
    *ON
}

/// The bit of a snapshot's class byte that says the range is GPU execute-read: the console's
/// `0x8000` label with no GPU write bit (on the graphics heap, the transient pool's `0x8404`).
const EXECUTE_READ_BIT: u8 = 0x80;

/// Whether a protection is GPU execute-read with no GPU write.
fn is_execute_read(protect: u32) -> bool {
    protect & 0x8000 != 0 && protect & GPU_WRITES == 0
}

/// Whether `LEONIDA_CLASS_STATS=check`.
fn checking() -> bool {
    static CHECK: LazyLock<bool> = LazyLock::new(|| mode(std::env::var("LEONIDA_CLASS_STATS").ok().as_deref()) == Some(true));
    *CHECK
}

/// A frozen copy of the table: `(start, end, class index)` by start. The hook reads it without a lock:
/// `TABLE` is the lock of the title's own allocations and frees, which the copy threads must not meet.
type Snap = Vec<(usize, usize, u8)>;

/// The snapshot the hook reads (null until the first publication); owned by [`Publisher`].
static SNAP: AtomicPtr<Snap> = AtomicPtr::new(std::ptr::null_mut());
/// Counts the changes of the table (`asked`, `freed`): the publisher copies it only when this moved.
static GENERATION: AtomicU64 = AtomicU64::new(0);
/// Most bytes of snapshots published in all: the replaced ones are never freed (a reader may hold a
/// pointer for any time), so past this nothing more is published, and that is said once.
const SNAPSHOT_BUDGET: usize = 64 << 20;

impl Table {
    fn snapshot(&self) -> Snap {
        self.map
            .iter()
            .map(|(s, (e, f, p))| {
                let er = if is_execute_read(*p) { EXECUTE_READ_BIT } else { 0 };
                (*s, *e, classify(*f, *p).index() as u8 | er)
            })
            .collect()
    }
}

/// Publishes snapshots of the table for [`class_index`]. Every snapshot it makes is leaked on purpose:
/// it stays alive for the life of the process, so no reader can meet a freed one.
struct Publisher {
    /// Snapshots made.
    made: usize,
    bytes: usize,
    budget: usize,
    /// The generation of the table the last snapshot shows (`u64::MAX`: none yet).
    seen: u64,
    full: bool,
}

impl Publisher {
    fn new(budget: usize) -> Publisher {
        Publisher { made: 0, bytes: 0, budget, seen: u64::MAX, full: false }
    }

    /// Publishes the table if it changed since the last snapshot; whether a snapshot was made.
    fn publish(&mut self) -> bool {
        self.publish_at(GENERATION.load(Ordering::Acquire), || table().snapshot())
    }

    /// [`Publisher::publish`] with the table's generation and a way to copy it.
    fn publish_at(&mut self, generation: u64, copy: impl FnOnce() -> Snap) -> bool {
        if generation == self.seen || self.full {
            return false;
        }
        let snap = copy();
        let size = snap.len() * size_of::<(usize, usize, u8)>();
        if self.bytes + size > self.budget {
            self.full = true;
            leonida_gpu::classes::freeze();
            tracing::warn!(
                "MEMCLASS: {} MiB of table snapshots published, no more: the classes the copy layer reads are no longer served, class_of answers nothing",
                self.bytes >> 20
            );
            return false;
        }
        self.bytes += size;
        self.seen = generation;
        SNAP.store(Box::into_raw(Box::new(snap)), Ordering::Release);
        self.made += 1;
        true
    }
}

/// The class index in `snap` of `address` (`Other`, the last, if no range holds it).
fn lookup(snap: &Snap, address: u64) -> u8 {
    let other = (CLASSES.len() - 1) as u8;
    let Ok(address) = usize::try_from(address) else { return other };
    let i = snap.partition_point(|r| r.0 <= address);
    i.checked_sub(1).map(|i| snap[i]).filter(|r| address < r.1).map_or(other, |r| r.2 & !EXECUTE_READ_BIT)
}

/// Whether all of `[at, at + len)` lies in execute-read ranges of `snap` (neighbours that meet count
/// as one).
fn lookup_execute_read(snap: &Snap, at: usize, len: usize) -> bool {
    let Some(end) = at.checked_add(len.max(1)) else { return false };
    let Some(mut i) = snap.partition_point(|r| r.0 <= at).checked_sub(1) else { return false };
    let mut from = at;
    loop {
        let r = snap[i];
        if from < r.0 || from >= r.1 || r.2 & EXECUTE_READ_BIT == 0 {
            return false;
        }
        if end <= r.1 {
            return true;
        }
        from = r.1;
        i += 1;
        if i >= snap.len() {
            return false;
        }
    }
}

/// Whether `[at, at + len)` lies whole in GPU execute-read memory, from the snapshot (up to a second
/// old: a range reserved since reads as not): the hook of `leonida_gpu::fillclose`.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn execute_read(at: usize, len: usize) -> bool {
    let snap = SNAP.load(Ordering::Acquire);
    // SAFETY: published by `Publisher`, which never frees a snapshot.
    unsafe { snap.as_ref() }.is_some_and(|s| lookup_execute_read(s, at, len))
}

/// The class of `address` as an index into [`CLASSES`]: the hook `leonida-gpu` calls, from the
/// snapshot, without taking `TABLE` (it is up to a second old).
pub(crate) fn class_index(address: u64) -> u8 {
    let snap = SNAP.load(Ordering::Acquire);
    // SAFETY: published by `Publisher`, which never frees a snapshot.
    unsafe { snap.as_ref() }.map_or((CLASSES.len() - 1) as u8, |s| lookup(s, address))
}

/// How the title's request touches the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ask {
    /// A reservation, or a part replacing a placeholder's: its values hold from now on.
    Set,
    /// A commit: it keeps the values of the reservation it is in.
    Fill,
}

/// The title asked for `[at, at + len)` with `flags` and `protect`.
pub(crate) fn asked(ask: Ask, at: usize, len: usize, flags: u64, protect: u32) {
    if !enabled() || len == 0 {
        return;
    }
    start_log();
    if stats() {
        let class = classify(flags, protect).index();
        COUNTERS.calls[class].fetch_add(1, Ordering::Relaxed);
        COUNTERS.asked[class].fetch_add(len as u64, Ordering::Relaxed);
    }
    let mut table = table();
    match ask {
        Ask::Set => table.set(at, len, flags, protect),
        Ask::Fill => table.fill(at, len, flags, protect),
    }
    GENERATION.fetch_add(1, Ordering::Release);
}

/// The title freed or decommitted `[at, at + len)`.
pub(crate) fn freed(at: usize, len: usize) {
    if !enabled() || len == 0 {
        return;
    }
    let gone = table().remove(at, len);
    GENERATION.fetch_add(1, Ordering::Release);
    if stats() {
        for (class, bytes) in gone.iter().enumerate() {
            COUNTERS.freed[class].fetch_add(*bytes as u64, Ordering::Relaxed);
        }
    }
}

/// The line: per class `name=calls/asked MiB/freed MiB/live MiB/live 4 KiB pages`, then the totals
/// (each is the sum of the classes above it).
pub(crate) fn line() -> String {
    let live = table().live();
    let mut text = String::from("MEMCLASS_STATS");
    let mut total = [0u64; 5];
    for (i, class) in CLASSES.iter().enumerate() {
        let row = [
            COUNTERS.calls[i].load(Ordering::Relaxed),
            COUNTERS.asked[i].load(Ordering::Relaxed),
            COUNTERS.freed[i].load(Ordering::Relaxed),
            live[i] as u64,
            (live[i] >> 12) as u64,
        ];
        for (t, r) in total.iter_mut().zip(row) {
            *t += r;
        }
        text.push_str(&format!(" {}={}/{}/{}/{}/{}", class.name(), row[0], row[1] >> 20, row[2] >> 20, row[3] >> 20, row[4]));
    }
    text.push_str(&format!(" total={}/{}/{}/{}/{}", total[0], total[1] >> 20, total[2] >> 20, total[3] >> 20, total[4]));
    text
}

/// Starts the publisher and the thread, once: the thread publishes the table for [`class_index`] (and
/// [`execute_read`]) and, while the measure runs, says [`line`] every [`PERIOD`] when it changes (a plain
/// thread, no thread-local state).
fn start_log() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let mut publisher = Publisher::new(SNAPSHOT_BUDGET);
        publisher.publish();
        let stats = stats();
        if stats {
            leonida_gpu::classes::register(class_index, checking());
        } else {
            // The table is kept for another consumer (`LEONIDA_FILL_AT_CLOSE`, `LEONIDA_CLASS_TABLE`): its
            // classes are served (`class_of`), and nothing is counted.
            leonida_gpu::classes::publish(class_index);
        }
        #[cfg(windows)]
        if fill_at_close() {
            leonida_gpu::fillclose::register(execute_read);
        }
        let spawned = std::thread::Builder::new().name("memclass".into()).spawn(move || {
            let mut last = String::new();
            let mut tick = 0u64;
            loop {
                std::thread::sleep(SNAPSHOT_EVERY);
                publisher.publish();
                tick += 1;
                if !stats || !tick.is_multiple_of(PERIOD.as_secs() / SNAPSHOT_EVERY.as_secs()) {
                    continue;
                }
                let now = line();
                if now != last {
                    tracing::info!("{now}");
                    last = now;
                }
                if let Some(copies) = leonida_gpu::classes::line() {
                    tracing::info!("{copies}");
                }
            }
        });
        if spawned.is_err() {
            tracing::warn!("MEMCLASS_STATS: the thread that says the line did not start");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: usize = 1 << 20;
    /// The tests that publish the one global snapshot take turns.
    static SNAPSHOT_TESTS: Mutex<()> = Mutex::new(());

    #[test]
    fn the_class_table_switch_reads_as_on_or_off() {
        assert!(on_off(Some("1")));
        assert!(on_off(Some("true")));
        assert!(!on_off(Some("0")));
        assert!(!on_off(None));
        assert!(!on_off(Some("check")), "the measure's check is not this switch");
    }

    #[test]
    fn execute_read_ranges_are_found_whole_and_across_neighbours() {
        let er = EXECUTE_READ_BIT | 3;
        let snap: Snap = vec![(0x1000, 0x2000, er), (0x2000, 0x3000, er), (0x3000, 0x4000, 3), (0x5000, 0x6000, er)];
        assert!(lookup_execute_read(&snap, 0x1000, 0x100));
        assert!(lookup_execute_read(&snap, 0x1f00, 0x200), "across two that meet");
        assert!(!lookup_execute_read(&snap, 0x2f00, 0x200), "into one that is not");
        assert!(!lookup_execute_read(&snap, 0x4800, 0x10), "in no range");
        assert!(!lookup_execute_read(&snap, 0x5f00, 0x200), "past the last");
        assert!(!lookup_execute_read(&snap, 0x800, 0x10), "before the first");
        assert_eq!(lookup(&snap, 0x1000), 3, "the class index has no bit of its own");
        assert!(is_execute_read(0x8404));
        assert!(!is_execute_read(0x1_8404 | 0x2000));
        assert!(!is_execute_read(0x1404));
    }

    #[test]
    fn protections_of_the_known_build_fall_in_their_classes() {
        assert_eq!(classify(7, 0x1004), Class::GpuReadOnly);
        assert_eq!(classify(7, 0x1404), Class::WriteCombined);
        assert_eq!(classify(7, 0x8404), Class::WriteCombined);
        assert_eq!(classify(7, 0x2404), Class::WriteCombined);
        assert_eq!(classify(7, 0x2004), Class::NonCoherentRw);
        assert_eq!(classify(7, 0x2_2004), Class::Coherent);
        assert_eq!(classify(7, 0x8004), Class::Commands);
        assert_eq!(classify(7, 0x800 | 4), Class::GpuNoAccess);
        assert_eq!(classify(1, 4), Class::CpuOnly);
        assert_eq!(classify(3, 4), Class::Other);
    }

    #[test]
    fn a_placeholder_replaced_in_five_parts_has_a_class_per_part_and_a_hole_when_freed() {
        let base = 0x8000_0000usize;
        let parts = [(10, 0x1004u32), (1, 0x1404), (27, 0x8404), (100, 0x2404), (44, 0x2004)];
        let mut table = Table::default();
        table.set(base, 182 * MIB, 7, 4);
        let mut at = base;
        let mut places = Vec::new();
        for (mb, protect) in parts {
            table.set(at, mb * MIB, 7, protect);
            places.push((at, mb * MIB, protect));
            at += mb * MIB;
        }
        for &(from, len, protect) in &places {
            assert_eq!(table.class_of(from), Some((7, protect)));
            assert_eq!(table.class_of(from + len - 1), Some((7, protect)));
        }
        assert_eq!(table.class_of(base - 1), None);
        assert_eq!(table.class_of(at), None);
        // Free the middle part: no class there, the neighbours keep theirs.
        let (from, len, _) = places[2];
        let gone = table.remove(from, len);
        assert_eq!(gone.iter().sum::<usize>(), len);
        assert_eq!(table.class_of(from), None);
        assert_eq!(table.class_of(from + len - 1), None);
        assert_eq!(table.class_of(from - 1), Some((7, 0x1404)));
        assert_eq!(table.class_of(from + len), Some((7, 0x2404)));
    }

    #[test]
    fn a_cut_in_the_middle_splits_and_equal_neighbours_join() {
        let mut table = Table::default();
        table.set(0x1000, 0x4000, 3, 0x2004);
        let gone = table.remove(0x2000, 0x1000);
        assert_eq!(gone[Class::NonCoherentRw.index()], 0x1000);
        assert_eq!(table.map.len(), 2);
        table.set(0x2000, 0x1000, 3, 0x2004);
        assert_eq!(table.map.len(), 1, "the same values on both sides join");
        assert_eq!(table.live()[Class::NonCoherentRw.index()], 0x4000);
    }

    #[test]
    fn a_commit_keeps_the_values_of_the_reservation_and_fills_only_gaps() {
        let mut table = Table::default();
        table.set(0x10000, 0x10000, 7, 0x1004);
        table.fill(0x8000, 0x20000, 7, 0x2004);
        assert_eq!(table.class_of(0x10000), Some((7, 0x1004)));
        assert_eq!(table.class_of(0x8000), Some((7, 0x2004)));
        assert_eq!(table.class_of(0x20000), Some((7, 0x2004)));
        assert_eq!(table.class_of(0x27fff), Some((7, 0x2004)));
        assert_eq!(table.class_of(0x28000), None);
    }

    #[test]
    fn nothing_panics_on_empty_wrapping_or_unknown_ranges() {
        let mut table = Table::default();
        table.set(5, 0, 3, 4);
        table.set(usize::MAX - 1, 10, 3, 4);
        table.fill(usize::MAX, 1, 3, 4);
        assert_eq!(table.remove(usize::MAX - 1, 10), [0; CLASSES.len()]);
        assert_eq!(table.remove(0, 0), [0; CLASSES.len()]);
        assert_eq!(table.class_of(0), None);
        assert!(table.map.is_empty());
    }

    #[test]
    fn the_switch_knows_one_and_check_and_nothing_else() {
        assert_eq!(mode(None), None);
        assert_eq!(mode(Some("0")), None);
        assert_eq!(mode(Some("")), None);
        assert_eq!(mode(Some(" 1 ")), Some(false));
        assert_eq!(mode(Some("check")), Some(true));
        assert_eq!(mode(Some("CHECKS")), None);
    }

    #[test]
    fn the_hook_answers_with_the_index_of_the_class_the_gpu_names() {
        let _turn = SNAPSHOT_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        // Where the GPU side's names are the classes' own, in order.
        let names: Vec<&str> = CLASSES.iter().map(|c| c.name()).collect();
        assert_eq!(names, leonida_gpu::classes::NAMES);
        // Addresses of their own, far from the other tests'.
        let base = 0x7a00_0000_0000usize;
        let protects = [(1u64, 4u32), (7, 0x804), (7, 0x1004), (7, 0x1404), (7, 0x2_2004), (7, 0x2004), (7, 0x8004), (3, 4)];
        {
            let mut table = table();
            for (i, (flags, protect)) in protects.iter().enumerate() {
                table.set(base + i * 0x10_0000, 0x10_0000, *flags, *protect);
            }
        }
        // The hook reads the snapshot, not the table: before a publication it knows nothing of them.
        Publisher::new(SNAPSHOT_BUDGET).publish();
        for (i, class) in CLASSES.iter().enumerate() {
            let at = (base + i * 0x10_0000) as u64;
            assert_eq!(usize::from(class_index(at)), i, "{}", class.name());
            assert_eq!(usize::from(class_index(at + 0xf_ffff)), i);
        }
        // Memory never asked for is `other`, the last.
        assert_eq!(usize::from(class_index(base as u64 - 1)), CLASSES.len() - 1);
        assert_eq!(usize::from(class_index(u64::MAX)), CLASSES.len() - 1);
    }

    #[test]
    fn the_hook_does_not_take_the_table_lock() {
        let _turn = SNAPSHOT_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        Publisher::new(SNAPSHOT_BUDGET).publish();
        let held = table();
        // With the title's lock held by another thread the hook still answers.
        let answer = std::thread::spawn(|| class_index(0x1234)).join().unwrap();
        assert_eq!(usize::from(answer), CLASSES.len() - 1);
        drop(held);
    }

    #[test]
    fn no_new_copy_while_the_generation_stands_and_none_past_the_budget() {
        let _turn = SNAPSHOT_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let mut p = Publisher::new(1 << 20);
        let copy = || vec![(0x1000usize, 0x2000usize, 0u8)];
        assert!(p.publish_at(5, copy), "the first one");
        assert!(!p.publish_at(5, || panic!("copied again at the same generation")));
        assert_eq!(p.made, 1);
        assert!(p.publish_at(6, copy));
        assert_eq!(p.made, 2);
        // A budget of two entries: the third snapshot does not fit, and the publisher stays full.
        let mut small = Publisher::new(2 * size_of::<(usize, usize, u8)>());
        assert!(small.publish_at(1, copy));
        assert!(small.publish_at(2, copy));
        assert!(!small.publish_at(3, copy));
        assert!(small.full);
        assert!(leonida_gpu::classes::frozen(), "the copy layer is told the classes stop moving");
        assert!(!small.publish_at(4, || panic!("copied after the budget")));
        assert_eq!(small.made, 2);
    }

    #[test]
    fn a_snapshot_finds_ranges_and_holes() {
        let mut table = Table::default();
        table.set(0x1000, 0x1000, 1, 4);
        table.set(0x3000, 0x1000, 7, 0x2004);
        let snap = table.snapshot();
        let (cpu, nc, other) = (0, Class::NonCoherentRw.index() as u8, (CLASSES.len() - 1) as u8);
        assert_eq!(lookup(&snap, 0xfff), other);
        assert_eq!(lookup(&snap, 0x1000), cpu);
        assert_eq!(lookup(&snap, 0x1fff), cpu);
        assert_eq!(lookup(&snap, 0x2000), other);
        assert_eq!(lookup(&snap, 0x3fff), nc);
        assert_eq!(lookup(&snap, 0x4000), other);
        assert_eq!(lookup(&Vec::new(), 5), other);
    }

    #[test]
    fn the_classes_sum_to_the_totals_over_a_synthetic_run() {
        let mut table = Table::default();
        let mut asked = 0usize;
        let protects = [0x4u32, 0x1004, 0x2004, 0x2404, 0x8004, 0x2_2004, 0x804];
        for (i, protect) in protects.iter().cycle().take(40).enumerate() {
            let (at, len) = (0x10_0000 + i * 0x2_0000, 0x2_0000);
            table.set(at, len, if *protect == 4 { 1 } else { 7 }, *protect);
            asked += len;
        }
        let freed: usize = table.remove(0x10_0000 + 0x3_0000, 0x7_0000).iter().sum();
        assert_eq!(table.live().iter().sum::<usize>() + freed, asked);
    }
}
