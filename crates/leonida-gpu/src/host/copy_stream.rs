//! Stream a single run directly when the input already proves its order and disjointness.

/// Destination and source identity, byte offsets, length and accounting class.
pub(super) type Info = (usize, usize, u64, u64, u64, usize);

pub(super) enum Runs {
    Direct(usize),
    Indexed(Vec<Vec<usize>>),
}

// If already in emission order and disjoint, the input itself is the sole run.
// The destination offset must still increase across source changes.
fn linear(n: usize, info: &impl Fn(usize) -> Info) -> bool {
    let mut prev = None;
    for i in 0..n {
        let (dst, src, at, _, len, _) = info(i);
        let Some(end) = at.checked_add(len) else {
            return false;
        };
        if len == 0 || prev.is_some_and(|(d, s, e)| dst < d || (dst == d && (src < s || at < e))) {
            return false;
        }
        prev = Some((dst, src, end));
    }
    n != 0
}

pub(super) fn prepare(
    n: usize,
    info: impl Fn(usize) -> Info,
    fallback: impl FnOnce() -> Vec<Vec<usize>>,
) -> Runs {
    if linear(n, &info) {
        Runs::Direct(n)
    } else {
        Runs::Indexed(fallback())
    }
}

/// What one send emits: the runs of its first copies, and its last ones, which
/// go with the first run as they are.
pub(super) struct Plan {
    runs: Runs,
    settled: std::ops::Range<usize>,
}

/// The runs of `n` copies of which the last `settled` write no byte twice, in
/// the order they lie in one buffer (the fed heap's, `crate::heapfeed`): they
/// need no order of their own, nor any against the others, unless one of those
/// writes their buffer, when all `n` are planned as any copies are.
/// `fallback(k)`: the runs of the first `k`.
pub(super) fn plan(
    n: usize,
    settled: usize,
    info: impl Fn(usize) -> Info,
    fallback: impl FnOnce(usize) -> Vec<Vec<usize>>,
) -> Plan {
    let mut first = n - settled;
    if settled > 0 {
        let to = info(n - 1).0;
        debug_assert!((first + 1..n).all(|i| {
            let (a, b) = (info(i - 1), info(i));
            a.0 == to && a.2 + a.4 <= b.2
        }));
        if (0..first).any(|i| info(i).0 == to) {
            first = n;
        }
    }
    Plan { runs: prepare(first, info, || fallback(first)), settled: first..n }
}

impl Plan {
    pub(super) fn len(&self) -> usize {
        self.runs.len().max(usize::from(!self.settled.is_empty()))
    }

    pub(super) fn emit(
        &mut self,
        k: usize,
        info: impl Fn(usize) -> Info,
        batch: bool,
        mut copy: impl FnMut(usize, u64),
    ) {
        if k < self.runs.len() {
            self.runs.emit(k, &info, batch, &mut copy);
        }
        if k == 0 {
            send(self.settled.clone(), info, batch, copy);
        }
    }
}

impl Runs {
    pub(super) fn len(&self) -> usize {
        match self {
            Self::Direct(_) => 1,
            Self::Indexed(r) => r.len(),
        }
    }
    pub(super) fn emit(
        &mut self,
        k: usize,
        info: impl Fn(usize) -> Info,
        batch: bool,
        copy: impl FnMut(usize, u64),
    ) {
        match self {
            Self::Direct(n) => send(0..*n, info, batch, copy),
            Self::Indexed(r) => emit(&mut r[k], info, batch, copy),
        }
    }
}

fn emit(
    run: &mut [usize],
    info: impl Fn(usize) -> Info,
    batch: bool,
    copy: impl FnMut(usize, u64),
) {
    if batch && run.len() > 2 {
        run.sort_unstable_by_key(|&i| {
            let c = info(i);
            (c.0, c.1, c.2)
        });
    }
    send(run.iter().copied(), info, batch, copy);
}

// Fold adjacent source and destination spans only within the same barrier
// interval and accounting class. Never read the next descriptor twice.
fn send(
    indices: impl Iterator<Item = usize>,
    info: impl Fn(usize) -> Info,
    batch: bool,
    mut copy: impl FnMut(usize, u64),
) {
    if !batch {
        for i in indices {
            copy(i, info(i).4)
        }
        return;
    }
    let mut it = indices;
    let Some(mut first) = it.next() else { return };
    let mut current = info(first);
    for i in it {
        let next = info(i);
        let (dst, src, at, off, len, class) = current;
        if (dst, src, class) == (next.0, next.1, next.5)
            && at.checked_add(len) == Some(next.2)
            && off.checked_add(len) == Some(next.3)
            && let Some(total) = len.checked_add(next.4)
        {
            current.4 = total;
        } else {
            copy(first, len);
            first = i;
            current = next;
        }
    }
    copy(first, current.4);
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sequence(v: &[Info], fast: bool, batch: bool) -> Vec<Vec<(usize, u64)>> {
        let fallback = || super::super::copy_runs_core(v.len(), |i| (v[i].0, v[i].2, v[i].4));
        let mut p = if fast {
            prepare(v.len(), |i| v[i], fallback)
        } else {
            Runs::Indexed(fallback())
        };
        (0..p.len())
            .map(|k| {
                let mut ops = vec![];
                p.emit(k, |i| v[i], batch, |i, n| ops.push((i, n)));
                ops
            })
            .collect()
    }

    #[test]
    fn direct_only_for_disjoint_writes_in_emission_order() {
        let mut v = vec![
            (1, 1, 0, 0, 4, 0),
            (1, 1, 4, 4, 4, 0),
            (1, 1, 8, 8, 4, 1),
            (2, 1, 0, 0, 4, 0),
        ];
        assert!(linear(v.len(), &|i| v[i]));
        assert_eq!(sequence(&v, true, true), [vec![(0, 8), (2, 4), (3, 4)]]);
        assert_eq!(sequence(&v, true, false), sequence(&v, false, false));
        for bad in [
            (1, 1, 3, 4, 4, 0),
            (1, 0, 4, 4, 4, 0),
            (0, 1, 4, 4, 4, 0),
            (1, 1, 4, 4, 0, 0),
            (1, 1, u64::MAX, 4, 4, 0),
        ] {
            v[1] = bad;
            assert!(!linear(v.len(), &|i| v[i]));
        }
        assert_eq!(prepare(0, |_| unreachable!(), Vec::new).len(), 0);
    }

    #[test]
    fn direct_and_indexed_emission_agree() {
        let mut seed = 391u64;
        for trial in 0..1200 {
            let mut v = vec![];
            for i in 0..trial % 97 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                let d = (seed >> 60) as usize % 3;
                let pos = match trial % 4 {
                    0 => i * 8,
                    1 => ((seed >> 30) % 4) * 7,
                    2 => 0,
                    _ => (seed >> 31) % 48,
                };
                let len = if trial % 4 == 3 { 1 + seed % 20 } else { 7 };
                v.push((d, 2, pos, i * 32, len, i as usize % 2));
            }
            for batch in [false, true] {
                assert_eq!(sequence(&v, true, batch), sequence(&v, false, batch));
            }
        }
    }

    #[test]
    fn direct_emission_preserves_order_and_source_gaps() {
        let mut v = Vec::new();
        for i in 0..512u64 {
            v.push((
                (i / 128) as usize,
                (i / 32) as usize,
                i * 4,
                i * 4 + i / 7,
                4,
                (i / 9) as usize % 2,
            ));
        }
        assert!(linear(v.len(), &|i| v[i]));
        for batch in [false, true] {
            assert_eq!(sequence(&v, true, batch), sequence(&v, false, batch));
        }
        // A source change does not allow overlap in the same destination.
        v[32].2 = v[31].2;
        assert!(!linear(v.len(), &|i| v[i]));
    }

    use crate::heapfeed::{Queued, settle};

    /// The copies of the fed heap (buffer 9) as `info` gives them.
    fn heap(copies: &[Queued]) -> impl Iterator<Item = Info> + '_ {
        copies.iter().map(|q| (9, 100 + q.piece as usize, q.at, q.offset, q.len, 1))
    }

    fn planned(v: &[Info], settled: usize, batch: bool) -> Vec<Vec<(usize, u64)>> {
        let info = |i: usize| v[i];
        let mut p = plan(v.len(), settled, info, |k| {
            super::super::copy_runs_core(k, |i| (v[i].0, v[i].2, v[i].4))
        });
        (0..p.len())
            .map(|k| {
                let mut ops = vec![];
                p.emit(k, info, batch, |i, n| ops.push((i, n)));
                ops
            })
            .collect()
    }

    /// What the destinations hold after the runs, each run's copies last to
    /// first (within a run the queue may take any order).
    fn after(v: &[Info], runs: &[Vec<(usize, u64)>]) -> std::collections::BTreeMap<(usize, u64), (usize, u64)> {
        let mut bytes = std::collections::BTreeMap::new();
        for run in runs {
            for &(i, len) in run.iter().rev() {
                let (to, from, at, offset, ..) = v[i];
                for b in 0..len {
                    bytes.insert((to, at + b), (from, offset + b));
                }
            }
        }
        bytes
    }

    struct Random(u64);

    impl Random {
        fn below(&mut self, n: u64) -> u64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 33) % n
        }
    }

    /// A send of other buffers' copies and the fed heap's: grouped and with
    /// the heap's put beside the first run, every byte of every buffer is what
    /// the send leaves without grouping, and what copy after copy leaves.
    #[test]
    fn a_grouped_heap_leaves_every_buffer_the_same() {
        let mut random = Random(77);
        let (mut one_run, mut grouped_sends) = (0, 0);
        for trial in 0..700 {
            // Other copies, now and then into the heap's own buffer.
            let others: Vec<Info> = (0..random.below(12))
                .map(|i| {
                    let to = if trial % 10 == 0 { 9 } else { 1 + random.below(3) as usize };
                    (to, 50, random.below(60), 1000 * i, 1 + random.below(20), 0)
                })
                .collect();
            let queued: Vec<Queued> = (0..random.below(60))
                .map(|seq| Queued {
                    piece: random.below(3) as u32,
                    offset: 64 * seq,
                    at: random.below(2000),
                    len: 1 + random.below(60),
                    seq,
                })
                .collect();
            let plain: Vec<Info> = others.iter().copied().chain(heap(&queued)).collect();
            let one_by_one: Vec<Vec<(usize, u64)>> =
                plain.iter().enumerate().map(|(i, c)| vec![(i, c.4)]).collect();
            let expected = after(&plain, &one_by_one);
            for batch in [false, true] {
                assert_eq!(after(&plain, &planned(&plain, 0, batch)), expected);
                let Some(grouped) = settle(&queued, |a, b| a == b) else { continue };
                let v: Vec<Info> = others.iter().copied().chain(heap(&grouped)).collect();
                let runs = planned(&v, grouped.len(), batch);
                assert_eq!(after(&v, &runs), expected, "trial {trial}");
                grouped_sends += 1;
                one_run += usize::from(runs.len() == 1 && planned(&plain, 0, batch).len() > 1);
            }
        }
        assert!(one_run > 100 && grouped_sends > 700, "{one_run} {grouped_sends}");
    }

    /// The time to put a frame's copies in order, made to lie about as a run's
    /// counters say they do (8 drains of 1,060; a seventh of them written
    /// again, one in 50 over a part of another, gaps between the rest):
    /// planned as any copies, and grouped. Run with `--release -- --ignored`.
    #[test]
    #[ignore = "manual release benchmark"]
    fn benchmark_grouping_a_frame() {
        let mut random = Random(5);
        let (mut at, mut len) = (0, 0);
        let mut queued: Vec<Queued> = (0..1060u64)
            .map(|i| {
                if random.below(50) == 0 {
                    at += len / 2;
                } else if random.below(7) != 0 {
                    at += len + 16 * (1 + random.below(60));
                    len = if i % 50 == 0 { 65536 } else { 64 + 16 * random.below(20) };
                }
                Queued { piece: (i / 200) as u32, offset: 0, at, len, seq: 0 }
            })
            .collect();
        for i in (1..queued.len()).rev() {
            queued.swap(i, random.below(i as u64 + 1) as usize);
        }
        for (i, q) in queued.iter_mut().enumerate() {
            (q.seq, q.offset) = (i as u64, 70000 * i as u64);
        }
        let others: Vec<Info> = (0..12).map(|i| (20 + i, 50 + i, 0, 0, 4096, 0)).collect();
        let plain: Vec<Info> = others.iter().copied().chain(heap(&queued)).collect();
        const FRAMES: usize = 1000;
        for grouping in [false, true, false, true, false, true] {
            let since = std::time::Instant::now();
            let (mut copies, mut runs) = (0, 0);
            for _ in 0..8 * FRAMES {
                let got = if grouping {
                    let grouped = settle(std::hint::black_box(&queued), |a, b| a == b).unwrap();
                    let v: Vec<Info> = others.iter().copied().chain(heap(&grouped)).collect();
                    planned(&v, grouped.len(), true)
                } else {
                    planned(std::hint::black_box(&plain), 0, true)
                };
                (copies, runs) = (got.iter().map(Vec::len).sum(), got.len());
            }
            println!(
                "grouping {grouping}: {:.1} microseconds a frame, {copies} copies in {runs} runs a drain",
                since.elapsed().as_secs_f64() * 1e6 / FRAMES as f64
            );
        }
    }
}
