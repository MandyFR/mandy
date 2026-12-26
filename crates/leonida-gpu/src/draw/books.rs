//! What the pass over the buffer views shaders pick by index keeps of its
//! slots, brought up to date (`crate::draw`, [`Picks`]).
//!
//! The looks are on several threads (`crate::viewpass`); what they found was
//! then put into the books one slot after the other on the pass's own thread:
//! in 107 sessions on an RTX 4070 Laptop 2.5 to 3.2 of the 4.2 to 4.9 ms a
//! frame of the looks in play. The books are three indexes besides the slots
//! themselves, each a table of some thousands to tens of thousands of cold
//! entries, and none reads another: the slots by the view table's entry their
//! record names, the slots by the title memory whose copies they watch, and
//! the span the views read of each host copy. So a pass notes what changed
//! ([`Picks::note`]), and each index then hears of all of it, on a thread of
//! its own where that is enough to pay for waking two
//! (`LEONIDA_VIEW_PASS_BOOKS`). Every index is told of the slots in the order
//! they were noted, as before.
//!
//! That the three can be kept apart is another GPL-3.0-or-later port's
//! (docs/credits.md); the code is written here.

use std::sync::Arc;

use super::{Picked, Picks, Span, pickedby};
use crate::host::{FastMap, FastSet};

/// What a slot's view reads of a host copy: the copy's address, from, to.
type Reads = (usize, u64, u64);

/// A slot whose answer changed, noted in [`Picks::slots`] and not yet told to
/// the indexes.
pub(super) struct Change<T> {
    slot: u32,
    /// What was kept of it. (Holds its copy, whose address is no other's while
    /// an index still has it.)
    was: Option<Picked<T>>,
    /// What is: the entry, the watched range, what it reads.
    now: Option<(Option<u32>, (u64, u64), Option<Reads>)>,
}

fn reads<T>(picked: &Picked<T>) -> Option<Reads> {
    picked.copy.as_ref().map(|(shadow, from, to)| (Arc::as_ptr(shadow) as usize, *from, *to))
}

impl<T> Change<T> {
    fn of(slot: u32, was: Option<Picked<T>>, now: Option<&Picked<T>>) -> Self {
        Self { slot, was, now: now.map(|p| (p.entry, p.watch, reads(p))) }
    }
}

/// The fewest changes that are told to the indexes on threads of their own:
/// some 0.4 ms of work on one, for 0.05 to wake the others.
const APART: usize = 192;

/// `LEONIDA_VIEW_PASS_BOOKS` (on; `0`: the pass's own thread alone). Read once.
fn apart() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on_by_default("LEONIDA_VIEW_PASS_BOOKS");
        tracing::info!(on, "perf: heap buffer views pass, its three indexes on a thread each (LEONIDA_VIEW_PASS_BOOKS)");
        on
    })
}

/// The slots by the entry their record names ([`Picks::by_entry`]).
fn entries<T>(by: &mut pickedby::By<u32>, changes: &[Change<T>]) {
    for c in changes {
        let was = c.was.as_ref().and_then(|p| p.entry);
        let now = c.now.and_then(|n| n.0);
        if was == now {
            continue;
        }
        if let Some(entry) = was {
            pickedby::remove(by, entry, c.slot);
        }
        if let Some(entry) = now {
            pickedby::add(by, entry, c.slot);
        }
    }
}

/// The slots by the memory they watch ([`Picks::by_watch`]), and its ranges in
/// order.
fn watches<T>(by: &mut pickedby::By<(u64, u64)>, watched: &mut Option<crate::viewahead::Watched>, changes: &[Change<T>]) {
    for c in changes {
        let was = c.was.as_ref().map(|p| p.watch);
        let now = c.now.map(|n| n.1);
        if was == now {
            continue;
        }
        if let Some(watch) = was
            && pickedby::remove(by, watch, c.slot)
            && let Some(watched) = watched
        {
            watched.remove(watch);
        }
        if let Some(watch) = now
            && pickedby::add(by, watch, c.slot)
            && let Some(watched) = watched
        {
            watched.insert(watch);
        }
    }
}

/// The spans of the copies ([`Picks::spans`]) and what goes by them.
struct Spans<'a, T> {
    spans: &'a mut FastMap<usize, Span<T>>,
    views: &'a mut u32,
    published: &'a mut Option<Arc<[(Arc<T>, u64, u64)]>>,
    /// The copies whose span moved, while asks made ahead stand.
    moved: Option<&'a mut FastSet<usize>>,
}

impl<T> Spans<'_, T> {
    /// `changes`, with the slots as they are now for a copy no view read before.
    fn hear(&mut self, slots: &FastMap<u32, Picked<T>>, changes: &[Change<T>]) {
        for c in changes {
            let was = c.was.as_ref().and_then(reads);
            let now = c.now.and_then(|n| n.2);
            if was == now {
                continue;
            }
            if let Some(read) = was {
                self.gone(read);
            }
            if let Some(read) = now {
                self.come(read, || {
                    let picked = slots.get(&c.slot).and_then(|p| p.copy.as_ref());
                    picked.expect("a slot noted with a copy keeps it").0.clone()
                });
            }
        }
    }

    fn gone(&mut self, (key, from, to): Reads) {
        let Some(span) = self.spans.get_mut(&key) else { return };
        let less = |of: &mut std::collections::BTreeMap<u64, u32>, at: u64| {
            let Some(n) = of.get_mut(&at) else { return false };
            *n -= 1;
            *n == 0 && of.remove(&at).is_some()
        };
        let (from_gone, to_gone) = (less(&mut span.from, from), less(&mut span.to, to));
        let mut outer = false;
        if span.from.is_empty() {
            self.spans.remove(&key);
            outer = true;
        } else {
            if from_gone && from == span.min_from {
                span.min_from = *span.from.keys().next().unwrap();
                outer = true;
            }
            if to_gone && to == span.max_to {
                span.max_to = *span.to.keys().next_back().unwrap();
                outer = true;
            }
        }
        *self.views -= 1;
        if outer {
            self.moved(key);
        }
    }

    fn come(&mut self, (key, from, to): Reads, shadow: impl FnOnce() -> Arc<T>) {
        let mut outer = false;
        match self.spans.entry(key) {
            std::collections::hash_map::Entry::Occupied(mut at) => {
                let span = at.get_mut();
                *span.from.entry(from).or_default() += 1;
                *span.to.entry(to).or_default() += 1;
                if from < span.min_from {
                    span.min_from = from;
                    outer = true;
                }
                if to > span.max_to {
                    span.max_to = to;
                    outer = true;
                }
            }
            std::collections::hash_map::Entry::Vacant(at) => {
                let one = |at: u64| std::collections::BTreeMap::from([(at, 1)]);
                at.insert(Span { shadow: shadow(), from: one(from), to: one(to), min_from: from, max_to: to });
                outer = true;
            }
        }
        *self.views += 1;
        if outer {
            self.moved(key);
        }
    }

    /// The span of the copy at `key` came, went or moved at an outer end.
    fn moved(&mut self, key: usize) {
        *self.published = None;
        if let Some(moved) = &mut self.moved {
            moved.insert(key);
        }
    }
}

impl<T> Picks<T> {
    /// Keeps `now` of `slot`; what the indexes are to hear of it ([`Self::tell`]),
    /// if anything: with `skip_same`, nothing where it is what was kept.
    pub(super) fn note(&mut self, slot: u32, now: Option<Picked<T>>, skip_same: bool) -> Option<Change<T>> {
        use std::collections::hash_map::Entry;
        let Some(now) = now else {
            return self.slots.remove(&slot).map(|was| Change::of(slot, Some(was), None));
        };
        match self.slots.entry(slot) {
            Entry::Occupied(at) if skip_same && at.get().same(&now) => None,
            Entry::Occupied(mut at) => {
                let was = std::mem::replace(at.get_mut(), now);
                Some(Change::of(slot, Some(was), Some(at.get())))
            }
            Entry::Vacant(at) => Some(Change::of(slot, None, Some(at.insert(now)))),
        }
    }

    /// The three indexes, each as what hears of `changes`: of slots noted
    /// ([`Self::note`]), each slot once since they last heard.
    fn hear<'a>(&'a mut self, changes: &'a [Change<T>]) -> (impl FnMut() + 'a, impl FnMut() + 'a, impl FnMut() + 'a) {
        let Self { slots, by_entry, by_watch, spans, views, published, early, .. } = self;
        let (watched, stand, moved) = (&mut early.watched, early.stand, &mut early.moved);
        let mut spans = Spans { spans, views, published, moved: stand.then_some(moved) };
        let slots = &*slots;
        (
            move || entries(by_entry, changes),
            move || watches(by_watch, watched, changes),
            move || spans.hear(slots, changes),
        )
    }

    /// Tells the indexes of one slot noted.
    pub(super) fn tell_one(&mut self, change: Change<T>) {
        let changes = [change];
        let (mut entries, mut watches, mut spans) = self.hear(&changes);
        entries();
        watches();
        spans();
    }
}

impl<T: Send + Sync> Picks<T> {
    /// Tells the indexes of the slots noted, on threads of the pass's
    /// (`crate::viewpass::each`) where that pays.
    pub(super) fn tell(&mut self, changes: &[Change<T>]) {
        let threads = if changes.len() >= APART && apart() { crate::viewpass::threads() } else { 1 };
        self.tell_on(changes, threads);
    }

    fn tell_on(&mut self, changes: &[Change<T>], threads: usize) {
        if changes.is_empty() {
            return;
        }
        let (mut entries, mut watches, mut spans) = self.hear(changes);
        // (The longest first: it is this thread's, which is awake.)
        crate::viewpass::each(&mut [&mut spans, &mut watches, &mut entries], threads);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbers(seed: u64) -> impl FnMut() -> u64 {
        let mut state = seed;
        move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state >> 8
        }
    }

    /// Everything the books hold, in an order of its own.
    type Held = (Vec<(u32, Option<u32>, (u64, u64), Option<Reads>)>, Vec<(u32, Vec<u32>)>, Vec<((u64, u64), Vec<u32>)>, Vec<(usize, Vec<(u64, u32)>, Vec<(u64, u32)>, u64, u64)>, u32);

    fn held(p: &Picks<u32>) -> Held {
        let slots = |of: &pickedby::Slots| {
            let mut all: Vec<u32> = of.iter().collect();
            all.sort_unstable();
            all
        };
        let mut kept: Vec<_> = p.slots.iter().map(|(&slot, k)| (slot, k.entry, k.watch, reads(k))).collect();
        let mut entries: Vec<_> = p.by_entry.iter().map(|(&e, s)| (e, slots(s))).collect();
        let mut watches: Vec<_> = p.by_watch.iter().map(|(&w, s)| (w, slots(s))).collect();
        let flat = |m: &std::collections::BTreeMap<u64, u32>| m.iter().map(|(&at, &n)| (at, n)).collect::<Vec<_>>();
        let mut spans: Vec<_> = p.spans.iter().map(|(&k, s)| (k, flat(&s.from), flat(&s.to), s.min_from, s.max_to)).collect();
        kept.sort_unstable();
        entries.sort_unstable();
        watches.sort_unstable();
        spans.sort_unstable();
        (kept, entries, watches, spans, p.views)
    }

    /// Passes over many slots, told on one thread, on three, and slot by slot: the same books, the same ranges in
    /// order, the same copies said to have moved, and the snapshot of the spans let go at the same passes.
    #[test]
    fn the_books_are_the_same_on_one_thread_and_on_three() {
        let copies: Vec<Arc<u32>> = (0..300).map(Arc::new).collect();
        let mut next = numbers(0x9e37_79b9_7f4a_7c15);
        let mut books: [Picks<u32>; 3] = Default::default();
        for picks in &mut books {
            picks.early.watched = Some(Default::default());
            picks.early.stand = true;
        }
        let mut moved = 0;
        for pass in 0..60 {
            // The first fills the heap; then some hundreds go, change or stay as they are.
            let some = if pass == 0 { 6_000 } else { 200 + next() as usize % 900 };
            let mut slots: Vec<u32> = (0..some).map(|_| (next() % 9_000) as u32).collect();
            slots.sort_unstable();
            slots.dedup();
            let looks: Vec<(u32, Option<Picked<u32>>, Option<Picked<u32>>, Option<Picked<u32>>)> = slots
                .into_iter()
                .map(|slot| {
                    let n = next();
                    let one = || {
                        // (Few entries and ranges, so that several slots share one.)
                        let copy = &copies[(n % 300) as usize];
                        let from = (n % 300) << 16 | (n >> 20) % 64 * 256;
                        let entry = ((n >> 30) % 5 != 0).then_some((n >> 33) as u32 % 4_000);
                        let copy = ((n >> 50) % 9 != 0).then(|| (copy.clone(), from, from + 256 * (1 + (n >> 28) % 3)));
                        ((n >> 54) % 7 != 0).then_some(Picked { copy, watch: (from, from + 1024), entry })
                    };
                    (slot, one(), one(), one())
                })
                .collect();
            let [a, b, c] = &mut books;
            let (mut on_one, mut on_three) = (Vec::new(), Vec::new());
            for (slot, x, y, z) in looks {
                on_one.extend(a.note(slot, x, true));
                on_three.extend(b.note(slot, y, true));
                c.update_with(slot, z, true);
            }
            a.tell_on(&on_one, 1);
            b.tell_on(&on_three, 3);
            assert_eq!(on_one.len(), on_three.len());
            let was = held(a);
            assert!(held(b) == was && held(c) == was, "pass {pass}");
            for other in [&*b, &*c] {
                assert_eq!(other.early.moved, a.early.moved, "pass {pass}");
                assert_eq!(other.published.is_none(), a.published.is_none(), "pass {pass}");
                let every = [(0, u64::MAX)];
                let ranges = |p: &Picks<u32>| {
                    let mut all = std::collections::BTreeSet::new();
                    p.early.watched.as_ref().unwrap().meeting(&every, |range| _ = all.insert(range));
                    all
                };
                assert_eq!(ranges(other), ranges(a), "pass {pass}");
                assert_eq!(ranges(a), a.by_watch.keys().copied().collect::<std::collections::BTreeSet<_>>(), "pass {pass}");
            }
            moved += a.early.moved.len();
            for picks in &mut books {
                picks.early.moved.clear();
                picks.published_spans();
            }
        }
        assert!(moved > 1_000, "{moved}");
        // (Every span's ends counted anew.)
        let [a, ..] = &books;
        assert_eq!(a.views as usize, a.slots.values().filter(|p| p.copy.is_some()).count());
    }

    /// The books of a pass while the title streams, told on one thread and on three: 80,000 slots, 6,400 copies.
    /// `cargo test --release -p leonida-gpu --lib books::tests::bench -- --ignored --nocapture`
    #[ignore = "microbenchmark"]
    #[test]
    fn bench_the_books_on_one_thread_and_on_three() {
        const SLOTS: u32 = 80_000;
        const COPIES: usize = 6_400;
        let copies: Vec<Arc<u32>> = (0..COPIES as u32).map(Arc::new).collect();
        for written in [200usize, 600, 1_300, 5_000, 20_000] {
            let mut medians = [0f64; 4];
            for (at, threads) in [(0, 1), (2, 3)] {
                let mut next = numbers(0x1234_5678_9abc_def1);
                let mut entry = 0u32;
                let mut picked = |n: u64| {
                    let copy = (n % COPIES as u64) as usize;
                    let from = (copy as u64) << 20 | (n >> 32) % 512 * 256;
                    entry += 1;
                    Picked { copy: Some((copies[copy].clone(), from, from + 1024)), watch: (from, from + 1024), entry: Some(entry) }
                };
                let mut picks = Picks::<u32>::default();
                picks.early.watched = Some(Default::default());
                for slot in 0..SLOTS {
                    picks.update_with(slot, Some(picked(next())), true);
                }
                let mut cold = vec![1u8; 48 << 20];
                let mut times: Vec<(f64, f64)> = (0..100)
                    .map(|_| {
                        let looks: Vec<(u32, Picked<u32>)> =
                            (0..written).map(|_| ((next() % u64::from(SLOTS)) as u32, picked(next()))).collect();
                        // (What a frame does between two passes.)
                        cold.iter_mut().step_by(64).for_each(|b| *b = b.wrapping_add(1));
                        let began = std::time::Instant::now();
                        let changes: Vec<_> = looks.into_iter().filter_map(|(slot, now)| picks.note(slot, Some(now), true)).collect();
                        let noted = began.elapsed().as_secs_f64() * 1e3;
                        picks.tell_on(&changes, threads);
                        (noted, began.elapsed().as_secs_f64() * 1e3)
                    })
                    .collect();
                times.sort_by(|a, b| a.1.total_cmp(&b.1));
                (medians[at], medians[at + 1]) = times[50];
            }
            println!(
                "{written} slots: noted in {:.2} ms, all of it {:.2} ms on one thread; {:.2} and {:.2} on three",
                medians[0], medians[1], medians[2], medians[3]
            );
        }
    }
}
