//! A table entry's staged slot, kept by its record for the live list
//! (`LEONIDA_STAGED_MEMO`): 512 entries of 16 bytes, looked at before
//! `stage::quick`, whose answer is a check of the record's carried words and
//! a load from a table as large as the title's views. Ported from a GPL-3.0
//! port (see docs/credits.md).

use std::sync::atomic::{AtomicU64, Ordering};

use super::{Lasts, Seen};

static STAGED_MEMO_HITS: AtomicU64 = AtomicU64::new(0);
static STAGED_MEMO_MISSES: AtomicU64 = AtomicU64::new(0);

/// Answers the memo gave and did not, a frame, with the logged report
/// (counted in diagnostics builds only).
pub(crate) fn line(frames: f64) {
    crate::list::rooms::line(frames);
    crate::list::notes::line(frames);
    let hits = STAGED_MEMO_HITS.swap(0, Ordering::Relaxed);
    let misses = STAGED_MEMO_MISSES.swap(0, Ordering::Relaxed);
    if frames > 0.0 && hits + misses != 0 {
        tracing::info!(
            "staged slots kept by record (LEONIDA_STAGED_MEMO), per frame over {frames:.0} frames: {:.1} found, {:.1} not",
            hits as f64 / frames,
            misses as f64 / frames,
        );
    }
}

const STAGED_MEMO_LEN: usize = 512;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(super) struct StagedMemoEntry {
    pub(super) key: u64,
    pub(super) slot: u32,
    epoch: u16,
    flags: u16,
}

const _: () = assert!(size_of::<StagedMemoEntry>() == 16);

impl StagedMemoEntry {
    #[inline]
    pub(super) fn texture(self) -> bool {
        self.flags & 1 != 0
    }
}

/// How many entries [`StagedMemo::ahead`] looks ahead: the look of three takes
/// about as long as memory does to answer.
const AHEAD: usize = 3;

/// What an answer stands under: the view heap, the host list, the state's
/// live serial, the count of staged slots moved (`stage::moved`), and what
/// [`told`] gives.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct StagedScope {
    pub(super) heap_key: usize,
    pub(super) list_id: u64,
    pub(super) live_serial: u64,
    pub(super) moved: u64,
    pub(super) seq: u64,
}

/// [`StagedScope::seq`]: 0, or with `LEONIDA_TABLES_KEPT_STREAMING=0` the
/// count of changes told (`stage::seq`).
///
/// `stage::moved` is enough: every change told that ends a staged slot's
/// answer is counted there too, and while that count stands a record's slot is
/// the one it was (`stage::changed`; a table's list that stands goes by it
/// alone, `State::stand`). The changes told are those of every host copy and
/// every streamed texture, whether a list named its slot or not, and each
/// emptied what every recording thread had kept.
#[inline]
pub(super) fn told() -> u64 {
    if crate::perf_flags::tables_kept_streaming() { 0 } else { crate::descriptor::stage::seq() }
}

/// Live pins the descriptor, even after its frame set ends or an idle shared
/// view leaves its shard. Never retain a Taken pointer or a readability
/// decision here.
pub(super) struct StagedMemo {
    /// Empty while the switch is off.
    pub(super) entries: Vec<StagedMemoEntry>,
    pub(super) epoch: u16,
    scope: StagedScope,
}

impl Default for StagedMemo {
    fn default() -> Self {
        Self::with(crate::perf_flags::staged_memo())
    }
}

impl StagedMemo {
    pub(super) fn with(on: bool) -> Self {
        Self {
            entries: vec![StagedMemoEntry::default(); if on { STAGED_MEMO_LEN } else { 0 }],
            epoch: 1,
            scope: StagedScope::default(),
        }
    }

    #[inline]
    pub(super) fn enabled(&self) -> bool {
        !self.entries.is_empty()
    }

    #[inline]
    pub(super) fn sync(&mut self, scope: StagedScope) {
        if self.scope != scope {
            self.scope = scope;
            self.epoch = self.epoch.wrapping_add(1);
            if self.epoch == 0 {
                self.entries.fill(StagedMemoEntry::default());
                self.epoch = 1;
            }
        }
    }

    #[inline]
    pub(super) fn key(r: &crate::descriptor::Record) -> u64 {
        (u64::from(r.generation) << 32) | u64::from(r.i)
    }

    #[inline]
    pub(super) fn index(key: u64) -> usize {
        (key.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> (64 - STAGED_MEMO_LEN.ilog2())) as usize
    }

    /// While a table's list is built from its `records`, at the `i`th: asks the
    /// processor for what the one [`AHEAD`] further on is looked up in, its place
    /// here and its entry in the table of all views. By the record read
    /// already; nothing else is read, and nothing changes. (After a GPL-3.0
    /// port, see docs/credits.md.)
    #[inline]
    pub(super) fn ahead(&self, records: &[[u64; 4]], i: usize) {
        let Some(r) = records.get(i + AHEAD).and_then(|&words| crate::descriptor::staged_from_words(words)) else { return };
        #[cfg(target_arch = "x86_64")]
        if let Some(entry) = self.entries.get(Self::index(Self::key(&r))) {
            use std::arch::x86_64::{_MM_HINT_T0, _mm_prefetch};
            // SAFETY: a hint, which never faults, of an element of the memo.
            unsafe { _mm_prefetch::<_MM_HINT_T0>(std::ptr::from_ref(entry).cast()) };
        }
        crate::descriptor::stage::prefetch(&r);
    }

    #[inline]
    pub(super) fn insert(&mut self, key: u64, slot: u32, texture: bool) {
        if self.enabled() && key != 0 {
            self.entries[Self::index(key)] = StagedMemoEntry { key, slot, epoch: self.epoch, flags: u16::from(texture) };
        }
    }

    /// For a read of the entry whose word is `word` already.
    #[inline]
    pub(super) fn read_again(
        &self,
        key: u64,
        region: (u32, u32),
        word: u32,
        seen: &mut Seen,
        ready: impl FnOnce(&mut Seen, usize, bool) -> Option<Lasts>,
    ) -> Option<(bool, Lasts)> {
        let (entry, lasts) = self.repeat(key, region, seen, true, ready)?;
        (entry.slot == word).then_some((entry.texture(), lasts?))
    }

    /// The slot kept for `key`, if the list named it and it is ready for the
    /// use (or the stage does not read it: then with no answer how long).
    #[inline]
    pub(super) fn repeat(
        &self,
        key: u64,
        (base, slots): (u32, u32),
        seen: &mut Seen,
        read: bool,
        ready: impl FnOnce(&mut Seen, usize, bool) -> Option<Lasts>,
    ) -> Option<(StagedMemoEntry, Option<Lasts>)> {
        let e = *self.entries.get(Self::index(key))?;
        let result = if key != 0
            && e.epoch == self.epoch
            && e.key == key
            && let Some(n) = crate::descriptor::stage::numbered_in(base, slots, e.slot)
            && seen.named.test(n)
        {
            let lasts = ready(seen, n, e.texture());
            (lasts.is_some() || !read).then_some((e, lasts))
        } else {
            None
        };
        if cfg!(feature = "diagnostics") {
            let counter = if result.is_some() { &STAGED_MEMO_HITS } else { &STAGED_MEMO_MISSES };
            counter.fetch_add(1, Ordering::Relaxed);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::descriptor::Record;
    use leonida_shader::ResourceType;

    #[test]
    fn staged_memo_invalidates_on_scope_changes_and_epoch_wrap() {
        let mut memo = StagedMemo::with(true);
        let scope = StagedScope { heap_key: 1, list_id: 2, live_serial: 3, moved: 4, seq: 5 };
        let mut seen = Seen::default();
        seen.named.set(2);
        let key = StagedMemo::key(&Record { generation: 3, i: 11, carried: [0; 5] });
        assert_eq!(key, (3 << 32) | 11);
        let mut hit = |memo: &StagedMemo, key, region| {
            memo.repeat(key, region, &mut seen, true, |_, n, texture| {
                assert_eq!(n, 2);
                assert!(!texture);
                Some(Lasts::Counts)
            })
            .map(|(e, _)| e.slot)
        };
        for changed in [
            StagedScope { heap_key: 7, ..scope },
            StagedScope { list_id: 7, ..scope },
            StagedScope { live_serial: 7, ..scope },
            StagedScope { moved: 7, ..scope },
            StagedScope { seq: 7, ..scope },
        ] {
            memo.sync(scope);
            memo.insert(key, 12, false);
            memo.sync(scope);
            assert_eq!(hit(&memo, key, (10, 3)), Some(12));
            assert_eq!(hit(&memo, key, (10, 2)), None);
            assert_eq!(hit(&memo, key, (13, 3)), None);
            memo.sync(changed);
            assert_eq!(hit(&memo, key, (10, 3)), None);
            assert_eq!(memo.entries[StagedMemo::index(key)].key, key);
        }
        memo.epoch = 1;
        memo.insert(key, 12, false);
        memo.epoch = u16::MAX;
        memo.sync(scope);
        assert_eq!(memo.epoch, 1);
        assert_eq!(hit(&memo, key, (10, 3)), None);
        memo.insert(0, 12, false);
        assert_eq!(hit(&memo, 0, (10, 3)), None);
        let collision = (1..).find(|&k| StagedMemo::index(k) == StagedMemo::index(key)).unwrap();
        memo.insert(collision, 12, false);
        assert_eq!(hit(&memo, key, (10, 3)), None);
    }

    /// What a list keeps by record is under the count of slots moved, whatever
    /// changes are told (`LEONIDA_TABLES_KEPT_STREAMING`), or under both.
    #[test]
    fn a_change_of_no_slot_named_leaves_what_is_kept() {
        use crate::descriptor::stage;
        let scope = |moved| StagedScope { heap_key: 1, list_id: 2, live_serial: 3, moved, seq: told() };
        let mut memo = StagedMemo::with(true);
        let mut seen = Seen::default();
        seen.named.set(2);
        memo.sync(scope(4));
        memo.insert(42, 12, false);
        let before = stage::seq();
        // (Memory no view of a test names.)
        stage::changed(0x7FFF_0000_0000, 0x7FFF_0000_1000);
        assert!(stage::seq() > before);
        let mut kept = |moved| {
            memo.sync(scope(moved));
            memo.repeat(42, (10, 4), &mut seen, true, |_, _, _| Some(Lasts::Counts)).is_some()
        };
        assert_eq!(kept(4), crate::perf_flags::tables_kept_streaming());
        assert!(!kept(5), "a slot moved");
    }

    /// A record of table entry `i`, as the title's slots hold it.
    fn record_of(i: u32) -> [u64; 4] {
        let words = [crate::descriptor::VIEW_TAG, i, 5, 0, 0, 0, 0, 0];
        // SAFETY: eight u32s and four u64s have identical size and validity.
        unsafe { std::mem::transmute::<[u32; 8], [u64; 4]>(words) }
    }

    #[test]
    fn looking_ahead_changes_nothing_and_stops_at_the_end() {
        let records = [[0; 4], record_of(3), record_of(u32::MAX), [u64::MAX; 4], record_of(3)];
        for on in [true, false] {
            let mut memo = StagedMemo::with(on);
            memo.insert(5 << 32 | 3, 12, false);
            let before: Vec<(u64, u32, u16)> = memo.entries.iter().map(|e| (e.key, e.slot, e.epoch)).collect();
            for len in 0..=records.len() {
                (0..=len).for_each(|i| memo.ahead(&records[..len], i));
            }
            assert!(memo.entries.iter().map(|e| (e.key, e.slot, e.epoch)).eq(before));
        }
    }

    /// The looks of a table's entries among as many views as a driving scene has.
    /// `cargo test --release -p leonida-gpu --lib bench_looking_ahead -- --ignored --nocapture`
    #[test]
    #[ignore = "micro-bench"]
    fn bench_looking_ahead() {
        const VIEWS: u32 = 80_000;
        const TABLE: usize = 19;
        const TABLES: usize = 8_000;
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 8) as u32
        };
        crate::descriptor::stage::make_pages(VIEWS);
        let tables: Vec<Vec<[u64; 4]>> = (0..TABLES).map(|_| (0..TABLE).map(|_| record_of(next() % VIEWS)).collect()).collect();
        let memo = StagedMemo::with(true);
        for ahead in [false, true, false, true] {
            let mut best = f64::MAX;
            for _ in 0..30 {
                let began = std::time::Instant::now();
                let mut found = 0;
                for records in &tables {
                    for (i, &words) in records.iter().enumerate() {
                        if ahead {
                            memo.ahead(records, i);
                        }
                        let r = crate::descriptor::staged_from_words(words).unwrap();
                        let key = StagedMemo::key(&r);
                        found += u32::from(memo.entries[StagedMemo::index(key)].key == key);
                        found += u32::from(crate::descriptor::stage::quick(&r).is_some());
                    }
                }
                std::hint::black_box(found);
                best = best.min(began.elapsed().as_nanos() as f64 / TABLES as f64);
            }
            println!("looking ahead {ahead}: {best:.0} ns for a table of {TABLE} entries");
        }
    }

    #[test]
    fn staged_memo_off_answers_nothing() {
        let mut memo = StagedMemo::with(false);
        memo.insert(42, 12, false);
        let mut seen = Seen::default();
        seen.named.set(2);
        assert!(memo.repeat(42, (10, 4), &mut seen, false, |_, _, _| unreachable!()).is_none());
    }

    #[test]
    fn staged_memo_respects_seen_ready_and_does_not_skip_readable() {
        let mut memo = StagedMemo::with(true);
        let mut seen = Seen::default();
        let mut readable_calls = 0;
        let mut bind = |memo: &StagedMemo, seen: &mut Seen, kind, read, invalidate| {
            let result = memo.repeat(42, (10, 4), seen, read, |seen, n, texture| {
                seen.ready_with(n, kind, texture, |seen| {
                    if invalidate {
                        seen.empty_list_bits();
                    }
                })
            });
            if result.is_none() && read {
                readable_calls += 1;
            }
            result.map(|(_, lasts)| lasts.map(|l| l as u32))
        };
        let (counts, opening) = (Lasts::Counts as u32, Lasts::Opening as u32);
        memo.insert(42, 12, true);
        seen.texture.set(2);
        assert_eq!(bind(&memo, &mut seen, ResourceType::Srv, true, false), None); // unnamed
        seen.named.set(2);
        assert_eq!(bind(&memo, &mut seen, ResourceType::Srv, true, false), Some(Some(counts)));
        assert_eq!(bind(&memo, &mut seen, ResourceType::Uav, true, false), None);
        assert_eq!(bind(&memo, &mut seen, ResourceType::Srv, true, true), None);
        assert_eq!(bind(&memo, &mut seen, ResourceType::Srv, false, false), Some(None)); // owed
        memo.insert(42, 12, false);
        seen.read.set(2);
        assert_eq!(bind(&memo, &mut seen, ResourceType::Srv, true, false), Some(Some(counts)));
        assert_eq!(bind(&memo, &mut seen, ResourceType::Srv, true, true), None);
        seen.object_read.set(2);
        assert_eq!(bind(&memo, &mut seen, ResourceType::Srv, true, false), Some(Some(opening)));
        seen.object_read.clear();
        assert_eq!(bind(&memo, &mut seen, ResourceType::Srv, true, false), None);
        assert_eq!(readable_calls, 5);
    }

    #[test]
    fn read_entry_memo_requires_matching_slot_and_ready() {
        let mut memo = StagedMemo::with(true);
        let mut seen = Seen::default();
        seen.named.set(2);
        memo.insert(42, 12, true);
        let read = |seen: &mut Seen, word| {
            memo.read_again(42, (10, 3), word, seen, |s, n, texture| s.ready_with(n, ResourceType::Srv, texture, |_| {}))
                .map(|(texture, lasts)| (texture, lasts as u32))
        };
        assert_eq!(read(&mut seen, 12), None);
        seen.texture.set(2);
        assert_eq!(read(&mut seen, 12), Some((true, Lasts::Counts as u32)));
        assert_eq!(read(&mut seen, 11), None);
        seen.empty_list_bits();
        assert_eq!(read(&mut seen, 12), None);
    }
}
