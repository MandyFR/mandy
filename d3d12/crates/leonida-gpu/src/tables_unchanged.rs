//! A descriptor table that did not change since a root slot last bound it is not read and hashed again
//! (`LEONIDA_TABLES_UNCHANGED=1`, off by default).
//!
//! `State::tables` makes the key of each fresh table by reading and hashing all its records at every bind. Here the
//! slots of the title's marked view heap (`crate::port_descriptors`) have versions: the write counters of
//! `crate::tablewrites`, one for each 16 slots and one for the whole heap, which every write into a record moves.
//! The version of a table is what the counters over its slots add up to ([`version`]). A root slot keeps the table
//! it last hashed ([`LastSeen`]): the same heap range of the same size at the same version reuses the hash of its
//! records; anything else reads and hashes them as before.
//!
//! (A single counter for the whole heap would never stay still: the title's frame allocator writes the tables of
//! every draw into the same heap. The counters of 16 slots move only for the tables written over them.)
//!
//! Every path that writes a record of the marked heap moves the counters over it, and the lever is taken only for
//! that heap and only with renderer port #2 on (`LEONIDA_PORT_DESCRIPTORS=1`), whose marks tell the title's own
//! stores:
//!
//! - `Create*View`, `CreateSampler*`: `descriptor::record` (`tablewrites::written`, 12 bytes);
//! - `CopyDescriptorsSimple` and `CopyDescriptors` (each range through `copy_simple`): `tablewrites::written`;
//! - the title's six patched record stores (32-byte records as two 16-byte halves, a constant as two 8-byte words):
//!   their marks; a table with a mark not yet taken over it is hashed ([`port_descriptors::quiet`]), and `take`
//!   moves the counters of a chunk before it clears its mark (`tablewrites::title_marked`), then of the slots
//!   (`tablewrites::title_slots`);
//! - the title's `memcpy` and `memmove` into the heap: every byte copied, whatever record it falls in
//!   (`tablewrites::title_bytes`), and the views it marks (`tablewrites::title_moved`);
//! - a record `sync_heaps` found changed with no mark (the write watch's fallback): `tablewrites::synced`;
//! - the marked heap coming or going: every counter (`tablewrites::everything`).
//!
//! What no path tells: a title store into the heap other than the six patched ones, before the fallback finds it
//! (`port_descriptors`' missed records). `LEONIDA_TABLES_UNCHANGED_CHECK=1` hashes every table anyway and counts
//! those judged unchanged whose records hash otherwise ([`line`]): the lever is only right while that count is 0.
//! The key is then made from the records read, so the check run draws right either way.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::{AcqRel, Acquire, Relaxed, Release}};

/// Whether the lever is on. With `LEONIDA_AB` naming it (diagnostics builds), on and off while the title runs:
/// the counters are then fed the whole run ([`wanted`]), so that they are right whenever it comes on, and each turn
/// either way starts another [`EPOCH`], so that no table hashed before a turn is reused after it (off, every table
/// is read and hashed as before; on again, every table is hashed once more before it can be skipped).
#[cfg(windows)]
pub(crate) fn on() -> bool {
    let on = crate::asked!("LEONIDA_TABLES_UNCHANGED");
    turned(&LAST, &EPOCH, on);
    on
}

#[cfg(not(windows))]
pub(crate) fn on() -> bool {
    false
}

/// Whether the counters of `crate::tablewrites` are to be fed for the lever: it is on, or `LEONIDA_AB` may turn
/// it on. Neither: every hook does what it did before.
#[cfg(windows)]
pub(crate) fn wanted() -> bool {
    #[cfg(feature = "diagnostics")]
    if crate::ab::bit("LEONIDA_TABLES_UNCHANGED").is_some() {
        return true;
    }
    on()
}

#[cfg(not(windows))]
pub(crate) fn wanted() -> bool {
    false
}

/// The value [`on`] last gave (2: none yet), and the epoch, moved at each turn.
static LAST: AtomicU8 = AtomicU8::new(2);
static EPOCH: AtomicU64 = AtomicU64::new(0);

/// `on` is what the switch says now: if it is not what it said last, another epoch begins. (One load when it did
/// not turn; of the threads that see a turn, one moves the epoch.)
fn turned(last: &AtomicU8, epoch: &AtomicU64, on: bool) {
    let now = u8::from(on);
    let before = last.load(Relaxed);
    if before != now && last.compare_exchange(before, now, AcqRel, Relaxed).is_ok() {
        epoch.fetch_add(1, Release);
    }
}

/// Whether tables judged unchanged are hashed anyway, to count the stale ones (`LEONIDA_TABLES_UNCHANGED_CHECK=1`,
/// with the lever on).
pub(crate) fn check() -> bool {
    static CHECK: OnceLock<bool> = OnceLock::new();
    on() && *CHECK.get_or_init(|| crate::switch::on("LEONIDA_TABLES_UNCHANGED_CHECK"))
}

/// The version of the table `[table, table + len)`, if the lever may judge it: wholly in the marked heap, with no
/// mark over it not yet taken. The marks are read before the counters ([`crate::port_descriptors::quiet`]).
///
/// No table is judged any more once a write was found that moved no version: by the check (a table judged unchanged
/// whose records hashed otherwise), or by renderer port #2's fallback (a view record no mark told of, from a writer
/// the patched stores miss). Every table is then read and hashed as with the lever off, for the rest of the run.
pub(crate) fn version(table: u64, len: u64) -> Option<u64> {
    if stopped() {
        UNJUDGED.fetch_add(1, Relaxed);
        return None;
    }
    #[cfg(windows)]
    let quiet = crate::port_descriptors::quiet(table, len);
    #[cfg(not(windows))]
    let quiet: Option<bool> = None;
    if quiet != Some(true) {
        UNJUDGED.fetch_add(1, Relaxed);
        return None;
    }
    Some(crate::tablewrites::stamp(table, len))
}

/// A table judged unchanged had other records (`LEONIDA_TABLES_UNCHANGED_CHECK`): nothing is judged from then on.
static STALE_SEEN: AtomicBool = AtomicBool::new(false);

/// Whether the lever judges no more tables: a write that moved no version was found ([`version`]).
fn stopped() -> bool {
    if STALE_SEEN.load(Relaxed) {
        return true;
    }
    #[cfg(windows)]
    if crate::port_descriptors::missed_any() {
        return true;
    }
    false
}

/// What a root slot last hashed.
#[derive(Clone, Copy, Default)]
struct Seen {
    table: u64,
    n: u32,
    version: u64,
    records: u64,
    /// The [`EPOCH`] it was hashed in.
    epoch: u64,
    valid: bool,
}

/// The table each root slot (graphics and compute apart) last hashed, and the hash of its records.
#[derive(Default)]
pub(crate) struct LastSeen {
    by_slot: Vec<Seen>,
}

impl LastSeen {
    fn at(compute: bool, slot: u8) -> usize {
        usize::from(compute) * 256 + usize::from(slot)
    }

    /// The hash of the records of the table of `n` slots at `table`, if root slot `slot` hashed that same table at
    /// this same version last.
    pub(crate) fn get(&self, compute: bool, slot: u8, table: u64, n: u32, version: u64) -> Option<u64> {
        self.get_in(EPOCH.load(Acquire), compute, slot, table, n, version)
    }

    fn get_in(&self, epoch: u64, compute: bool, slot: u8, table: u64, n: u32, version: u64) -> Option<u64> {
        self.by_slot
            .get(Self::at(compute, slot))
            .filter(|s| s.valid && s.epoch == epoch && s.table == table && s.n == n && s.version == version)
            .map(|s| s.records)
    }

    /// Root slot `slot` hashed the table of `n` slots at `table`, at `version`, to `records`.
    pub(crate) fn put(&mut self, compute: bool, slot: u8, table: u64, n: u32, version: u64, records: u64) {
        self.put_in(EPOCH.load(Acquire), compute, slot, table, n, version, records);
    }

    #[allow(clippy::too_many_arguments)] // the key's parts, and the epoch for the tests
    fn put_in(&mut self, epoch: u64, compute: bool, slot: u8, table: u64, n: u32, version: u64, records: u64) {
        if self.by_slot.is_empty() {
            self.by_slot.resize(512, Seen::default());
        }
        self.by_slot[Self::at(compute, slot)] = Seen { table, n, version, records, epoch, valid: true };
    }
}

/// Since the last line: tables judged unchanged (not read), tables read and hashed, tables the lever could not
/// judge (outside the marked heap, or a mark over them), and with the check, the unchanged ones checked and those
/// whose records hashed otherwise.
static SKIPPED: AtomicU64 = AtomicU64::new(0);
static HASHED: AtomicU64 = AtomicU64::new(0);
static UNJUDGED: AtomicU64 = AtomicU64::new(0);
static CHECKED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// A table was judged unchanged and not read.
pub(crate) fn skipped() {
    SKIPPED.fetch_add(1, Relaxed);
}

/// A table was read and hashed.
pub(crate) fn hashed() {
    HASHED.fetch_add(1, Relaxed);
}

/// With the check, a table judged unchanged: `same` is whether its records still hash as they did.
pub(crate) fn checked(same: bool) {
    CHECKED[0].fetch_add(1, Relaxed);
    if !same {
        CHECKED[1].fetch_add(1, Relaxed);
        STALE_SEEN.store(true, Relaxed);
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            tracing::warn!(
                "LEONIDA_TABLES_UNCHANGED_CHECK: a table judged unchanged had other records (a write that moved no \
                 version; said once, counted; no table is judged from now on)"
            );
        });
    }
}

/// With the frame line: tables skipped and hashed per frame, and the check's count.
pub(crate) fn line(frames: f64) {
    if !on() {
        return;
    }
    let (skipped, hashed, unjudged) = (SKIPPED.swap(0, Relaxed), HASHED.swap(0, Relaxed), UNJUDGED.swap(0, Relaxed));
    let [looked, stale] = [0, 1].map(|i| CHECKED[i].swap(0, Relaxed));
    let f = frames.max(1.0);
    tracing::info!(
        "tables unchanged (LEONIDA_TABLES_UNCHANGED), per frame: {:.1} tables skipped, {:.1} hashed ({:.1} of them not \
         judged: outside the marked heap, marked, or judging stopped); check: {:.1} checked, {} stale; judging {}",
        skipped as f64 / f,
        hashed as f64 / f,
        unjudged as f64 / f,
        looked as f64 / f,
        stale,
        if stopped() { "stopped (a write that moved no version was found)" } else { "on" }
    );
}

#[cfg(test)]
mod tests {
    use super::LastSeen;
    use crate::tablewrites::{Counters, counters_for_tests, synced_into};

    const BASE: u64 = 0x7000_0000_0000;

    /// A table of 16 slots at slot 32 of a heap at `BASE`.
    const TABLE: u64 = BASE + 32 * 32;
    const LEN: u64 = 16 * 32;

    fn moved(c: &Counters, write: impl FnOnce(&Counters)) -> bool {
        let before = c.stamp(TABLE, LEN);
        write(c);
        c.stamp(TABLE, LEN) != before
    }

    /// Each kind of write into a record of the table moves its version, and a write beside it does not.
    #[test]
    fn every_kind_of_write_moves_the_version() {
        let c = counters_for_tests();
        let record = TABLE + 5 * 32;
        // A view made by a call: 12 bytes of the record.
        assert!(moved(&c, |c| c.written(record, 12)));
        // A record copied by the title as two 16-byte halves: each half moves it.
        assert!(moved(&c, |c| c.written(record, 16)));
        assert!(moved(&c, |c| c.written(record + 16, 16)));
        // A constant written as two 8-byte words: each word moves it.
        assert!(moved(&c, |c| c.written(record, 8)));
        assert!(moved(&c, |c| c.written(record + 8, 8)));
        // `CopyDescriptors` with several ranges: each range that reaches the table moves it.
        assert!(moved(&c, |c| c.written(TABLE - 32, 64)));
        assert!(moved(&c, |c| c.written(TABLE + LEN - 32, 96)));
        // A range ending just before, and one starting just after a whole counter's span away: not.
        assert!(!moved(&c, |c| c.written(TABLE - 64, 32)));
        assert!(!moved(&c, |c| c.written(TABLE + LEN + 16 * 32, 32)));
        // A record the sync found changed (the write watch's fallback).
        assert!(moved(&c, |c| synced_into(c, BASE, 32, &[32 + 3])));
        // The patched stores' marks taken: a chunk of 128 slots moves before its mark is cleared.
        assert!(moved(&c, |c| c.written(BASE, 128 * 32)));
    }

    /// A table whose version did not move is judged unchanged and skipped; once a record of it is written it is
    /// read again; another table, another size or the other side of the root is not taken for it.
    #[test]
    fn an_unchanged_table_is_skipped() {
        let c = counters_for_tests();
        let mut seen = LastSeen::default();
        let n = (LEN / 32) as u32;
        let v = c.stamp(TABLE, LEN);
        assert_eq!(seen.get(false, 3, TABLE, n, v), None, "nothing seen yet: hashed");
        seen.put(false, 3, TABLE, n, v, 0xabcd);
        // Bound again with no write: skipped, the hash of before reused.
        assert_eq!(seen.get(false, 3, TABLE, n, c.stamp(TABLE, LEN)), Some(0xabcd));
        // A write elsewhere in the heap: still skipped.
        c.written(TABLE + LEN + 64 * 32, 32);
        assert_eq!(seen.get(false, 3, TABLE, n, c.stamp(TABLE, LEN)), Some(0xabcd));
        // Not for another slot, side, table or size.
        assert_eq!(seen.get(false, 4, TABLE, n, v), None);
        assert_eq!(seen.get(true, 3, TABLE, n, v), None);
        assert_eq!(seen.get(false, 3, TABLE + 32, n, v), None);
        assert_eq!(seen.get(false, 3, TABLE, n + 1, v), None);
        // A write into the table's last record: hashed again.
        c.written(TABLE + LEN - 8, 8);
        assert_eq!(seen.get(false, 3, TABLE, n, c.stamp(TABLE, LEN)), None);
    }

    /// Turned off and on again while the title runs (`LEONIDA_AB`): each turn starts another epoch, and a table
    /// hashed before it is hashed again after it, even at the same version.
    #[test]
    fn a_turn_of_the_switch_hashes_every_table_again() {
        use std::sync::atomic::{AtomicU8, AtomicU64, Ordering::Relaxed};
        let (last, epoch) = (AtomicU8::new(2), AtomicU64::new(0));
        super::turned(&last, &epoch, true);
        let on_first = epoch.load(Relaxed);
        let mut seen = LastSeen::default();
        seen.put_in(on_first, false, 1, TABLE, 16, 7, 0x55);
        super::turned(&last, &epoch, true);
        assert_eq!(epoch.load(Relaxed), on_first, "no turn, same epoch");
        assert_eq!(seen.get_in(epoch.load(Relaxed), false, 1, TABLE, 16, 7), Some(0x55));
        // Off: another epoch (and off, `State::tables` asks nothing of the cache).
        super::turned(&last, &epoch, false);
        assert_ne!(epoch.load(Relaxed), on_first);
        // On again: the table of before is not reused.
        super::turned(&last, &epoch, true);
        let on_again = epoch.load(Relaxed);
        assert_eq!(on_again, on_first + 2);
        assert_eq!(seen.get_in(on_again, false, 1, TABLE, 16, 7), None);
        seen.put_in(on_again, false, 1, TABLE, 16, 7, 0x66);
        assert_eq!(seen.get_in(on_again, false, 1, TABLE, 16, 7), Some(0x66));
    }

    /// A stale table found by the check stops all judging: every table is hashed from then on.
    #[test]
    fn a_stale_table_stops_judging() {
        use std::sync::atomic::Ordering::Relaxed;
        super::checked(true);
        // (The flag is the module's own; with the lever off in the tests, nothing else depends on it.)
        super::checked(false);
        assert!(super::STALE_SEEN.load(Relaxed));
        assert!(super::stopped());
        assert_eq!(super::version(TABLE, LEN), None);
    }

    /// The lever off (the tests' environment): nothing is judged, and the counters are not fed by the hooks.
    #[test]
    fn off_judges_nothing() {
        assert!(!super::on());
        assert!(!super::wanted());
        assert!(!super::check());
        let before = crate::tablewrites::stamp(TABLE, LEN);
        crate::tablewrites::title_bytes(TABLE, 32);
        crate::tablewrites::title_marked(BASE, 32, 16);
        assert_eq!(crate::tablewrites::stamp(TABLE, LEN), before);
        assert_eq!(super::version(TABLE, LEN), None);
    }
}
