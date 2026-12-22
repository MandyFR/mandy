//! The lists of the transient tables a title's list bound lately, kept by
//! their records (`LEONIDA_TRANSIENT_TABLES`, on by default): a new fill with the records of
//! one of the last 64 takes that one's list, words, places and owed work,
//! where it lies. The list before at the same root slot answers a fill whose
//! records changed little (`State::stand`); this answers draws that go back
//! and forth between a few materials. Ported from a GPL-3.0 port (see
//! docs/credits.md).

use std::sync::atomic::{AtomicU64, Ordering};

use super::stagedmemo::StagedScope;
use super::{Built, Own, Seen, records_eq_nonzero};

const TRANSIENT_SETS: usize = 32;
const TRANSIENT_MAX_ENTRIES: usize = 32;
// Bound sparse layouts too: words, at and owing grow with count, not entries.
const TRANSIENT_MAX_SLOTS: u32 = 256;
const TABLE_SHAPE: u32 = crate::tablefill::INDEX | 3 << crate::tablefill::CLASS_SHIFT;

pub(super) static TRANSIENT_TABLE_HITS: AtomicU64 = AtomicU64::new(0);
pub(super) static TRANSIENT_TABLE_MISSES: AtomicU64 = AtomicU64::new(0);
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
    let different = TRANSIENT_TABLE_DIFFERENT.swap(0, Ordering::Relaxed);
    if frames > 0.0 && hits + misses != 0 {
        tracing::info!(
            "transient tables' lists (LEONIDA_TRANSIENT_TABLES), per frame over {frames:.0} frames: {:.1} found again, \
             {:.1} built; {different} found with other words than a build",
            hits as f64 / frames,
            misses as f64 / frames,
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

#[derive(Default)]
pub(super) struct TransientTableCache {
    /// The part of the title's list, and what staged slots stand under.
    scope: Option<(u64, StagedScope)>,
    pub(super) generation: u32,
    sets: Vec<TransientSet>,
}

impl TransientTableCache {
    pub(super) fn invalidate(&mut self) {
        self.scope = None;
    }

    #[inline]
    pub(super) fn sync(&mut self, part: u64, scope: StagedScope) {
        if self.scope != Some((part, scope)) {
            self.scope = Some((part, scope));
            self.generation = self.generation.wrapping_add(1);
            if self.generation == 0 {
                self.sets.clear();
                self.generation = 1;
            }
        }
    }

    #[inline]
    pub(super) fn hash(layout: u64, count: u32, entries: &[u32], records: &[[u64; 4]]) -> u64 {
        let mut h = layout ^ u64::from(count);
        for (&entry, record) in entries.iter().zip(records) {
            for word in [u64::from(entry & TABLE_SHAPE), record[0], record[1], record[2], record[3]] {
                h = (h ^ word).wrapping_mul(0x9e37_79b9_7f4a_7c15);
            }
        }
        h ^ (h >> 32)
    }

    pub(super) fn lookup(&mut self, hash: u64, layout: u64, count: u32, entries: &[u32], records: &[[u64; 4]]) -> Option<&Built> {
        self.scope?;
        let set = self.sets.get_mut(hash as usize & (TRANSIENT_SETS - 1))?;
        for i in [set.mru, set.mru ^ 1] {
            let way = &set.ways[i];
            let b = &way.built;
            if way.generation == self.generation
                && way.hash == hash
                && b.layout == layout
                && b.count == count
                && b.entries.len() == entries.len()
                && b.records.len() == records.len()
                && b.entries.iter().zip(entries).all(|(a, b)| (a ^ b) & TABLE_SHAPE == 0)
                && b.records.iter().zip(records).all(|(a, b)| a.as_ref().is_some_and(|a| records_eq_nonzero(a, b)))
            {
                set.mru = i;
                return Some(&set.ways[i].built);
            }
        }
        None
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
