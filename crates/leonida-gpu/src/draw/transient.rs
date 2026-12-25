//! The lists of the transient tables a title's list bound lately, kept by
//! their records (`LEONIDA_TRANSIENT_TABLES`, on by default): a new fill with the records of
//! one of the last 64 takes that one's list, words, places and owed work,
//! where it lies. The list before at the same root slot answers a fill whose
//! records changed little (`State::stand`); this answers draws that go back
//! and forth between a few materials. Ported from a GPL-3.0 port (see
//! docs/credits.md).

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};

use super::stagedmemo::StagedScope;
use super::{Built, Own, Seen, records_eq_nonzero};

const TRANSIENT_SETS: usize = 32;
const TRANSIENT_MAX_ENTRIES: usize = 32;
// Bound sparse layouts too: words, at and owing grow with count, not entries.
const TRANSIENT_MAX_SLOTS: u32 = 256;
const TABLE_SHAPE: u32 = crate::tablefill::INDEX | 3 << crate::tablefill::CLASS_SHIFT;

static TRANSIENT_TABLE_HITS: AtomicU64 = AtomicU64::new(0);
static TRANSIENT_TABLE_MISSES: AtomicU64 = AtomicU64::new(0);
static TRANSIENT_TABLE_PASSED: AtomicU64 = AtomicU64::new(0);
static TRANSIENT_TABLE_DIFFERENT: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum TransientMode {
    Off,
    /// Every list is built as without the cache; a list found is compared
    /// with the one built.
    Probe,
    Reuse,
}

pub(super) fn transient_mode() -> TransientMode {
    static MODE: std::sync::OnceLock<TransientMode> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| {
        let value = std::env::var("LEONIDA_TRANSIENT_TABLES").ok();
        let mode = mode_of(value.as_deref(), cfg!(feature = "diagnostics"));
        tracing::info!(?mode, "perf: transient tables' lists found again by their records (LEONIDA_TRANSIENT_TABLES)");
        mode
    })
}

/// `diagnostics`: these builds must still run `carry_checked`, `constcheck`
/// and `shows` at every build of a list.
fn mode_of(value: Option<&str>, diagnostics: bool) -> TransientMode {
    let value = value.map(str::trim).unwrap_or("");
    if value.is_empty() {
        // The default. (Diagnostics builds would compare every list: only when asked.)
        return if diagnostics { TransientMode::Off } else { TransientMode::Reuse };
    }
    let says = |words: &[&str]| words.iter().any(|w| value.eq_ignore_ascii_case(w));
    if says(&["probe", "check"]) {
        TransientMode::Probe
    } else if !says(&["1", "on", "true", "yes"]) {
        TransientMode::Off
    } else if diagnostics {
        TransientMode::Probe
    } else {
        TransientMode::Reuse
    }
}

/// Lists found and not, a frame, with the logged report.
pub(crate) fn line(frames: f64) {
    let hits = TRANSIENT_TABLE_HITS.swap(0, Ordering::Relaxed);
    let misses = TRANSIENT_TABLE_MISSES.swap(0, Ordering::Relaxed);
    let passed = TRANSIENT_TABLE_PASSED.swap(0, Ordering::Relaxed);
    let different = TRANSIENT_TABLE_DIFFERENT.swap(0, Ordering::Relaxed);
    if frames > 0.0 && hits + misses + passed != 0 {
        tracing::info!(
            "transient tables' lists (LEONIDA_TRANSIENT_TABLES), per frame over {frames:.0} frames: {:.1} found again, \
             {:.1} looked for and built, {:.1} built without a look (LEONIDA_TRANSIENT_LEARN); {different} found with other \
             words than a build",
            hits as f64 / frames,
            misses as f64 / frames,
            passed as f64 / frames,
        );
    }
}

#[derive(Default)]
struct TransientWay {
    generation: u32,
    hash: u64,
    built: Built,
}

#[derive(Default)]
struct TransientSet {
    ways: [TransientWay; 2],
    mru: usize,
}

/// Tables of one layout looked for in vain in a row before they are no longer
/// looked for, and how many are then built without a look before the next ones
/// are looked for again. A look that finds nothing and keeps the list costs a
/// table some 0.1 us, one that finds it saves 3 to 4: looking pays from one
/// found in 30 or 40 on, and a layout with as many is rarely 64 in vain.
const TRIES: u16 = 64;
const PASSED: u16 = 448;
const LAYOUTS: usize = 256;

/// What a thread knows of the tables of a layout ([`worth`]).
#[derive(Clone, Copy)]
struct Learnt {
    layout: u64,
    /// In vain in a row; from [`TRIES`] on, how many were built without a
    /// look since.
    vain: u16,
}

thread_local! {
    /// By layout (as many as the title has root signatures: some hundreds;
    /// two at one place put each other out). Plain data: nothing to drop.
    static LEARNT: [Cell<Learnt>; LAYOUTS] = const { [const { Cell::new(Learnt { layout: 0, vain: 0 }) }; LAYOUTS] };
}

fn learnt_at(layout: u64) -> usize {
    (layout.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 56) as usize
}

/// Whether a table of `layout` is looked for (`LEONIDA_TRANSIENT_LEARN`): most
/// layouts' tables are never bound twice alike within a list.
#[inline]
pub(super) fn worth(layout: u64) -> bool {
    LEARNT.with(|l| {
        let at = &l[learnt_at(layout)];
        let mut known = at.get();
        if known.layout != layout {
            at.set(Learnt { layout, vain: 0 });
            return true;
        }
        if known.vain < TRIES {
            return true;
        }
        known.vain += 1;
        let again = known.vain > TRIES + PASSED;
        if again {
            known.vain = 0;
        }
        at.set(known);
        again
    })
}

/// A table of `layout` was looked for: whether it was `found`.
#[inline]
pub(super) fn looked(layout: u64, found: bool) {
    LEARNT.with(|l| {
        let at = &l[learnt_at(layout)];
        let vain = if found { 0 } else { (at.get().vain + 1).min(TRIES) };
        at.set(Learnt { layout, vain });
    });
}

#[derive(Default)]
pub(super) struct TransientTableCache {
    /// The part of the title's list, and what staged slots stand under.
    scope: Option<(u64, StagedScope)>,
    pub(super) generation: u32,
    sets: Vec<TransientSet>,
    /// Tables found, not found, not looked for since they were last told
    /// ([`TransientTableCache::tell`]).
    counts: [u32; 3],
}

impl TransientTableCache {
    pub(super) fn invalidate(&mut self) {
        self.scope = None;
        self.tell();
    }

    /// Adds what this list counted to the totals: at a list's end, not at each
    /// table, whose count every recording thread would pass on to the next.
    fn tell(&mut self) {
        for (n, total) in std::mem::take(&mut self.counts).into_iter().zip([
            &TRANSIENT_TABLE_HITS,
            &TRANSIENT_TABLE_MISSES,
            &TRANSIENT_TABLE_PASSED,
        ]) {
            if n != 0 {
                total.fetch_add(n.into(), Ordering::Relaxed);
            }
        }
    }

    /// Whether a table of `layout` is looked for ([`worth`]), or built without.
    #[inline]
    pub(super) fn worth(&mut self, layout: u64) -> bool {
        let worth = worth(layout);
        self.counts[2] += u32::from(!worth);
        worth
    }

    #[inline]
    pub(super) fn sync(&mut self, part: u64, scope: StagedScope) {
        if self.scope != Some((part, scope)) {
            if self.scope.is_none_or(|(_, before)| before.list_id != scope.list_id) {
                self.tell();
            }
            self.scope = Some((part, scope));
            self.generation = self.generation.wrapping_add(1);
            if self.generation == 0 {
                self.sets.clear();
                self.generation = 1;
            }
        }
    }

    /// Where a table is kept. The records are mixed apart, 16 bytes a
    /// multiplication, and joined in order: one word after the other, each
    /// waited for the multiplication of the one before, 95 times for a table of
    /// 19 entries. (A hash two tables share costs a comparison: the table found
    /// is compared whole.)
    #[inline]
    pub(super) fn hash(layout: u64, count: u32, entries: &[u32], records: &[[u64; 4]]) -> u64 {
        const K: [u64; 4] = [0x9e37_79b9_7f4a_7c15, 0xa076_1d64_78bd_642f, 0xe703_7ed1_a0b4_28db, 0x8ebc_6af0_9c88_c6e3];
        let fold = |a: u64, b: u64| {
            let both = u128::from(a) * u128::from(b);
            both as u64 ^ (both >> 64) as u64
        };
        let mut h = layout ^ u64::from(count);
        for (&entry, r) in entries.iter().zip(records) {
            let shape = u64::from(entry & TABLE_SHAPE) << 32;
            let mixed = fold(r[0] ^ K[0] ^ shape, r[1] ^ K[1]) ^ fold(r[2] ^ K[2], r[3] ^ K[3]).rotate_left(17);
            h = h.rotate_left(23).wrapping_add(mixed);
        }
        let h = h.wrapping_mul(K[0]);
        h ^ (h >> 32)
    }

    /// The list kept of a table with these records, if there is one; counted,
    /// and learnt of the layout ([`worth`]).
    pub(super) fn lookup(&mut self, hash: u64, layout: u64, count: u32, entries: &[u32], records: &[[u64; 4]]) -> Option<&Built> {
        let found = self.find(hash, layout, count, entries, records);
        self.counts[usize::from(found.is_none())] += 1;
        looked(layout, found.is_some());
        let set = self.sets.get_mut(hash as usize & (TRANSIENT_SETS - 1))?;
        set.mru = found?;
        Some(&set.ways[set.mru].built)
    }

    fn find(&self, hash: u64, layout: u64, count: u32, entries: &[u32], records: &[[u64; 4]]) -> Option<usize> {
        self.scope?;
        let set = self.sets.get(hash as usize & (TRANSIENT_SETS - 1))?;
        [set.mru, set.mru ^ 1].into_iter().find(|&i| {
            let way = &set.ways[i];
            let b = &way.built;
            way.generation == self.generation
                && way.hash == hash
                && b.layout == layout
                && b.count == count
                && b.entries.len() == entries.len()
                && b.records.len() == records.len()
                && b.entries.iter().zip(entries).all(|(a, b)| (a ^ b) & TABLE_SHAPE == 0)
                && b.records.iter().zip(records).all(|(a, b)| a.as_ref().is_some_and(|a| records_eq_nonzero(a, b)))
        })
    }

    pub(super) fn remember(&mut self, hash: u64, built: &Built, region: (u32, u32), null: u32, seen: &Seen) {
        if self.scope.is_none() || !built.cacheable_transient(region, null, seen) {
            return;
        }
        if self.sets.is_empty() {
            self.sets.resize_with(TRANSIENT_SETS, TransientSet::default);
        }
        let set = &mut self.sets[hash as usize & (TRANSIENT_SETS - 1)];
        set.mru ^= 1;
        let way = &mut set.ways[set.mru];
        way.built.copy_standing(built);
        way.generation = self.generation;
        way.hash = hash;
    }
}

/// Whether a table of `count` slots with these entries is looked for.
#[inline]
pub(super) fn looked_for(count: u32, entries: usize) -> bool {
    count <= TRANSIENT_MAX_SLOTS && (1..=TRANSIENT_MAX_ENTRIES).contains(&entries)
}

/// [`TransientMode::Probe`]: the list found for a fill against the one built
/// for it, word for word. A slot of a set of views of per-frame memory that
/// ended counts too: the two show the same view. The first are said.
pub(super) fn compare(found: &[u32], built: &[u32]) {
    if found == built {
        return;
    }
    if TRANSIENT_TABLE_DIFFERENT.fetch_add(1, Ordering::Relaxed) < 8 {
        let at = found.iter().zip(built).position(|(a, b)| a != b);
        tracing::warn!(?at, found = found.len(), built = built.len(), "transient tables: a list found has other words than a build");
    }
}

impl Built {
    fn cacheable_transient(&self, (base, slots): (u32, u32), null: u32, seen: &Seen) -> bool {
        self.made
            && self.layout != 0
            && looked_for(self.count, self.entries.len())
            && self.entries.len() == self.records.len()
            && self.entries.iter().enumerate().all(|(i, &e)| {
                let k = (e & crate::tablefill::INDEX) as usize;
                let word = self.words[k];
                // Duplicate indices cannot represent independent owed work.
                if self.at[k] as usize != i + 1 || self.records[i].is_none_or(|r| r == [0; 4]) || word == null {
                    return false;
                }
                match Own::of(e) {
                    Own::None => {
                        crate::descriptor::stage::numbered_in(base, slots, word).is_some_and(|n| seen.named.test(n))
                    }
                    // Only fed bytes and in-place constants. Constants::At may
                    // require a fresh shadow refresh, card snapshot or deferred
                    // fill even within one list.
                    Own::Place => word & leonida_shader::emit::CONSTANTS_IN_HEAP != 0,
                    Own::View | Own::Refused => false,
                }
            })
    }

    /// `src`'s list, as it stands. Retain vector room in both directions.
    /// Scratch from a previous carry (particularly found) must never suppress
    /// work on a cache hit.
    pub(super) fn copy_standing(&mut self, src: &Self) {
        self.made = true;
        self.prior = false;
        self.found.clear();
        (self.part, self.list, self.live, self.heap, self.writes) = (src.part, src.list, src.live, src.heap, 0);
        (self.counts, self.count, self.layout) = (src.counts, src.count, src.layout);
        (self.owed, self.chunk, self.offset, self.plain) = (src.owed, src.chunk, src.offset, src.plain);
        self.entries.clone_from(&src.entries);
        self.records.clone_from(&src.records);
        self.owing.clone_from(&src.owing);
        self.at.clone_from(&src.at);
        self.words.clone_from(&src.words);
        self.sizes.clone_from(&src.sizes);
        self.bytes.clone_from(&src.bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Counts, LASTS_SHIFT, Lasts, OWED, OWN_SHIFT, State};
    use super::*;

    fn transient_fixture() -> (Built, Seen, StagedScope) {
        let scope = StagedScope { heap_key: 1, list_id: 2, live_serial: 3, moved: 4, seq: 5 };
        let mut seen = Seen::default();
        seen.named.set(0);
        seen.named.set(1);
        let mut built = Built {
            made: true,
            layout: 100,
            count: 2,
            chunk: 7,
            offset: 128,
            heap: 1,
            list: 2,
            live: 3,
            counts: Counts { moved: 4, ..Default::default() },
            entries: vec![
                ((Lasts::List as u32) << LASTS_SHIFT) | (crate::tablefill::SRV << crate::tablefill::CLASS_SHIFT),
                1 | (crate::tablefill::SRV << crate::tablefill::CLASS_SHIFT),
            ],
            records: vec![Some([1, 2, 3, 4]), Some([5, 6, 7, 8])],
            words: vec![10, 11],
            at: vec![1, 2],
            ..Default::default()
        };
        built.owe();
        (built, seen, scope)
    }

    fn records(b: &Built) -> Vec<[u64; 4]> {
        b.records.iter().map(|r| r.unwrap_or_default()).collect()
    }

    #[test]
    fn the_switch_reads() {
        for v in [Some("0"), Some("off"), Some("no")] {
            assert_eq!(mode_of(v, false), TransientMode::Off);
            assert_eq!(mode_of(v, true), TransientMode::Off);
        }
        for v in [None, Some(""), Some(" ")] {
            assert_eq!(mode_of(v, false), TransientMode::Reuse, "the default");
            assert_eq!(mode_of(v, true), TransientMode::Off);
        }
        assert_eq!(mode_of(Some(" 1 "), false), TransientMode::Reuse);
        assert_eq!(mode_of(Some("1"), true), TransientMode::Probe);
        assert_eq!(mode_of(Some("Probe"), false), TransientMode::Probe);
        assert_eq!(mode_of(Some("check"), false), TransientMode::Probe);
    }

    #[test]
    fn transient_alternating_collision_chain_requires_exact_records_and_shape() {
        let (a, seen, scope) = transient_fixture();
        let mut cache = TransientTableCache::default();
        cache.sync(0, scope);
        let h = TransientTableCache::hash(a.layout, a.count, &a.entries, &records(&a));
        let mut b = Built::default();
        b.copy_standing(&a);
        b.offset = 256;
        b.records[1].as_mut().unwrap()[3] ^= 1;
        let find = |cache: &mut TransientTableCache, built: &Built| {
            cache.lookup(h, built.layout, built.count, &built.entries, &records(built)).map(|b| b.offset)
        };
        cache.remember(h, &a, (10, 2), 99, &seen);
        assert_eq!(find(&mut cache, &b), None);
        cache.remember(h, &b, (10, 2), 99, &seen); // force a full hash collision
        assert_eq!(find(&mut cache, &a), Some(128));
        assert_eq!(find(&mut cache, &b), Some(256));
        let mut other = Built::default();
        other.copy_standing(&a);
        other.entries[0] ^= 1 << crate::tablefill::CLASS_SHIFT;
        assert_eq!(find(&mut cache, &other), None);
        other.copy_standing(&a);
        other.records[0] = Some([0; 4]);
        assert_eq!(find(&mut cache, &other), None);
        other.copy_standing(&a);
        other.count += 1;
        assert_eq!(find(&mut cache, &other), None);
        other.count -= 1;
        other.layout += 1;
        assert_eq!(find(&mut cache, &other), None);
        assert_eq!(find(&mut cache, &a), Some(128));
        cache.remember(h, &other, (10, 2), 99, &seen);
        assert_eq!(find(&mut cache, &b), None); // LRU
        assert_eq!(find(&mut cache, &a), Some(128));
    }

    #[test]
    fn transient_scope_never_reuses_released_placements() {
        let (a, seen, scope) = transient_fixture();
        let mut state = State::default();
        let prime = |cache: &mut TransientTableCache| {
            cache.sync(0, scope);
            cache.remember(3, &a, (10, 2), 99, &seen);
        };
        let hits = |cache: &mut TransientTableCache| {
            cache.lookup(3, a.layout, a.count, &a.entries, &records(&a)).is_some()
        };
        for (part, changed) in [
            (1, scope),
            (0, StagedScope { heap_key: 7, ..scope }),
            (0, StagedScope { list_id: 7, ..scope }),
            (0, StagedScope { live_serial: 7, ..scope }),
            (0, StagedScope { moved: 7, ..scope }),
            (0, StagedScope { seq: 7, ..scope }),
        ] {
            let cache = &mut state.transient_tables;
            prime(cache);
            assert!(hits(cache));
            cache.sync(part, changed);
            assert!(!hits(cache));
            cache.sync(0, scope);
            assert!(!hits(cache));
        }
        for reset in [State::tables_done, State::clear] {
            prime(&mut state.transient_tables);
            reset(&mut state);
            state.transient_tables.sync(0, scope);
            assert!(!hits(&mut state.transient_tables));
        }
        prime(&mut state.transient_tables);
        state.transient_tables.generation = u32::MAX;
        state.transient_tables.sync(1, scope);
        assert!(state.transient_tables.sets.is_empty());
    }

    #[test]
    fn transient_rejects_null_refused_temporary_and_snapshot_entries() {
        let (mut b, mut seen, _) = transient_fixture();
        let eligible = |b: &Built, seen: &Seen| b.cacheable_transient((10, 2), 99, seen);
        assert!(eligible(&b, &seen));
        for own in [Own::Refused, Own::View, Own::Place] {
            b.entries[0] = (own as u32) << OWN_SHIFT;
            assert!(!eligible(&b, &seen)); // includes Constants::At
        }
        b.words[0] = leonida_shader::emit::CONSTANTS_IN_HEAP | 42;
        assert!(eligible(&b, &seen));
        b.entries[0] = 0;
        b.words[0] = 99;
        assert!(!eligible(&b, &seen));
        b.words[0] = 10;
        b.records[0] = Some([0; 4]);
        assert!(!eligible(&b, &seen));
        b.records[0] = None;
        assert!(!eligible(&b, &seen));
        b.records[0] = Some([1; 4]);
        b.count = TRANSIENT_MAX_SLOTS + 1;
        assert!(!eligible(&b, &seen));
        b.count = 2;
        seen.named.clear();
        assert!(!eligible(&b, &seen));
    }

    /// A layout whose tables are never found is soon built without a look,
    /// looked for again now and then, and always once one of its tables was
    /// found; other layouts do not mind.
    #[test]
    fn a_layout_never_found_is_looked_for_now_and_then() {
        // (A thread of its own: what is learnt is the thread's.)
        std::thread::spawn(|| {
            let (never, often) = (0x1234_5670, 0x7777_0010);
            assert_ne!(learnt_at(never), learnt_at(often));
            let mut looks = Vec::new();
            for n in 0..u32::from(3 * (TRIES + PASSED)) {
                if worth(never) {
                    looks.push(n);
                    looked(never, false);
                }
                assert!(worth(often), "one in {TRIES} found: looked for each time");
                looked(often, n % u32::from(TRIES) == 0);
            }
            let round = u32::from(TRIES + PASSED);
            assert!(looks[..usize::from(TRIES)].iter().zip(0..).all(|(&a, b)| a == b));
            assert_eq!(looks[usize::from(TRIES)], round, "then {PASSED} without a look");
            assert!(looks.len() <= 3 * usize::from(TRIES) + 3, "{}", looks.len());
            // Found at a look: looked for from then on.
            while !worth(never) {}
            looked(never, true);
            for _ in 1..TRIES {
                assert!(worth(never));
                looked(never, false);
            }
            assert!(worth(never));
            // Another layout at the same place begins anew, whatever was learnt of the one before.
            let other = (0u64..).map(|n| n << 4).find(|&l| l != never && learnt_at(l) == learnt_at(never)).unwrap();
            looked(never, false);
            assert!(!worth(never), "in vain {TRIES} times again");
            assert!(worth(other), "another layout, never looked for");
            assert!(worth(never), "which took the place of what was known of it");
        })
        .join()
        .unwrap();
    }

    /// The hash tells apart what a table is told by: the layout, the count,
    /// each word of each record, each entry's place and class, the order; not
    /// the bits of an entry that say what is owed.
    #[test]
    fn a_tables_hash_goes_by_all_it_is_told_by() {
        let entries: Vec<u32> = (0..19).map(|k| k * 3 | (k % 3) << crate::tablefill::CLASS_SHIFT).collect();
        let records: Vec<[u64; 4]> = (0..19u64).map(|k| [0x4549_5676, k << 32 | 7, 0, k % 2]).collect();
        let base = TransientTableCache::hash(5, 64, &entries, &records);
        let mut seen = std::collections::HashSet::from([base]);
        let mut fresh = |h: u64| assert!(seen.insert(h));
        fresh(TransientTableCache::hash(6, 64, &entries, &records));
        fresh(TransientTableCache::hash(5, 65, &entries, &records));
        for i in 0..entries.len() {
            for bit in (0..64).step_by(3) {
                for word in 0..4 {
                    let mut other = records.clone();
                    other[i][word] ^= 1 << bit;
                    fresh(TransientTableCache::hash(5, 64, &entries, &other));
                }
            }
            let mut other = entries.clone();
            other[i] ^= 1;
            fresh(TransientTableCache::hash(5, 64, &other, &records));
            other[i] = entries[i] | OWED | 3 << OWN_SHIFT;
            assert_eq!(TransientTableCache::hash(5, 64, &other, &records), base);
        }
        for i in 1..entries.len() {
            let mut other = records.clone();
            other.swap(i - 1, i);
            fresh(TransientTableCache::hash(5, 64, &entries, &other));
        }
    }

    /// What the cache costs a table it does not have and saves one it has,
    /// with tables as a driving scene's lighting binds them (19 entries of 64
    /// slots, in 300 different tables).
    /// `cargo test --release -p leonida-gpu --lib transient::tests::bench -- --ignored --nocapture`
    #[test]
    #[ignore = "micro-bench"]
    fn bench_a_table_not_kept_and_one_kept() {
        use std::hint::black_box;
        use std::time::Instant;
        const ENTRIES: usize = 19;
        const COUNT: u32 = 64;
        const TABLES: usize = 300;
        let scope = StagedScope { heap_key: 1, list_id: 2, live_serial: 3, moved: 4, seq: 0 };
        let mut seen = Seen::default();
        (0..4096).for_each(|n| seen.named.set(n));
        let tables: Vec<Built> = (0..TABLES)
            .map(|t| {
                let mut b = Built {
                    made: true,
                    layout: 100,
                    count: COUNT,
                    chunk: 7,
                    offset: 256 * t as u64,
                    heap: 1,
                    list: 2,
                    live: 3,
                    counts: Counts { moved: 4, ..Default::default() },
                    entries: (0..ENTRIES as u32).map(|k| k * 3 | (crate::tablefill::SRV << crate::tablefill::CLASS_SHIFT)).collect(),
                    records: (0..ENTRIES).map(|k| Some([1, (t * ENTRIES + k) as u64, 3, 4])).collect(),
                    words: vec![0; COUNT as usize],
                    sizes: vec![0; COUNT as usize],
                    at: vec![0; COUNT as usize],
                    ..Default::default()
                };
                for k in 0..ENTRIES {
                    b.words[k * 3] = 10 + ((t * ENTRIES + k) % 4096) as u32;
                    b.at[k * 3] = k as u16 + 1;
                }
                b.owe();
                b
            })
            .collect();
        let read: Vec<Vec<[u64; 4]>> = tables.iter().map(records).collect();
        let mut out = Built::default();
        // (`distinct` tables in turn: more than the cache holds, or few.)
        let mut run = |distinct: usize| {
            let mut cache = TransientTableCache::default();
            let (mut best, mut hits) = (f64::MAX, 0);
            for _ in 0..200 {
                hits = 0;
                let began = Instant::now();
                for n in 0..TABLES {
                    let (b, r) = (&tables[n % distinct], &read[n % distinct]);
                    cache.sync(0, scope);
                    let hash = TransientTableCache::hash(b.layout, b.count, &b.entries, r);
                    match cache.lookup(hash, b.layout, b.count, &b.entries, r) {
                        Some(kept) => {
                            hits += 1;
                            out.copy_standing(kept);
                        }
                        None => cache.remember(hash, b, (10, 4096), 99, &seen),
                    }
                    black_box(&out);
                }
                best = best.min(began.elapsed().as_nanos() as f64 / TABLES as f64);
            }
            (best, hits)
        };
        let (kept, most) = run(16);
        let (not_kept, none) = run(TABLES);
        // (Built without a look, as the tables of a layout never found.)
        let mut passed = f64::MAX;
        for _ in 0..200 {
            let began = Instant::now();
            for n in 0..TABLES as u64 {
                let layout = 0x1000 + (n % 40) * 0x40;
                if worth(layout) {
                    looked(layout, false);
                }
            }
            passed = passed.min(began.elapsed().as_nanos() as f64 / TABLES as f64);
        }
        println!("transient tables: {passed:.1} ns a table of a layout never found");
        println!("transient tables: {not_kept:.0} ns a table not kept ({none} hits), {kept:.0} ns a table kept ({most} hits)");
    }

    #[test]
    fn transient_hit_keeps_owed_reads_and_drops_the_scratch() {
        let (mut a, ..) = transient_fixture();
        a.entries[1] |= OWED;
        a.owe();
        let mut hit = Built::default();
        hit.found.push(3);
        hit.copy_standing(&a);
        assert!(hit.found.is_empty());
        assert_eq!((hit.chunk, hit.offset, hit.owed), (7, 128, 1));
        assert!(hit.owes(1) && !hit.owes(0));
        assert!(hit.counts == a.counts);
    }
}
